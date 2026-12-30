use serde_json::{Map, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Buy,
    Sell,
}

impl Side {
    pub fn word(self) -> &'static str {
        match self {
            Side::Buy => "buy",
            Side::Sell => "sell",
        }
    }

    fn read(s: &str) -> Option<Self> {
        match s {
            "buy" => Some(Side::Buy),
            "sell" => Some(Side::Sell),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    New,
    Accepted,
    PendingNew,
    AcceptedForBidding,
    PartiallyFilled,
    Filled,
    DoneForDay,
    PendingCancel,
    PendingReplace,
    Canceled,
    Expired,
    Replaced,
    Rejected,
    Stopped,
    Suspended,
    Calculated,
    PendingReview,
    Held,
    Other(String),
}

pub const STATUS_WORDS: [&str; 18] = [
    "new",
    "partially_filled",
    "filled",
    "done_for_day",
    "canceled",
    "expired",
    "replaced",
    "pending_cancel",
    "pending_replace",
    "accepted",
    "pending_new",
    "accepted_for_bidding",
    "pending_review",
    "stopped",
    "rejected",
    "suspended",
    "calculated",
    "held",
];

impl Status {
    fn read(s: &str) -> Self {
        match s {
            "new" => Status::New,
            "accepted" => Status::Accepted,
            "pending_new" => Status::PendingNew,
            "accepted_for_bidding" => Status::AcceptedForBidding,
            "partially_filled" => Status::PartiallyFilled,
            "filled" => Status::Filled,
            "done_for_day" => Status::DoneForDay,
            "pending_cancel" => Status::PendingCancel,
            "pending_replace" => Status::PendingReplace,
            "canceled" => Status::Canceled,
            "expired" => Status::Expired,
            "replaced" => Status::Replaced,
            "rejected" => Status::Rejected,
            "stopped" => Status::Stopped,
            "suspended" => Status::Suspended,
            "calculated" => Status::Calculated,
            "pending_review" => Status::PendingReview,
            "held" => Status::Held,
            o => Status::Other(o.to_string()),
        }
    }

    pub fn word(&self) -> String {
        let w = match self {
            Status::New => "new",
            Status::Accepted => "accepted",
            Status::PendingNew => "pending_new",
            Status::AcceptedForBidding => "accepted_for_bidding",
            Status::PartiallyFilled => "partially_filled",
            Status::Filled => "filled",
            Status::DoneForDay => "done_for_day",
            Status::PendingCancel => "pending_cancel",
            Status::PendingReplace => "pending_replace",
            Status::Canceled => "canceled",
            Status::Expired => "expired",
            Status::Replaced => "replaced",
            Status::Rejected => "rejected",
            Status::Stopped => "stopped",
            Status::Suspended => "suspended",
            Status::Calculated => "calculated",
            Status::PendingReview => "pending_review",
            Status::Held => "held",
            Status::Other(o) => return format!("unknown: {o}"),
        };
        w.to_string()
    }

    pub fn ended(&self) -> bool {
        matches!(
            self,
            Status::Filled
                | Status::Canceled
                | Status::Expired
                | Status::Replaced
                | Status::Rejected
        )
    }
}

/// A digest of the whole account number, made before the number is masked: two accounts
/// are told apart by it even when their numbers end alike. The number itself is not kept.
#[derive(Clone, PartialEq, Eq)]
pub struct AccountId([u8; 32]);

impl AccountId {
    fn of(number: &str) -> Self {
        use sha2::{Digest, Sha256};
        Self(Sha256::digest(number.trim().as_bytes()).into())
    }

    pub fn bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl std::fmt::Debug for AccountId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AccountId(…)")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub number: String,
    pub id: AccountId,
    pub status: String,
    pub currency: String,
    pub cash: String,
    pub buying_power: String,
    pub equity: Option<String>,
    pub last_equity: Option<String>,
    pub trading_blocked: bool,
    pub account_blocked: bool,
    pub pattern_day_trader: bool,
    pub daytrade_count: Option<i64>,
    /// The money fields of ACCOUNT_FIGURES this answer gave, by name, as Alpaca wrote them. Display only.
    pub figures: Vec<(&'static str, String)>,
}

/// Money fields of GET /v2/account shown on the Accounts page, only when the answer gives them.
pub const ACCOUNT_FIGURES: [&str; 12] = [
    "portfolio_value",
    "regt_buying_power",
    "daytrading_buying_power",
    "non_marginable_buying_power",
    "options_buying_power",
    "initial_margin",
    "maintenance_margin",
    "long_market_value",
    "short_market_value",
    "sma",
    "pending_transfer_in",
    "pending_transfer_out",
];

/// What a position or order is in, from its `asset_class`. One without it reads as a stock, as
/// every one did before, and so never as crypto.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Asset {
    Stock,
    Crypto,
    Other(String),
}

impl Asset {
    fn read(v: &Value) -> Self {
        match &v["asset_class"] {
            Value::Null => Asset::Stock,
            Value::String(s) => match s.trim() {
                "us_equity" => Asset::Stock,
                "crypto" => Asset::Crypto,
                o => Asset::Other(o.chars().take(40).collect()),
            },
            _ => Asset::Other("not a word".into()),
        }
    }

    pub fn is_crypto(&self) -> bool {
        *self == Asset::Crypto
    }

    /// Shares one unit held stands for: average and price are per share. None where not known.
    pub fn shares_per(&self) -> Option<f64> {
        match self {
            Asset::Stock | Asset::Crypto => Some(1.0),
            Asset::Other(o) if o == "us_option" => Some(100.0),
            Asset::Other(_) => None,
        }
    }
}

/// One coin pair from GET /v2/assets?asset_class=crypto, its numbers as Alpaca wrote them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CryptoAsset {
    pub symbol: String,
    pub status: String,
    pub tradable: bool,
    pub min_order_size: Option<String>,
    pub min_trade_increment: Option<String>,
    pub price_increment: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Position {
    pub symbol: String,
    pub qty: String,
    pub side: String,
    pub avg_entry_price: Option<String>,
    pub market_value: Option<String>,
    pub asset: Asset,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Order {
    pub id: String,
    pub client_order_id: String,
    pub symbol: String,
    pub side: Side,
    pub order_type: String,
    pub time_in_force: String,
    pub qty: Option<String>,
    pub notional: Option<String>,
    pub limit_price: Option<String>,
    pub filled_qty: String,
    pub filled_avg_price: Option<String>,
    pub status: Status,
    pub submitted_at: Option<String>,
    pub filled_at: Option<String>,
    pub asset: Asset,
}

fn text(v: &Value, k: &str) -> Option<String> {
    match &v[k] {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn need(v: &Value, k: &str) -> Result<String, String> {
    text(v, k).ok_or_else(|| k.to_string())
}

fn flag(v: &Value, k: &str) -> Result<bool, String> {
    match &v[k] {
        Value::Bool(b) => Ok(*b),
        Value::Null => Ok(false),
        _ => Err(k.to_string()),
    }
}

fn unread(what: &str, missing: &str, v: &Value) -> String {
    format!(
        "Alpaca's {what} was not in the form expected ({missing}); its shape: {}",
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

/// The one reading of which account an answer names: its account_number as text or as a whole
/// number, trimmed and not empty. Every parser of an account answer reads it so.
fn account_number(v: &Value) -> Option<String> {
    let n = match &v["account_number"] {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) if n.is_u64() || n.is_i64() => n.to_string(),
        _ => return None,
    };
    (!n.is_empty()).then_some(n)
}

fn account_fields(v: &Value) -> Result<Account, String> {
    let number = account_number(v).ok_or("account_number")?;
    Ok(Account {
        id: AccountId::of(&number),
        number: mask(&number),
        status: need(v, "status")?,
        currency: text(v, "currency").unwrap_or_else(|| "USD".into()),
        cash: need(v, "cash")?,
        buying_power: need(v, "buying_power")?,
        equity: text(v, "equity"),
        last_equity: text(v, "last_equity"),
        trading_blocked: flag(v, "trading_blocked")?,
        account_blocked: flag(v, "account_blocked")?,
        pattern_day_trader: flag(v, "pattern_day_trader")?,
        daytrade_count: v["daytrade_count"].as_i64(),
        figures: ACCOUNT_FIGURES
            .iter()
            .filter_map(|k| text(v, k).map(|t| (*k, t)))
            .collect(),
    })
}

pub fn account(v: &Value) -> Result<Account, String> {
    account_fields(v).map_err(|k| unread("account", &k, v))
}

/// Which account an answer names, from its number alone: an answer without the rest still names it.
pub fn account_id(v: &Value) -> Result<AccountId, String> {
    account_number(v)
        .map(|n| AccountId::of(&n))
        .ok_or_else(|| unread("account", "account_number", v))
}

/// Money or holdings moved into or out of the account, not made or lost in it.
#[derive(Debug, Clone, PartialEq)]
pub struct Transfer {
    /// When Alpaca made the entry, and the entry's own date, each as written.
    pub created_at: Option<String>,
    pub date: Option<String>,
    /// Into the account above zero, out of it below. None: not known in dollars.
    pub dollars: Option<f64>,
}

/// Activities that are part of a profit or loss: fills, dividends, interest, fees, options and
/// corporate actions.
const EARNED: [&str; 39] = [
    "FILL", "CIL", "DIV", "DIVCGL", "DIVCGS", "DIVFEE", "DIVFT", "DIVNRA", "DIVROC", "DIVTW",
    "DIVTXEX", "DIVWH", "CGD", "FEE", "CFEE", "PTC", "PTR", "INT", "INTNRA", "INTTW", "WH", "MA",
    "NC", "SC", "REO", "REORG", "SPIN", "SPLIT", "SSO", "SSP", "VOF", "OPASN", "OPCSH", "OPEXC",
    "OPXRC", "OPEXP", "OPCA", "OPTRD", "ECEXP",
];

/// The transfer an account activity is, or None for one of EARNED. A kind not known here is a
/// transfer of unknown dollars, never a profit.
pub fn transfer(v: &Value) -> Option<Transfer> {
    let kind = v["activity_type"].as_str().unwrap_or("");
    if EARNED.contains(&kind) {
        return None;
    }
    let whole = text(v, "status").is_none_or(|s| s == "executed")
        && text(v, "currency").is_none_or(|c| c == "USD");
    let dollars = text(v, "net_amount")
        .and_then(|n| n.parse::<f64>().ok())
        .filter(|x| {
            whole
                && x.is_finite()
                && match kind {
                    "CSD" => *x > 0.0,
                    "CSW" => *x < 0.0,
                    "CSR" | "ACATC" | "JNLC" => true,
                    _ => false,
                }
        });
    Some(Transfer {
        created_at: text(v, "created_at"),
        date: text(v, "date"),
        dollars,
    })
}

fn position(v: &Value) -> Result<Position, String> {
    Ok(Position {
        symbol: need(v, "symbol")?,
        qty: need(v, "qty")?,
        side: text(v, "side").unwrap_or_default(),
        avg_entry_price: text(v, "avg_entry_price"),
        market_value: text(v, "market_value"),
        asset: Asset::read(v),
    })
}

fn crypto_asset(v: &Value) -> Result<CryptoAsset, String> {
    if v["class"].as_str() != Some("crypto") {
        return Err("class".into());
    }
    Ok(CryptoAsset {
        symbol: need(v, "symbol")?,
        status: need(v, "status")?,
        tradable: match &v["tradable"] {
            Value::Bool(b) => *b,
            _ => return Err("tradable".into()),
        },
        min_order_size: text(v, "min_order_size"),
        min_trade_increment: text(v, "min_trade_increment"),
        price_increment: text(v, "price_increment"),
    })
}

pub fn crypto_assets(v: &Value) -> Result<Vec<CryptoAsset>, String> {
    let list = v
        .as_array()
        .ok_or_else(|| unread("crypto assets", "a list", v))?;
    list.iter()
        .map(|a| crypto_asset(a).map_err(|k| unread("crypto asset", &k, v)))
        .collect()
}

pub fn positions(v: &Value) -> Result<Vec<Position>, String> {
    let list = v
        .as_array()
        .ok_or_else(|| unread("positions", "a list", v))?;
    list.iter()
        .map(|p| position(p).map_err(|k| unread("position", &k, v)))
        .collect()
}

fn order_fields(v: &Value) -> Result<Order, String> {
    let side = need(v, "side")?;
    Ok(Order {
        id: need(v, "id")?,
        client_order_id: need(v, "client_order_id")?,
        symbol: need(v, "symbol")?,
        side: Side::read(&side).ok_or("side")?,
        order_type: text(v, "type")
            .or_else(|| text(v, "order_type"))
            .ok_or("type")?,
        time_in_force: need(v, "time_in_force")?,
        qty: text(v, "qty"),
        notional: text(v, "notional"),
        limit_price: text(v, "limit_price"),
        filled_qty: text(v, "filled_qty").unwrap_or_else(|| "0".into()),
        filled_avg_price: text(v, "filled_avg_price"),
        status: Status::read(&need(v, "status")?),
        submitted_at: text(v, "submitted_at"),
        filled_at: text(v, "filled_at"),
        asset: Asset::read(v),
    })
}

pub fn order(v: &Value) -> Result<Order, String> {
    order_fields(v).map_err(|k| unread("order", &k, v))
}

pub fn orders(v: &Value) -> Result<Vec<Order>, String> {
    let list = v.as_array().ok_or_else(|| unread("orders", "a list", v))?;
    list.iter().map(order).collect()
}

pub fn words(body: &str) -> String {
    let v: Option<Value> = serde_json::from_str(body).ok();
    match v.as_ref().and_then(|v| v["message"].as_str()) {
        Some(m) => m.chars().take(300).collect(),
        None => body.trim().chars().take(300).collect(),
    }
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
            "id": "61e69015-8549-4bfd-b9c3-01e75843f47d",
            "client_order_id": "me-20261204-SPY-buy",
            "symbol": "SPY", "side": "buy", "type": "limit", "order_type": "limit",
            "time_in_force": "day", "qty": "1.5", "notional": null,
            "limit_price": "600.25", "filled_qty": "0", "filled_avg_price": null,
            "status": "partially_filled", "submitted_at": "2026-12-04T15:00:00Z",
            "filled_at": null, "extended_hours": false
        })
    }

    #[test]
    fn an_order_reads_with_its_decimals_as_sent() {
        let o = order(&an_order()).unwrap();
        assert_eq!(o.side, Side::Buy);
        assert_eq!(o.qty.as_deref(), Some("1.5"));
        assert_eq!(o.limit_price.as_deref(), Some("600.25"));
        assert_eq!(o.notional, None);
        assert_eq!(o.status, Status::PartiallyFilled);
        assert!(!o.status.ended());
        assert_eq!(
            Status::read("held_somewhere"),
            Status::Other("held_somewhere".into())
        );
        assert!(!Status::read("held_somewhere").ended());
        assert!(Status::read("filled").ended());
        assert_eq!(
            Status::read("held_somewhere").word(),
            "unknown: held_somewhere"
        );
    }

    #[test]
    fn positions_and_orders_read_their_asset_class_and_one_without_it_is_never_crypto() {
        let p = positions(&json!([
            {"symbol": "BTCUSD", "qty": "0.0001", "side": "long", "asset_class": "crypto"},
            {"symbol": "SPY", "qty": "1", "side": "long", "asset_class": "us_equity"},
            {"symbol": "BTCUSD", "qty": "1", "side": "long"},
            {"symbol": "X", "qty": "1", "side": "long", "asset_class": "us_option"},
            {"symbol": "Y", "qty": "1", "side": "long", "asset_class": 7}
        ]))
        .unwrap();
        let a: Vec<Asset> = p.iter().map(|p| p.asset.clone()).collect();
        assert_eq!(
            a,
            [
                Asset::Crypto,
                Asset::Stock,
                Asset::Stock,
                Asset::Other("us_option".into()),
                Asset::Other("not a word".into())
            ]
        );
        let mut o = an_order();
        assert_eq!(order(&o).unwrap().asset, Asset::Stock);
        o["asset_class"] = json!("crypto");
        o["symbol"] = json!("BTC/USD");
        o["time_in_force"] = json!("gtc");
        let c = order(&o).unwrap();
        assert!(c.asset.is_crypto());
        assert_eq!(c.symbol, "BTC/USD");
        o["asset_class"] = json!("crypto_perp");
        assert!(!order(&o).unwrap().asset.is_crypto());
    }

    #[test]
    fn crypto_assets_read_strictly_with_their_steps_as_written() {
        let l = crypto_assets(&json!([{
            "id": "276e2673-764b-4ab6-a611-caf665ca6340", "class": "crypto", "exchange": "CRYPTO",
            "symbol": "BTC/USD", "name": "Bitcoin", "status": "active", "tradable": true,
            "marginable": false, "shortable": false, "easy_to_borrow": false, "fractionable": true,
            "min_order_size": "0.0001", "min_trade_increment": "0.0001", "price_increment": "1"
        }]))
        .unwrap();
        assert_eq!(l[0].symbol, "BTC/USD");
        assert!(l[0].tradable);
        assert_eq!(l[0].min_order_size.as_deref(), Some("0.0001"));
        assert_eq!(l[0].price_increment.as_deref(), Some("1"));
        for bad in [
            json!([{"class": "us_equity", "symbol": "SPY", "status": "active", "tradable": true}]),
            json!([{"class": "crypto", "symbol": "BTC/USD", "status": "active"}]),
            json!([{"class": "crypto", "symbol": "BTC/USD", "status": "active", "tradable": "yes"}]),
            json!([{"class": "crypto", "status": "active", "tradable": true}]),
            json!({"assets": []}),
        ] {
            assert!(crypto_assets(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn every_status_word_reads_and_an_unknown_one_is_never_filled_or_done() {
        for w in STATUS_WORDS {
            let s = Status::read(w);
            assert!(!matches!(s, Status::Other(_)), "{w}");
            assert_eq!(s.word(), w);
        }
        for w in ["FILLED", "fill", "done", "", "cancelled", "filled "] {
            let s = Status::read(w);
            assert_eq!(s, Status::Other(w.into()));
            assert!(!s.ended(), "{w}");
            assert_eq!(s.word(), format!("unknown: {w}"));
        }
        let o = order(&json!({
            "id": "a1", "client_order_id": "me-1", "symbol": "SPY", "side": "buy",
            "type": "market", "time_in_force": "day", "qty": "1",
            "filled_qty": "0", "status": "parked"
        }))
        .unwrap();
        assert_eq!(o.status.word(), "unknown: parked");
        assert!(!o.status.ended());
    }

    #[test]
    fn an_account_reads_with_its_number_masked() {
        let a = account(&json!({
            "account_number": "PA3ABCDEF789", "status": "ACTIVE", "currency": "USD",
            "cash": "100000", "buying_power": "200000", "equity": "100000",
            "trading_blocked": false, "account_blocked": false
        }))
        .unwrap();
        assert_eq!(a.number, "…789");
        assert_eq!(a.cash, "100000");
        assert!(!a.trading_blocked);
        assert!(a.figures.is_empty());
        let dbg = format!("{a:?}");
        assert!(!dbg.contains("PA3ABCDEF"));
    }

    #[test]
    fn money_fields_read_only_when_given_and_never_change_buying_power() {
        let a = account(&json!({
            "account_number": "PA3ABCDEF789", "status": "ACTIVE",
            "cash": "100", "buying_power": "400", "regt_buying_power": "200",
            "options_buying_power": 150, "maintenance_margin": "30", "initial_margin": null,
            "unknown_field": "9"
        }))
        .unwrap();
        assert_eq!(a.buying_power, "400");
        assert_eq!(
            a.figures,
            vec![
                ("regt_buying_power", "200".to_string()),
                ("options_buying_power", "150".to_string()),
                ("maintenance_margin", "30".to_string()),
            ]
        );
    }

    #[test]
    fn two_accounts_whose_numbers_end_alike_keep_different_ids() {
        let read = |n: &str| {
            account(&json!({
                "account_number": n, "status": "ACTIVE",
                "cash": "1", "buying_power": "1"
            }))
            .unwrap()
        };
        let (a, b) = (read("PA3ABCDEF789"), read("PA3XYZXYZ789"));
        assert_eq!(a.number, b.number);
        assert_ne!(a.id, b.id);
        assert_eq!(a.id, read("PA3ABCDEF789").id);
        assert!(!format!("{:?}", a.id).contains("PA3"));
        let e = account(&json!({
            "account_number": "  ", "status": "ACTIVE", "cash": "1", "buying_power": "1"
        }))
        .unwrap_err();
        assert!(e.contains("account_number"), "{e}");
    }

    #[test]
    fn an_account_number_as_text_or_as_a_number_is_one_identity_to_both_readers() {
        let full = |n: Value| json!({"account_number": n, "status": "ACTIVE", "cash": "1", "buying_power": "1"});
        let want = account_id(&json!({"account_number": "12345678"})).unwrap();
        for n in [json!("12345678"), json!(" 12345678 "), json!(12345678)] {
            assert_eq!(
                account_id(&json!({ "account_number": n.clone() })).unwrap(),
                want
            );
            assert_eq!(account(&full(n)).unwrap().id, want);
        }
        for n in [
            json!(""),
            json!("   "),
            Value::Null,
            json!(true),
            json!({}),
            json!([]),
        ] {
            assert!(
                account_id(&json!({ "account_number": n.clone() })).is_err(),
                "{n}"
            );
            assert!(account(&full(n.clone())).is_err(), "{n}");
        }
    }

    #[test]
    fn an_answer_that_does_not_read_is_told_by_its_shape_alone() {
        let mut o = an_order();
        o["side"] = json!("sideways");
        let e = order(&o).unwrap_err();
        assert!(e.contains("(side)"), "{e}");
        assert!(e.contains("\"symbol\":\"string\""), "{e}");
        assert!(
            !e.contains("SPY") && !e.contains("600.25") && !e.contains("sideways"),
            "{e}"
        );
        let e = positions(&json!({"x": 1})).unwrap_err();
        assert!(e.contains("a list"), "{e}");
        let e = account(&json!({"status": "ACTIVE"})).unwrap_err();
        assert!(e.contains("account_number"), "{e}");
    }

    #[test]
    fn alpaca_s_message_is_its_words() {
        assert_eq!(
            words(r#"{"code":40310000,"message":"insufficient buying power"}"#),
            "insufficient buying power"
        );
        assert_eq!(words("  plain text  "), "plain text");
    }
}
