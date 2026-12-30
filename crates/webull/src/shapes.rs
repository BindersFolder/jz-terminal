use serde_json::{Map, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Buy,
    Sell,
}

impl Side {
    pub fn word(self) -> &'static str {
        match self {
            Side::Buy => "BUY",
            Side::Sell => "SELL",
        }
    }

    fn read(s: &str) -> Option<Self> {
        match s.to_ascii_uppercase().as_str() {
            "BUY" => Some(Side::Buy),
            "SELL" => Some(Side::Sell),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Submitted,
    PartialFilled,
    Filled,
    Cancelled,
    Failed,
    Other(String),
}

pub const STATUS_WORDS: [&str; 5] = [
    "SUBMITTED",
    "PARTIAL_FILLED",
    "FILLED",
    "CANCELLED",
    "FAILED",
];

impl Status {
    pub(crate) fn read(s: &str) -> Self {
        match s {
            "SUBMITTED" => Status::Submitted,
            "PARTIAL_FILLED" => Status::PartialFilled,
            "FILLED" => Status::Filled,
            "CANCELLED" => Status::Cancelled,
            "FAILED" => Status::Failed,
            o => Status::Other(clip(o)),
        }
    }

    pub fn word(&self) -> String {
        let w = match self {
            Status::Submitted => "SUBMITTED",
            Status::PartialFilled => "PARTIAL_FILLED",
            Status::Filled => "FILLED",
            Status::Cancelled => "CANCELLED",
            Status::Failed => "FAILED",
            Status::Other(o) => return format!("unknown: {o}"),
        };
        w.to_string()
    }

    pub fn ended(&self) -> bool {
        matches!(self, Status::Filled | Status::Cancelled | Status::Failed)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub account_id: String,
    pub account_type: String,
    pub account_class: Option<String>,
    pub number: Option<String>,
}

impl Account {
    /// Webull keeps crypto in an account of its own, class CRYPTO.
    pub fn is_crypto(&self) -> bool {
        self.account_class
            .as_deref()
            .is_some_and(|c| c.trim().eq_ignore_ascii_case("CRYPTO"))
    }
}

/// What a position or order is in, from its `instrument_type`. A row without one reads as a
/// stock, as every row did before, and so never as crypto.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Asset {
    Stock,
    Crypto,
    Other(String),
}

impl Asset {
    fn read(v: &Value) -> Self {
        match any(v, &["instrument_type"]) {
            None => Asset::Stock,
            Some(t) => match t.trim().to_ascii_uppercase().as_str() {
                // A fund is held and sold in shares, whatever it is called.
                "EQUITY" | "STOCK" | "ETF" | "US_STOCK" | "US_ETF" => Asset::Stock,
                "CRYPTO" => Asset::Crypto,
                _ => Asset::Other(clip(&t)),
            },
        }
    }

    pub fn is_crypto(&self) -> bool {
        *self == Asset::Crypto
    }

    /// Shares one unit held stands for. Webull does not say whether an option's cost price is
    /// per share or per contract, so none is given for one.
    pub fn shares_per(&self) -> Option<f64> {
        match self {
            Asset::Stock | Asset::Crypto => Some(1.0),
            Asset::Other(_) => None,
        }
    }
}

/// A coin's trading state in Webull's coin details.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoinStatus {
    Tradable,
    LiquidateOnly,
    NotTradable,
    Other(String),
}

impl CoinStatus {
    fn read(s: &str) -> Self {
        match s.trim() {
            "OC" => CoinStatus::Tradable,
            "CO" => CoinStatus::LiquidateOnly,
            "NT" => CoinStatus::NotTradable,
            o => CoinStatus::Other(clip(o)),
        }
    }
}

/// One coin from GET /trading/instruments/crypto/profiles/list, its numbers as Webull wrote them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Coin {
    pub symbol: String,
    pub status: CoinStatus,
    pub price_step: Option<String>,
    pub lot_size: Option<String>,
    pub min_trade_amt: Option<String>,
    pub max_trade_amt: Option<String>,
    pub min_trade_qty: Option<String>,
    pub max_trade_qty: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Balance {
    pub currency: String,
    pub cash: Option<String>,
    pub settled_cash: Option<String>,
    pub unsettled_cash: Option<String>,
    pub buying_power: Option<String>,
    pub market_value: Option<String>,
    pub net_liquidation: Option<String>,
    /// The money fields of BALANCE_FIGURES this answer gave, by name, as Webull wrote them:
    /// the first currency's own, else the top's. Display only.
    pub figures: Vec<(&'static str, String)>,
}

/// Money fields of GET /trading/assets/balances/get shown on the Accounts page, only when given:
/// each per-currency name with the top-level name that stands for it.
pub const BALANCE_FIGURES: [(&str, &str); 13] = [
    ("day_buying_power", ""),
    ("overnight_buying_power", ""),
    ("night_trading_buying_power", ""),
    ("option_buying_power", ""),
    ("available_withdrawal", ""),
    ("init_margin", "init_margin"),
    ("maintenance_margin", "maintenance_margin"),
    ("intraday_margin", "intraday_margin"),
    ("margin_excess", "margin_excess"),
    ("unrealized_profit_loss", "total_unrealized_profit_loss"),
    ("day_profit_loss", "total_day_profit_loss"),
    ("held_amount", ""),
    ("frozen_amount", ""),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Position {
    pub symbol: String,
    pub quantity: String,
    pub cost_price: Option<String>,
    /// The price of one share or coin. Webull documents this and no market value for a position.
    pub last_price: Option<String>,
    pub market_value: Option<String>,
    pub asset: Asset,
    /// Webull said what the row is of. False: `asset` is Stock only because no word came.
    pub asset_said: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Order {
    pub client_order_id: String,
    pub order_id: Option<String>,
    pub symbol: String,
    pub side: Side,
    pub order_type: String,
    pub time_in_force: Option<String>,
    pub quantity: Option<String>,
    pub limit_price: Option<String>,
    pub filled_quantity: String,
    pub filled_price: Option<String>,
    pub status: Status,
    pub asset: Asset,
}

fn text(v: &Value, k: &str) -> Option<String> {
    match &v[k] {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn any(v: &Value, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|k| text(v, k))
}

fn need(v: &Value, keys: &[&str]) -> Result<String, String> {
    any(v, keys).ok_or_else(|| keys[0].to_string())
}

fn unread(what: &str, missing: &str, v: &Value) -> String {
    format!(
        "Webull's {what} was not in the form expected ({missing}); its shape: {}",
        shape(v)
    )
}

fn mask(n: &str) -> String {
    let c = n.chars().count();
    if c <= 3 {
        return "…".into();
    }
    format!("…{}", n.chars().skip(c - 3).collect::<String>())
}

fn list<'a>(v: &'a Value, keys: &[&str]) -> Option<&'a Vec<Value>> {
    v.as_array()
        .or_else(|| keys.iter().find_map(|k| v[*k].as_array()))
}

fn account(v: &Value) -> Result<Account, String> {
    Ok(Account {
        account_id: clip(&need(v, &["account_id"])?),
        account_type: any(v, &["account_type"])
            .map(|s| clip(&s))
            .unwrap_or_default(),
        account_class: any(v, &["account_class"]).map(|s| clip(&s)),
        number: any(v, &["account_number"]).map(|n| mask(&n)),
    })
}

pub fn accounts(v: &Value) -> Result<Vec<Account>, String> {
    let l = list(v, &["data", "accounts", "list"])
        .ok_or_else(|| unread("account list", "a list", v))?;
    l.iter()
        .map(|a| account(a).map_err(|k| unread("account list", &k, v)))
        .collect()
}

pub fn balance(v: &Value) -> Result<Balance, String> {
    let inner = list(v, &["account_currency_assets"])
        .and_then(|l| l.first())
        .unwrap_or(&Value::Null);
    let pick = |keys: &[&str]| any(inner, keys).or_else(|| any(v, keys));
    let b = Balance {
        currency: pick(&["currency"]).unwrap_or_else(|| "USD".into()),
        cash: pick(&["cash_balance", "total_cash_balance", "cash"]),
        settled_cash: pick(&["settled_cash"]),
        unsettled_cash: pick(&["unsettled_cash"]),
        buying_power: pick(&["buying_power", "day_buying_power"]),
        market_value: pick(&["market_value", "total_market_value"]),
        net_liquidation: pick(&[
            "net_liquidation_value",
            "total_net_liquidation_value",
            "net_liquidation",
            "total_asset",
        ]),
        figures: BALANCE_FIGURES
            .iter()
            .filter_map(|(k, top)| {
                any(inner, &[k])
                    .or_else(|| (!top.is_empty()).then(|| any(v, &[top])).flatten())
                    .map(|t| (*k, t))
            })
            .collect(),
    };
    if b.cash.is_none() && b.buying_power.is_none() && b.net_liquidation.is_none() {
        return Err(unread("balance", "cash or buying power", v));
    }
    Ok(b)
}

fn position(v: &Value) -> Result<Position, String> {
    Ok(Position {
        symbol: need(v, &["symbol", "ticker"])?,
        quantity: need(v, &["quantity", "qty", "position"])?,
        cost_price: any(v, &["cost_price", "avg_cost", "average_cost"]),
        last_price: any(v, &["last_price"]),
        market_value: any(v, &["market_value"]),
        asset: Asset::read(v),
        asset_said: any(v, &["instrument_type"]).is_some(),
    })
}

pub fn positions(v: &Value) -> Result<Vec<Position>, String> {
    let l = list(v, &["data", "holdings", "positions", "list"])
        .ok_or_else(|| unread("positions", "a list", v))?;
    l.iter()
        .map(|p| position(p).map_err(|k| unread("positions", &k, v)))
        .collect()
}

fn order_fields(v: &Value, outer_cid: Option<&str>) -> Result<Order, String> {
    let side = need(v, &["side"])?;
    let client_order_id = any(v, &["client_order_id"])
        .or_else(|| outer_cid.map(str::to_string))
        .ok_or("client_order_id")?;
    Ok(Order {
        client_order_id,
        order_id: any(v, &["order_id"]),
        symbol: need(v, &["symbol"])?,
        side: Side::read(&side).ok_or("side")?,
        order_type: need(v, &["order_type"])?,
        time_in_force: any(v, &["time_in_force"]),
        quantity: any(v, &["quantity", "total_quantity", "qty"]),
        limit_price: any(v, &["limit_price"]),
        filled_quantity: any(v, &["filled_quantity", "filled_qty"]).unwrap_or_else(|| "0".into()),
        filled_price: any(v, &["filled_price", "avg_filled_price", "filled_avg_price"]),
        status: Status::read(&need(v, &["status", "order_status"])?),
        asset: Asset::read(v),
    })
}

fn coin(v: &Value) -> Result<Coin, String> {
    Ok(Coin {
        symbol: need(v, &["symbol"])?,
        status: CoinStatus::read(&need(v, &["status"])?),
        price_step: any(v, &["price_step"]),
        lot_size: any(v, &["lot_size"]),
        min_trade_amt: any(v, &["min_trade_amt"]),
        max_trade_amt: any(v, &["max_trade_amt"]),
        min_trade_qty: any(v, &["min_trade_qty"]),
        max_trade_qty: any(v, &["max_trade_qty"]),
    })
}

/// A page of coin details and the cursor to the next page, if Webull gave one.
pub fn coins(v: &Value) -> Result<(Vec<Coin>, Option<String>), String> {
    let l = list(v, &["data"]).ok_or_else(|| unread("coin details", "a list", v))?;
    let page = l
        .iter()
        .map(|c| coin(c).map_err(|k| unread("coin details", &k, v)))
        .collect::<Result<Vec<_>, _>>()?;
    let next = match &v["pagination_key"] {
        Value::Null => None,
        Value::String(s) if s.is_empty() => None,
        Value::String(s) => Some(s.clone()),
        _ => return Err(unread("coin details", "pagination_key", v)),
    };
    Ok((page, next))
}

fn entry_orders(v: &Value, out: &mut Vec<Order>) -> Result<(), String> {
    match v["orders"].as_array() {
        Some(legs) if v.get("side").is_none() => {
            let cid = text(v, "client_order_id");
            for l in legs {
                out.push(order_fields(l, cid.as_deref())?);
            }
            Ok(())
        }
        _ => {
            out.push(order_fields(v, None)?);
            Ok(())
        }
    }
}

pub fn order(v: &Value) -> Result<Vec<Order>, String> {
    let mut out = vec![];
    let target = v.get("data").filter(|d| d.is_object()).unwrap_or(v);
    entry_orders(target, &mut out).map_err(|k| unread("order", &k, v))?;
    Ok(out)
}

pub fn orders(v: &Value) -> Result<Vec<Order>, String> {
    let l = list(v, &["data", "orders", "list"]).ok_or_else(|| unread("orders", "a list", v))?;
    let mut out = vec![];
    for e in l {
        entry_orders(e, &mut out).map_err(|k| unread("orders", &k, v))?;
    }
    Ok(out)
}

fn flag_opt(v: &Value, keys: &[&'static str]) -> Result<Option<bool>, &'static str> {
    for &k in keys {
        match &v[k] {
            Value::Null => {}
            Value::Bool(b) => return Ok(Some(*b)),
            _ => return Err(k),
        }
    }
    Ok(None)
}

pub fn orders_page(v: &Value) -> Result<(Vec<Order>, Option<bool>), String> {
    let top = flag_opt(v, &["has_next", "hasNext"]).map_err(|k| unread("orders", k, v))?;
    let has_next = match top {
        Some(b) => Some(b),
        None => {
            flag_opt(&v["data"], &["has_next", "hasNext"]).map_err(|k| unread("orders", k, v))?
        }
    };
    Ok((orders(v)?, has_next))
}

pub fn answered_client_id(v: &Value) -> Option<String> {
    let one = |v: &Value| text(v, "client_order_id");
    one(v).or_else(|| one(&v["data"])).or_else(|| {
        list(v, &["data", "orders", "list"])
            .filter(|l| l.len() == 1)
            .and_then(|l| one(&l[0]))
    })
}

pub fn answered_order_id(v: &Value) -> Option<String> {
    text(v, "order_id").or_else(|| text(&v["data"], "order_id"))
}

pub fn words_full(body: &str) -> String {
    let v: Option<Value> = serde_json::from_str(body).ok();
    let said = v.as_ref().and_then(|v| {
        ["message", "msg", "error_msg"]
            .iter()
            .find_map(|k| v[*k].as_str().filter(|s| !s.is_empty()))
            .map(|m| match v["error_code"].as_str().or(v["code"].as_str()) {
                Some(c) if !c.is_empty() => format!("{c}: {m}"),
                _ => m.to_string(),
            })
    });
    said.unwrap_or_else(|| body.trim().to_string())
}

pub fn clip(text: &str) -> String {
    text.chars().take(300).collect()
}

pub fn words(body: &str) -> String {
    clip(&words_full(body))
}

pub fn shape(v: &Value) -> Value {
    match v {
        Value::Null => "null".into(),
        Value::Bool(_) => "bool".into(),
        Value::Number(_) => "number".into(),
        Value::String(_) => "string".into(),
        Value::Array(items) => Value::Array(items.first().map(shape).into_iter().collect()),
        Value::Object(o) => {
            let mut out = Map::new();
            for (k, v) in o {
                let named = (1..=48).contains(&k.len())
                    && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                    && k.chars().filter(|c| c.is_ascii_digit()).count() <= 2;
                out.insert(if named { k.clone() } else { "<key>".into() }, shape(v));
            }
            Value::Object(out)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn an_order() -> Value {
        json!({
            "client_order_id": "me-1", "order_id": "9001", "symbol": "AAPL",
            "side": "BUY", "order_type": "LIMIT", "time_in_force": "DAY",
            "quantity": "10", "limit_price": "180.00", "filled_quantity": "4",
            "filled_price": "179.5", "status": "PARTIAL_FILLED"
        })
    }

    #[test]
    fn accounts_read_bare_or_under_data_with_their_type() {
        let a = json!([
            {"account_id": "SBX1", "account_type": "CASH", "account_number": "5MV12345"},
            {"account_id": "SBX2", "account_type": "MARGIN", "account_class": "INDIVIDUAL_MARGIN"}
        ]);
        let l = accounts(&a).unwrap();
        assert_eq!(l[0].account_type, "CASH");
        assert_eq!(l[0].number.as_deref(), Some("…345"));
        assert_eq!(l[1].account_class.as_deref(), Some("INDIVIDUAL_MARGIN"));
        assert_eq!(accounts(&json!({"data": a})).unwrap().len(), 2);
        let e = accounts(&json!([{"account_type": "CASH", "secret_number": "123"}])).unwrap_err();
        assert!(e.contains("account_id") && !e.contains("123"), "{e}");
    }

    #[test]
    fn a_balance_reads_from_the_top_or_the_first_currency() {
        let b = balance(&json!({
            "account_id": "SBX1", "total_asset": "100000",
            "account_currency_assets": [{"currency": "USD", "cash_balance": "99000.5", "buying_power": "198001"}]
        }))
        .unwrap();
        assert_eq!(b.cash.as_deref(), Some("99000.5"));
        assert_eq!(b.buying_power.as_deref(), Some("198001"));
        assert_eq!(b.net_liquidation.as_deref(), Some("100000"));
        let b = balance(&json!({"total_cash_balance": 50, "currency": "USD"})).unwrap();
        assert_eq!(b.cash.as_deref(), Some("50"));
        assert!(b.figures.is_empty());
        assert!(balance(&json!({"x": 1})).is_err());
    }

    #[test]
    fn money_fields_read_only_when_given_and_never_change_buying_power() {
        let b = balance(&json!({
            "total_unrealized_profit_loss": "-20", "maintenance_margin": "203.5",
            "day_buying_power": "999",
            "account_currency_assets": [{"currency": "USD", "cash_balance": "1",
                "buying_power": "92.49", "overnight_buying_power": "92.49",
                "option_buying_power": 92.49, "day_profit_loss": "-132.62"}]
        }))
        .unwrap();
        assert_eq!(b.buying_power.as_deref(), Some("92.49"));
        assert_eq!(
            b.figures,
            vec![
                ("overnight_buying_power", "92.49".to_string()),
                ("option_buying_power", "92.49".to_string()),
                ("maintenance_margin", "203.5".to_string()),
                ("unrealized_profit_loss", "-20".to_string()),
                ("day_profit_loss", "-132.62".to_string()),
            ]
        );
        let only_top = balance(&json!({"cash_balance": "1", "day_buying_power": "5"})).unwrap();
        assert!(only_top.figures.is_empty());
    }

    #[test]
    fn positions_and_orders_read_typed() {
        let p =
            positions(&json!([{"symbol": "SPY", "quantity": "0.5", "cost_price": "600", "last_price": "590.5"}])).unwrap();
        assert_eq!(
            (p[0].symbol.as_str(), p[0].quantity.as_str()),
            ("SPY", "0.5")
        );
        assert_eq!(
            (p[0].last_price.as_deref(), p[0].market_value.as_deref()),
            (Some("590.5"), None)
        );
        let o = orders(&json!({"has_next": false, "orders": [an_order()]})).unwrap();
        assert_eq!(o[0].status, Status::PartialFilled);
        assert_eq!(o[0].filled_quantity, "4");
        assert_eq!(o[0].side, Side::Buy);
        let one = order(&an_order()).unwrap();
        assert_eq!(one[0].order_id.as_deref(), Some("9001"));
        let combo = json!({"client_order_id": "me-2", "combo_type": "NORMAL",
            "orders": [{"symbol": "SPY", "side": "SELL", "order_type": "MARKET", "order_status": "FILLED", "quantity": "1"}]});
        let c = order(&combo).unwrap();
        assert_eq!(c[0].client_order_id, "me-2");
        assert_eq!(c[0].status, Status::Filled);
        assert_eq!(
            orders(&json!({"data": [combo]})).unwrap()[0].side,
            Side::Sell
        );
    }

    #[test]
    fn positions_and_orders_read_their_asset_and_one_without_it_is_never_crypto() {
        let p = positions(&json!([
            {"symbol": "BTCUSD", "quantity": "0.00012345", "instrument_type": "CRYPTO"},
            {"symbol": "SPY", "quantity": "1", "instrument_type": "EQUITY"},
            {"symbol": "SPY", "quantity": "1", "instrument_type": "STOCK"},
            {"symbol": "SPY", "quantity": "1", "instrument_type": "ETF"},
            {"symbol": "SPY", "quantity": "1", "instrument_type": "us_etf"},
            {"symbol": "BTCUSD", "quantity": "1"},
            {"symbol": "SPY250117C00600000", "quantity": "1", "instrument_type": "OPTION"}
        ]))
        .unwrap();
        let assets: Vec<_> = p.iter().map(|p| p.asset.clone()).collect();
        assert_eq!(
            assets,
            [
                Asset::Crypto,
                Asset::Stock,
                Asset::Stock,
                Asset::Stock,
                Asset::Stock,
                Asset::Stock,
                Asset::Other("OPTION".into())
            ]
        );
        assert_eq!(p[0].quantity, "0.00012345");
        assert!(!p[3].asset.is_crypto() && !p[4].asset.is_crypto());

        let mut o = an_order();
        assert_eq!(order(&o).unwrap()[0].asset, Asset::Stock);
        o["instrument_type"] = json!("CRYPTO");
        assert!(order(&o).unwrap()[0].asset.is_crypto());
        o["instrument_type"] = json!("crypto_perp");
        assert_eq!(
            order(&o).unwrap()[0].asset,
            Asset::Other("crypto_perp".into())
        );
        let combo = json!({"client_order_id": "me-3", "combo_type": "NORMAL",
            "orders": [{"symbol": "BTCUSD", "side": "BUY", "order_type": "MARKET", "instrument_type": "CRYPTO",
                        "time_in_force": "IOC", "status": "FILLED", "quantity": "0.001"}]});
        assert!(orders(&json!([combo])).unwrap()[0].asset.is_crypto());
    }

    #[test]
    fn an_account_is_crypto_only_by_its_class() {
        let l = accounts(&json!([
            {"account_id": "A1", "account_type": "CASH", "account_class": "CRYPTO"},
            {"account_id": "A2", "account_type": "CASH", "account_class": "INDIVIDUAL_CASH"},
            {"account_id": "A3", "account_type": "CASH"},
            {"account_id": "A4", "account_class": " crypto "}
        ]))
        .unwrap();
        let c: Vec<bool> = l.iter().map(Account::is_crypto).collect();
        assert_eq!(c, [true, false, false, true]);
    }

    #[test]
    fn coin_details_read_as_written_with_their_cursor() {
        let v = json!({"data": [
            {"symbol": "BTCUSD", "status": "OC", "price_step": "0.01", "lot_size": "0.00000001",
             "min_trade_amt": "2", "max_trade_amt": "100000", "min_trade_qty": "0.00000001", "max_trade_qty": "100",
             "category": "US_CRYPTO", "currency": "USD"},
            {"symbol": "DOGEUSD", "status": "CO", "price_step": "0.00001"},
            {"symbol": "XUSD", "status": "NT"},
            {"symbol": "YUSD", "status": "ZZ"}
        ], "pagination_key": "p2"});
        let (l, next) = coins(&v).unwrap();
        assert_eq!(next.as_deref(), Some("p2"));
        assert_eq!(l[0].status, CoinStatus::Tradable);
        assert_eq!(l[0].price_step.as_deref(), Some("0.01"));
        assert_eq!(l[0].min_trade_amt.as_deref(), Some("2"));
        assert_eq!(l[1].status, CoinStatus::LiquidateOnly);
        assert_eq!(l[1].price_step.as_deref(), Some("0.00001"));
        assert_eq!(l[1].lot_size, None);
        assert_eq!(l[2].status, CoinStatus::NotTradable);
        assert_eq!(l[3].status, CoinStatus::Other("ZZ".into()));
        assert_eq!(coins(&json!({"data": []})).unwrap(), (vec![], None));
        for bad in [
            json!({"data": [{"status": "OC"}]}),
            json!({"data": [{"symbol": "BTCUSD"}]}),
            json!({"data": [], "pagination_key": 5}),
            json!({"rows": []}),
            json!("<html>"),
        ] {
            assert!(coins(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn every_status_word_reads_and_an_unknown_one_is_never_filled_or_ended() {
        for w in STATUS_WORDS {
            assert_eq!(Status::read(w).word(), w);
        }
        let u = Status::read("PENDING_SOMETHING");
        assert_eq!(u.word(), "unknown: PENDING_SOMETHING");
        assert!(!u.ended() && u != Status::Filled);
        assert!(Status::Failed.ended() && !Status::Submitted.ended());
    }

    #[test]
    fn a_short_side_does_not_read_as_a_sell() {
        let mut o = an_order();
        o["side"] = json!("SHORT");
        assert!(order(&o).unwrap_err().contains("(side)"));
    }

    #[test]
    fn an_answer_names_its_client_order_id() {
        assert_eq!(
            answered_client_id(&json!({"client_order_id": "me-1", "order_id": "9"})).as_deref(),
            Some("me-1")
        );
        assert_eq!(
            answered_client_id(&json!({"data": {"client_order_id": "me-1"}})).as_deref(),
            Some("me-1")
        );
        assert_eq!(
            answered_client_id(&json!([{"client_order_id": "me-1"}])).as_deref(),
            Some("me-1")
        );
        assert_eq!(
            answered_client_id(&json!([{"client_order_id": "a"}, {"client_order_id": "b"}])),
            None
        );
        assert_eq!(answered_client_id(&json!({"ok": true})), None);
    }

    #[test]
    fn refusal_words_come_from_webull_s_message() {
        assert_eq!(
            words(r#"{"error_code":"INSUFFICIENT_BUYING_POWER","message":"not enough"}"#),
            "INSUFFICIENT_BUYING_POWER: not enough"
        );
        assert_eq!(words(r#"{"msg":"bad"}"#), "bad");
        assert_eq!(words("  <html>x</html> "), "<html>x</html>");
    }
}
