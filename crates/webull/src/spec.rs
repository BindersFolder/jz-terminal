use serde_json::json;

use crate::shapes::{Coin, CoinStatus, Side};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrderType {
    Market,
    Limit,
}

impl OrderType {
    pub fn word(self) -> &'static str {
        match self {
            OrderType::Market => "MARKET",
            OrderType::Limit => "LIMIT",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TradingSession {
    Core,
    All,
    Night,
}

impl TradingSession {
    pub fn word(self) -> &'static str {
        match self {
            TradingSession::Core => "CORE",
            TradingSession::All => "ALL",
            TradingSession::Night => "NIGHT",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Draft<'a> {
    pub symbol: &'a str,
    pub side: Side,
    pub order_type: OrderType,
    pub quantity: &'a str,
    pub limit_price: Option<&'a str>,
    /// The caller's own price per share, up to 4 decimals. A fraction of a
    /// share needs it: this crate holds no prices, and Webull wants at
    /// least $5.00 of value.
    pub ref_price: Option<&'a str>,
    pub client_order_id: &'a str,
    pub session: TradingSession,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    NotANumber(&'static str),
    NotAboveZero(&'static str),
    TooManyDecimals(&'static str, usize),
    TooLarge(&'static str),
    LimitMissing,
    LimitOnMarket,
    FractionWithLimit,
    FractionOverOne,
    FractionNeedsPrice,
    FractionUnderMinimum,
    Symbol,
    ClientOrderId,
    OutsideCoreNeedsLimit,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::NotANumber(w) => write!(f, "the {w} is not a plain number"),
            Refusal::NotAboveZero(w) => write!(f, "the {w} must be above zero"),
            Refusal::TooManyDecimals(w, n) => write!(f, "the {w} takes at most {n} decimals"),
            Refusal::TooLarge(w) => write!(f, "the {w} is too large"),
            Refusal::LimitMissing => f.write_str("a limit order needs a limit price"),
            Refusal::LimitOnMarket => f.write_str("a market order takes no limit price"),
            Refusal::FractionWithLimit => {
                f.write_str("a fraction of a share goes with a market order only")
            }
            Refusal::FractionOverOne => {
                f.write_str("a fraction of a share is more than 0 and at most 1 share")
            }
            Refusal::FractionNeedsPrice => {
                f.write_str("a fraction of a share needs the caller's price per share")
            }
            Refusal::FractionUnderMinimum => {
                f.write_str("a fraction of a share must be worth at least $5.00")
            }
            Refusal::Symbol => f.write_str("not a stock or ETF symbol"),
            Refusal::ClientOrderId => {
                f.write_str("the client_order_id must be 1 to 32 letters, digits, _ or -")
            }
            Refusal::OutsideCoreNeedsLimit => {
                f.write_str("outside the regular session an order is a limit")
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrderSpec {
    symbol: String,
    side: Side,
    quantity: String,
    limit_price: Option<String>,
    client_order_id: String,
    session: TradingSession,
}

pub fn client_order_id_ok(cid: &str) -> bool {
    (1..=32).contains(&cid.len())
        && cid
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
}

pub fn account_id_ok(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
}

fn decimal(what: &'static str, t: &str, places: usize) -> Result<String, Refusal> {
    let (neg, t) = match t.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, t),
    };
    let (whole, frac) = t.split_once('.').unwrap_or((t, ""));
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if whole.is_empty() || !digits(whole) || !digits(frac) || (t.contains('.') && frac.is_empty()) {
        return Err(Refusal::NotANumber(what));
    }
    if neg || !t.bytes().any(|b| (b'1'..=b'9').contains(&b)) {
        return Err(Refusal::NotAboveZero(what));
    }
    if frac.len() > places {
        return Err(Refusal::TooManyDecimals(what, places));
    }
    if whole.trim_start_matches('0').len() > 9 {
        return Err(Refusal::TooLarge(what));
    }
    Ok(t.to_string())
}

fn limit(p: &str) -> Result<String, Refusal> {
    let p = decimal("limit price", p, 4)?;
    let (whole, frac) = p.split_once('.').unwrap_or((&p, ""));
    if whole.trim_start_matches('0').is_empty() || frac.len() <= 2 {
        Ok(p)
    } else {
        Err(Refusal::TooManyDecimals("limit price", 2))
    }
}

fn at_most_one(q: &str) -> bool {
    let (whole, frac) = q.split_once('.').unwrap_or((q, ""));
    match whole.trim_start_matches('0') {
        "" => true,
        "1" => frac.bytes().all(|b| b == b'0'),
        _ => false,
    }
}

const MIN_FRACTION_VALUE: u128 = 5_000_000_000;

fn scaled(t: &str, places: usize) -> u128 {
    let (whole, frac) = t.split_once('.').unwrap_or((t, ""));
    let digits = format!("{whole}{frac:0<places$}");
    digits.parse().unwrap_or(0)
}

fn symbol_ok(s: &str) -> bool {
    (1..=10).contains(&s.len())
        && s.starts_with(|c: char| c.is_ascii_uppercase())
        && s.chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '.')
        && !pair_form(s)
}

/// A coin's form, BTCUSD: six letters or more with no class dot, ending in a quote coin. No US
/// stock ticker is that long.
fn pair_form(s: &str) -> bool {
    s.len() >= 6
        && !s.contains('.')
        && ["USD", "USDT", "USDC", "BTC"]
            .iter()
            .any(|q| s.ends_with(q))
}

/// Four or five letters ending in USD: a stock ticker or a coin. The pattern cannot tell; only
/// Webull's coin list can.
pub fn coin_or_stock(s: &str) -> bool {
    (4..=5).contains(&s.len()) && !s.contains('.') && s.ends_with("USD")
}

impl OrderSpec {
    pub fn new(d: &Draft) -> Result<Self, Refusal> {
        if !symbol_ok(d.symbol) {
            return Err(Refusal::Symbol);
        }
        if !client_order_id_ok(d.client_order_id) {
            return Err(Refusal::ClientOrderId);
        }
        let quantity = decimal("quantity", d.quantity, 5)?;
        let limit_price = match (d.order_type, d.limit_price) {
            (OrderType::Market, Some(_)) => return Err(Refusal::LimitOnMarket),
            (OrderType::Market, None) => None,
            (OrderType::Limit, None) => return Err(Refusal::LimitMissing),
            (OrderType::Limit, Some(p)) => Some(limit(p)?),
        };
        if d.session != TradingSession::Core && limit_price.is_none() {
            return Err(Refusal::OutsideCoreNeedsLimit);
        }
        if quantity.contains('.') {
            if limit_price.is_some() {
                return Err(Refusal::FractionWithLimit);
            }
            if !at_most_one(&quantity) {
                return Err(Refusal::FractionOverOne);
            }
            let price = d.ref_price.ok_or(Refusal::FractionNeedsPrice)?;
            let price = decimal("reference price", price, 4)?;
            if scaled(&quantity, 5) * scaled(&price, 4) < MIN_FRACTION_VALUE {
                return Err(Refusal::FractionUnderMinimum);
            }
        }
        Ok(Self {
            symbol: d.symbol.to_string(),
            side: d.side,
            quantity,
            limit_price,
            client_order_id: d.client_order_id.to_string(),
            session: d.session,
        })
    }

    pub fn symbol(&self) -> &str {
        &self.symbol
    }

    pub fn side(&self) -> Side {
        self.side
    }

    pub fn quantity(&self) -> &str {
        &self.quantity
    }

    pub fn limit_price(&self) -> Option<&str> {
        self.limit_price.as_deref()
    }

    pub fn client_order_id(&self) -> &str {
        &self.client_order_id
    }

    pub(crate) fn body(&self, account_id: &str) -> String {
        let order_type = if self.limit_price.is_some() {
            OrderType::Limit
        } else {
            OrderType::Market
        };
        let mut o = json!({
            "client_order_id": self.client_order_id,
            "combo_type": "NORMAL",
            "symbol": self.symbol,
            "instrument_type": "EQUITY",
            "market": "US",
            "order_type": order_type.word(),
            "quantity": self.quantity,
            "side": self.side.word(),
            "time_in_force": "DAY",
            "support_trading_session": self.session.word(),
            "entrust_type": "QTY",
        });
        if let Some(p) = &self.limit_price {
            o["limit_price"] = json!(p);
        }
        json!({"account_id": account_id, "new_orders": [o]}).to_string()
    }
}

pub const CRYPTO_PLACES: usize = 8;
const PRICE_PLACES: usize = 10;
/// Webull's least crypto order, $2.00 ("$1.00 in NY, Guam, NMI"), in dollars: the floor of a
/// buy, and of a sale only where the coin's details give no least (a builder default).
pub const CRYPTO_MIN_DOLLARS: u128 = 2;

/// A crypto order before checks. Its own type, so a stock draft and a crypto draft cannot be
/// mixed: `OrderSpec` always writes EQUITY and `CryptoSpec` always writes CRYPTO.
#[derive(Debug, Clone, Copy)]
pub struct CryptoDraft<'a> {
    pub coin: &'a Coin,
    pub side: Side,
    pub order_type: OrderType,
    pub quantity: &'a str,
    pub limit_price: Option<&'a str>,
    /// The caller's own price per coin for a MARKET order's value check: this crate holds no
    /// prices.
    pub ref_price: Option<&'a str>,
    pub client_order_id: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CryptoRefusal {
    Number(Refusal),
    Symbol,
    ClientOrderId,
    NotTradable(String),
    LiquidateOnly,
    NoPriceStep,
    OffStep(String),
    MarketNeedsPrice,
    UnderMinimum(String),
    BadProfile(&'static str),
    OffLot(String),
    UnderQty(String),
    OverQty(String),
    OverAmount(String),
}

impl std::fmt::Display for CryptoRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CryptoRefusal::Number(r) => write!(f, "{r}"),
            CryptoRefusal::Symbol => f.write_str("not a coin symbol from Webull's coin list"),
            CryptoRefusal::ClientOrderId => {
                f.write_str("the client_order_id must be 1 to 32 letters, digits, _ or -")
            }
            CryptoRefusal::NotTradable(s) => write!(f, "Webull lists this coin as {s}"),
            CryptoRefusal::LiquidateOnly => {
                f.write_str("Webull lists this coin as liquidate only: a sale, never a buy")
            }
            CryptoRefusal::NoPriceStep => {
                f.write_str("Webull's coin details give no usable price step for this coin")
            }
            CryptoRefusal::OffStep(s) => write!(f, "the limit price is not a whole number of {s}"),
            CryptoRefusal::MarketNeedsPrice => {
                f.write_str("a market buy needs a price per coin and none was read: use a limit")
            }
            CryptoRefusal::UnderMinimum(m) => {
                write!(f, "a crypto order must be worth at least ${m}")
            }
            CryptoRefusal::BadProfile(k) => {
                write!(f, "Webull's coin details give a {k} that does not read")
            }
            CryptoRefusal::OffLot(s) => write!(f, "the quantity is not a whole number of {s}"),
            CryptoRefusal::UnderQty(s) => write!(f, "the quantity is under this coin's least, {s}"),
            CryptoRefusal::OverQty(s) => write!(f, "the quantity is over this coin's most, {s}"),
            CryptoRefusal::OverAmount(s) => {
                write!(f, "a crypto order in this coin is worth at most ${s}")
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CryptoSpec {
    symbol: String,
    side: Side,
    quantity: String,
    limit_price: Option<String>,
    client_order_id: String,
}

pub fn crypto_symbol_ok(s: &str) -> bool {
    (4..=16).contains(&s.len())
        && s.ends_with("USD")
        && s.starts_with(|c: char| c.is_ascii_uppercase())
        && s.chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
}

/// A profile size: absent is no check, present but not a plain number above zero refuses.
fn profile(
    t: &Option<String>,
    what: &'static str,
    places: usize,
) -> Result<Option<u128>, CryptoRefusal> {
    match t.as_deref().map(str::trim) {
        None => Ok(None),
        Some(t) => decimal(what, t, places)
            .map(|t| Some(scaled(&t, places)))
            .map_err(|_| CryptoRefusal::BadProfile(what)),
    }
}

fn coin_number(t: &Option<String>) -> Option<u128> {
    let t = t.as_deref()?.trim();
    decimal("coin detail", t, PRICE_PLACES)
        .ok()
        .map(|t| scaled(&t, PRICE_PLACES))
}

impl CryptoSpec {
    pub fn new(d: &CryptoDraft) -> Result<Self, CryptoRefusal> {
        let coin = d.coin;
        if !crypto_symbol_ok(&coin.symbol) {
            return Err(CryptoRefusal::Symbol);
        }
        if !client_order_id_ok(d.client_order_id) {
            return Err(CryptoRefusal::ClientOrderId);
        }
        match (&coin.status, d.side) {
            (CoinStatus::Tradable, _) | (CoinStatus::LiquidateOnly, Side::Sell) => {}
            (CoinStatus::LiquidateOnly, Side::Buy) => return Err(CryptoRefusal::LiquidateOnly),
            (CoinStatus::NotTradable, _) => {
                return Err(CryptoRefusal::NotTradable("not tradable".into()));
            }
            (CoinStatus::Other(s), _) => return Err(CryptoRefusal::NotTradable(s.clone())),
        }
        let num = CryptoRefusal::Number;
        let quantity = decimal("quantity", d.quantity, CRYPTO_PLACES).map_err(num)?;
        let limit_price = match (d.order_type, d.limit_price) {
            (OrderType::Market, Some(_)) => return Err(num(Refusal::LimitOnMarket)),
            (OrderType::Market, None) => None,
            (OrderType::Limit, None) => return Err(num(Refusal::LimitMissing)),
            (OrderType::Limit, Some(p)) => {
                Some(decimal("limit price", p, PRICE_PLACES).map_err(num)?)
            }
        };
        let step = coin_number(&coin.price_step)
            .filter(|s| *s > 0)
            .ok_or(CryptoRefusal::NoPriceStep)?;
        // A MARKET sale of a count of coins needs no price: what it is worth is Webull's to check.
        let price = match (&limit_price, d.ref_price) {
            (Some(p), _) => {
                if !scaled(p, PRICE_PLACES).is_multiple_of(step) {
                    return Err(CryptoRefusal::OffStep(
                        coin.price_step.clone().unwrap_or_default(),
                    ));
                }
                Some(p.clone())
            }
            (None, Some(r)) => Some(decimal("reference price", r, PRICE_PLACES).map_err(num)?),
            (None, None) if d.side == Side::Sell => None,
            (None, None) => return Err(CryptoRefusal::MarketNeedsPrice),
        };
        let one = 10u128.pow((CRYPTO_PLACES + PRICE_PLACES) as u32);
        let floor = CRYPTO_MIN_DOLLARS * one;
        let coin_min =
            coin_number(&coin.min_trade_amt).map(|m| m * 10u128.pow(CRYPTO_PLACES as u32));
        // A sale's least is the coin's own; the $2 floor is used where the coin gives none.
        let least = match d.side {
            Side::Sell => coin_min.unwrap_or(floor),
            Side::Buy => coin_min.map_or(floor, |m| m.max(floor)),
        };
        let value = price
            .as_ref()
            .map(|p| scaled(&quantity, CRYPTO_PLACES) * scaled(p, PRICE_PLACES));
        if value.is_some_and(|v| v < least) {
            let m = if least == floor {
                format!("{CRYPTO_MIN_DOLLARS}.00")
            } else {
                coin.min_trade_amt.clone().unwrap_or_default()
            };
            return Err(CryptoRefusal::UnderMinimum(m));
        }
        let q = scaled(&quantity, CRYPTO_PLACES);
        let said = |t: &Option<String>| t.clone().unwrap_or_default();
        if let Some(lot) = profile(&coin.lot_size, "lot size", CRYPTO_PLACES)?
            && !q.is_multiple_of(lot)
        {
            return Err(CryptoRefusal::OffLot(said(&coin.lot_size)));
        }
        if let Some(m) = profile(&coin.min_trade_qty, "least quantity", CRYPTO_PLACES)?
            && q < m
        {
            return Err(CryptoRefusal::UnderQty(said(&coin.min_trade_qty)));
        }
        if let Some(m) = profile(&coin.max_trade_qty, "most quantity", CRYPTO_PLACES)?
            && q > m
        {
            return Err(CryptoRefusal::OverQty(said(&coin.max_trade_qty)));
        }
        if let Some(m) = profile(&coin.max_trade_amt, "most amount", PRICE_PLACES)?
            && value.is_some_and(|v| v > m * 10u128.pow(CRYPTO_PLACES as u32))
        {
            return Err(CryptoRefusal::OverAmount(said(&coin.max_trade_amt)));
        }
        Ok(Self {
            symbol: coin.symbol.clone(),
            side: d.side,
            quantity,
            limit_price,
            client_order_id: d.client_order_id.to_string(),
        })
    }

    pub fn symbol(&self) -> &str {
        &self.symbol
    }

    pub fn side(&self) -> Side {
        self.side
    }

    pub fn quantity(&self) -> &str {
        &self.quantity
    }

    pub fn limit_price(&self) -> Option<&str> {
        self.limit_price.as_deref()
    }

    pub fn client_order_id(&self) -> &str {
        &self.client_order_id
    }

    /// MARKET goes IOC and LIMIT goes DAY, as Webull's crypto example; no session word.
    pub fn time_in_force(&self) -> &'static str {
        if self.limit_price.is_some() {
            "DAY"
        } else {
            "IOC"
        }
    }

    /// Webull's crypto example, field for field.
    pub(crate) fn body(&self, account_id: &str) -> String {
        let order_type = if self.limit_price.is_some() {
            OrderType::Limit
        } else {
            OrderType::Market
        };
        let mut o = json!({
            "combo_type": "NORMAL",
            "client_order_id": self.client_order_id,
            "symbol": self.symbol,
            "instrument_type": "CRYPTO",
            "market": "US",
            "order_type": order_type.word(),
            "quantity": self.quantity,
            "side": self.side.word(),
            "time_in_force": self.time_in_force(),
            "entrust_type": "QTY",
        });
        if let Some(p) = &self.limit_price {
            o["limit_price"] = json!(p);
        }
        json!({"account_id": account_id, "new_orders": [o]}).to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn draft() -> Draft<'static> {
        Draft {
            symbol: "AAPL",
            side: Side::Buy,
            order_type: OrderType::Market,
            quantity: "1",
            limit_price: None,
            ref_price: None,
            client_order_id: "me-20261204-AAPL-buy",
            session: TradingSession::Core,
        }
    }

    fn body(d: Draft) -> Value {
        serde_json::from_str(&OrderSpec::new(&d).unwrap().body("SBX1")).unwrap()
    }

    #[test]
    fn a_limit_order_goes_in_webull_s_form_with_numbers_as_strings() {
        let b = body(Draft {
            order_type: OrderType::Limit,
            limit_price: Some("180.00"),
            ref_price: None,
            quantity: "10",
            ..draft()
        });
        assert_eq!(b["account_id"], "SBX1");
        let o = &b["new_orders"][0];
        assert_eq!(b["new_orders"].as_array().unwrap().len(), 1);
        for (k, v) in [
            ("client_order_id", "me-20261204-AAPL-buy"),
            ("combo_type", "NORMAL"),
            ("symbol", "AAPL"),
            ("instrument_type", "EQUITY"),
            ("market", "US"),
            ("order_type", "LIMIT"),
            ("limit_price", "180.00"),
            ("quantity", "10"),
            ("side", "BUY"),
            ("time_in_force", "DAY"),
            ("support_trading_session", "CORE"),
            ("entrust_type", "QTY"),
        ] {
            assert_eq!(o[k], Value::String(v.into()), "{k}");
        }
        assert_eq!(o.as_object().unwrap().len(), 12);
        assert!(o.get("qty").is_none() && o.get("total_cash_amount").is_none());
    }

    #[test]
    fn outside_the_regular_session_a_whole_share_limit_goes_as_all_or_night() {
        for s in [TradingSession::All, TradingSession::Night] {
            let b = body(Draft {
                order_type: OrderType::Limit,
                limit_price: Some("9.50"),
                quantity: "10",
                session: s,
                ..draft()
            });
            let o = &b["new_orders"][0];
            assert_eq!(o["support_trading_session"], s.word());
            assert_eq!(o["order_type"], "LIMIT");
            assert_eq!(o["time_in_force"], "DAY");
            assert_eq!(
                OrderSpec::new(&Draft {
                    session: s,
                    ..draft()
                }),
                Err(Refusal::OutsideCoreNeedsLimit)
            );
        }
    }

    #[test]
    fn the_body_is_compact_json() {
        let s = OrderSpec::new(&draft()).unwrap().body("SBX1");
        assert!(!s.contains(' ') && !s.contains('\n'), "{s}");
    }

    #[test]
    fn a_market_order_carries_no_limit_price_and_sells_go_as_sell() {
        let b = body(Draft {
            side: Side::Sell,
            ..draft()
        });
        let o = &b["new_orders"][0];
        assert_eq!(o["order_type"], "MARKET");
        assert_eq!(o["side"], "SELL");
        assert!(o.get("limit_price").is_none());
    }

    #[test]
    fn a_fraction_goes_as_a_market_order_of_at_most_one_share() {
        let b = body(Draft {
            quantity: "0.5",
            ref_price: Some("600"),
            ..draft()
        });
        assert_eq!(b["new_orders"][0]["quantity"], "0.5");
        for q in ["1.0", "1", "0.5", "1.00000"] {
            assert!(
                OrderSpec::new(&Draft {
                    quantity: q,
                    ref_price: Some("600"),
                    ..draft()
                })
                .is_ok(),
                "{q}"
            );
        }
        for (q, why) in [
            ("1.5", Refusal::FractionOverOne),
            ("2.0", Refusal::FractionOverOne),
            ("10.25", Refusal::FractionOverOne),
            ("0", Refusal::NotAboveZero("quantity")),
            ("0.0", Refusal::NotAboveZero("quantity")),
            ("0.000001", Refusal::TooManyDecimals("quantity", 5)),
        ] {
            assert_eq!(
                OrderSpec::new(&Draft {
                    quantity: q,
                    ..draft()
                }),
                Err(why),
                "{q}"
            );
        }
        for q in ["0.5", "1.0"] {
            assert_eq!(
                OrderSpec::new(&Draft {
                    quantity: q,
                    order_type: OrderType::Limit,
                    limit_price: Some("180"),
                    ..draft()
                }),
                Err(Refusal::FractionWithLimit),
                "{q}"
            );
        }
        assert!(
            OrderSpec::new(&Draft {
                quantity: "3",
                order_type: OrderType::Limit,
                limit_price: Some("180"),
                ..draft()
            })
            .is_ok()
        );
    }

    #[test]
    fn a_fraction_needs_a_reference_price_and_five_dollars_of_value() {
        let f = |q, p| {
            OrderSpec::new(&Draft {
                quantity: q,
                ref_price: p,
                ..draft()
            })
        };
        assert_eq!(f("0.5", None), Err(Refusal::FractionNeedsPrice));
        assert_eq!(f("1.0", None), Err(Refusal::FractionNeedsPrice));
        for bad in ["", "abc", "-5", "0", "0.00", "10.00001", "1e3"] {
            assert!(f("0.5", Some(bad)).is_err(), "{bad}");
        }
        assert_eq!(
            f("0.00001", Some("600")),
            Err(Refusal::FractionUnderMinimum)
        );
        assert_eq!(f("0.5", Some("9.99")), Err(Refusal::FractionUnderMinimum));
        assert_eq!(f("1.0", Some("4.9999")), Err(Refusal::FractionUnderMinimum));
        assert!(f("0.5", Some("10")).is_ok());
        assert!(f("0.5", Some("10.00")).is_ok());
        assert!(f("1.0", Some("5")).is_ok());
        assert!(f("0.00001", Some("500000")).is_ok());
        assert!(f("1", None).is_ok());
        assert!(f("1", Some("0.01")).is_ok());
    }

    #[test]
    fn a_limit_price_takes_2_decimals_from_1_dollar_and_4_under() {
        let ok = |p| {
            OrderSpec::new(&Draft {
                order_type: OrderType::Limit,
                limit_price: Some(p),
                ..draft()
            })
        };
        assert!(ok("180.12").is_ok());
        assert!(ok("0.1234").is_ok());
        assert_eq!(
            ok("180.123"),
            Err(Refusal::TooManyDecimals("limit price", 2))
        );
        assert_eq!(
            ok("0.12345"),
            Err(Refusal::TooManyDecimals("limit price", 4))
        );
        assert_eq!(ok("-1"), Err(Refusal::NotAboveZero("limit price")));
        assert_eq!(ok("1e3"), Err(Refusal::NotANumber("limit price")));
        assert_eq!(
            OrderSpec::new(&Draft {
                order_type: OrderType::Limit,
                ..draft()
            }),
            Err(Refusal::LimitMissing)
        );
        assert_eq!(
            OrderSpec::new(&Draft {
                limit_price: Some("1"),
                ..draft()
            }),
            Err(Refusal::LimitOnMarket)
        );
    }

    fn btc() -> Coin {
        Coin {
            symbol: "BTCUSD".into(),
            status: CoinStatus::Tradable,
            price_step: Some("0.01".into()),
            lot_size: Some("0.00000001".into()),
            min_trade_amt: None,
            max_trade_amt: None,
            min_trade_qty: None,
            max_trade_qty: None,
        }
    }

    fn coin_draft(coin: &Coin) -> CryptoDraft<'_> {
        CryptoDraft {
            coin,
            side: Side::Buy,
            order_type: OrderType::Limit,
            quantity: "0.003",
            limit_price: Some("80000"),
            ref_price: None,
            client_order_id: "me-20261213-BTCUSD-buy",
        }
    }

    fn crypto_body(d: CryptoDraft) -> Value {
        serde_json::from_str(&CryptoSpec::new(&d).unwrap().body("CRYPTO1")).unwrap()
    }

    #[test]
    fn a_crypto_limit_is_webull_s_example_field_for_field() {
        let c = btc();
        let b = crypto_body(coin_draft(&c));
        assert_eq!(b.as_object().unwrap().len(), 2);
        assert_eq!(b["account_id"], "CRYPTO1");
        assert_eq!(b["new_orders"].as_array().unwrap().len(), 1);
        let o = &b["new_orders"][0];
        for (k, v) in [
            ("combo_type", "NORMAL"),
            ("client_order_id", "me-20261213-BTCUSD-buy"),
            ("symbol", "BTCUSD"),
            ("instrument_type", "CRYPTO"),
            ("market", "US"),
            ("order_type", "LIMIT"),
            ("limit_price", "80000"),
            ("quantity", "0.003"),
            ("side", "BUY"),
            ("time_in_force", "DAY"),
            ("entrust_type", "QTY"),
        ] {
            assert_eq!(o[k], Value::String(v.into()), "{k}");
        }
        assert_eq!(o.as_object().unwrap().len(), 11);
        assert!(o.get("support_trading_session").is_none());
    }

    #[test]
    fn a_crypto_market_order_is_ioc_with_no_price_and_a_limit_is_day() {
        let c = btc();
        let b = crypto_body(CryptoDraft {
            order_type: OrderType::Market,
            limit_price: None,
            ref_price: Some("80000.5"),
            side: Side::Sell,
            ..coin_draft(&c)
        });
        let o = &b["new_orders"][0];
        assert_eq!(o["order_type"], "MARKET");
        assert_eq!(o["time_in_force"], "IOC");
        assert_eq!(o["side"], "SELL");
        assert_eq!(o["instrument_type"], "CRYPTO");
        assert!(o.get("limit_price").is_none() && o.get("support_trading_session").is_none());
        assert_eq!(o.as_object().unwrap().len(), 10);
        let s = CryptoSpec::new(&coin_draft(&c)).unwrap();
        assert_eq!(s.time_in_force(), "DAY");
        assert_eq!(
            CryptoSpec::new(&CryptoDraft {
                order_type: OrderType::Market,
                ..coin_draft(&c)
            }),
            Err(CryptoRefusal::Number(Refusal::LimitOnMarket))
        );
        assert_eq!(
            CryptoSpec::new(&CryptoDraft {
                limit_price: None,
                ..coin_draft(&c)
            }),
            Err(CryptoRefusal::Number(Refusal::LimitMissing))
        );
        assert_eq!(
            CryptoSpec::new(&CryptoDraft {
                order_type: OrderType::Market,
                limit_price: None,
                ..coin_draft(&c)
            }),
            Err(CryptoRefusal::MarketNeedsPrice)
        );
    }

    #[test]
    fn eight_decimals_are_taken_and_nine_refused_never_trimmed() {
        let c = btc();
        let q = |q| {
            CryptoSpec::new(&CryptoDraft {
                quantity: q,
                ..coin_draft(&c)
            })
        };
        assert_eq!(q("0.12345678").unwrap().quantity(), "0.12345678");
        assert_eq!(
            q("0.123456789"),
            Err(CryptoRefusal::Number(Refusal::TooManyDecimals(
                "quantity", 8
            )))
        );
        assert_eq!(q("1.00000000").unwrap().quantity(), "1.00000000");
        for bad in ["", "abc", "1.", ".5", "-1", "1e-8", "0", "0.00000000"] {
            assert!(q(bad).is_err(), "{bad}");
        }
        assert!(q("12.5").is_ok(), "no up-to-one rule for coins");
    }

    #[test]
    fn under_two_dollars_is_refused_and_the_coin_s_own_least_counts_when_higher() {
        let c = btc();
        let v = |q, p| {
            CryptoSpec::new(&CryptoDraft {
                quantity: q,
                limit_price: Some(p),
                ..coin_draft(&c)
            })
        };
        assert!(v("0.00002500", "80000").is_ok(), "exactly $2.00");
        assert_eq!(
            v("0.00002499", "80000"),
            Err(CryptoRefusal::UnderMinimum("2.00".into()))
        );
        assert_eq!(
            v("0.00000001", "80000"),
            Err(CryptoRefusal::UnderMinimum("2.00".into()))
        );
        let m = |q, r| {
            CryptoSpec::new(&CryptoDraft {
                quantity: q,
                order_type: OrderType::Market,
                limit_price: None,
                ref_price: Some(r),
                side: Side::Sell,
                ..coin_draft(&c)
            })
        };
        assert!(m("1", "2").is_ok());
        assert_eq!(
            m("1", "1.99"),
            Err(CryptoRefusal::UnderMinimum("2.00".into()))
        );
        let five = Coin {
            min_trade_amt: Some("5".into()),
            ..btc()
        };
        let f = |q| {
            CryptoSpec::new(&CryptoDraft {
                quantity: q,
                ..coin_draft(&five)
            })
        };
        assert_eq!(f("0.00006"), Err(CryptoRefusal::UnderMinimum("5".into())));
        assert!(f("0.0000625").is_ok());
        let one = Coin {
            min_trade_amt: Some("1".into()),
            ..btc()
        };
        assert_eq!(
            CryptoSpec::new(&CryptoDraft {
                quantity: "0.00002",
                ..coin_draft(&one)
            }),
            Err(CryptoRefusal::UnderMinimum("2.00".into())),
            "never below Webull's $2"
        );
    }

    // Order rule A5: a sale's least is the coin's own; $2 only where the coin gives none.
    #[test]
    fn a_sale_s_least_is_the_coin_s_own_and_two_dollars_only_where_it_gives_none() {
        let one = Coin {
            min_trade_amt: Some("1".into()),
            ..btc()
        };
        let sale = |c, q| {
            CryptoSpec::new(&CryptoDraft {
                side: Side::Sell,
                quantity: q,
                limit_price: Some("50000"),
                ..coin_draft(c)
            })
        };
        assert!(sale(&one, "0.00003").is_ok(), "$1.50 over the coin's $1");
        assert_eq!(
            sale(&one, "0.00001"),
            Err(CryptoRefusal::UnderMinimum("1".into())),
            "$0.50"
        );
        assert_eq!(
            sale(&btc(), "0.00003"),
            Err(CryptoRefusal::UnderMinimum("2.00".into())),
            "no least given: the $2 default"
        );
        assert_eq!(
            CryptoSpec::new(&CryptoDraft {
                quantity: "0.00003",
                limit_price: Some("50000"),
                ..coin_draft(&one)
            }),
            Err(CryptoRefusal::UnderMinimum("2.00".into())),
            "a buy as before"
        );
    }

    // Order rule A5: a MARKET sale of a count of coins needs no price; a buy still does.
    #[test]
    fn a_market_sale_by_coins_needs_no_price_and_a_buy_is_told_to_use_a_limit() {
        let c = btc();
        let m = |side| {
            CryptoSpec::new(&CryptoDraft {
                side,
                order_type: OrderType::Market,
                limit_price: None,
                ref_price: None,
                ..coin_draft(&c)
            })
        };
        let s = m(Side::Sell).unwrap();
        assert_eq!(s.quantity(), "0.003");
        let b: Value = serde_json::from_str(&s.body("CRYPTO1")).unwrap();
        assert_eq!(b["new_orders"][0]["order_type"], "MARKET");
        assert!(b["new_orders"][0].get("limit_price").is_none());
        assert_eq!(m(Side::Buy), Err(CryptoRefusal::MarketNeedsPrice));
        assert!(
            CryptoRefusal::MarketNeedsPrice
                .to_string()
                .contains("use a limit")
        );
        let tiny = CryptoSpec::new(&CryptoDraft {
            side: Side::Sell,
            order_type: OrderType::Market,
            limit_price: None,
            ref_price: None,
            quantity: "0.00000001",
            ..coin_draft(&c)
        });
        assert!(tiny.is_ok(), "Webull's own least is Webull's to apply");
    }

    #[test]
    fn a_price_off_the_coin_s_step_is_refused_and_no_step_means_no_order() {
        let c = btc();
        let p = |p| {
            CryptoSpec::new(&CryptoDraft {
                limit_price: Some(p),
                ..coin_draft(&c)
            })
        };
        assert!(p("80000.01").is_ok());
        assert!(p("80000.10").is_ok());
        assert_eq!(p("80000.015"), Err(CryptoRefusal::OffStep("0.01".into())));
        let doge = Coin {
            symbol: "DOGEUSD".into(),
            price_step: Some("0.00001".into()),
            ..btc()
        };
        let d = |p| {
            CryptoSpec::new(&CryptoDraft {
                quantity: "100",
                limit_price: Some(p),
                ..coin_draft(&doge)
            })
        };
        assert!(d("0.12345").is_ok());
        assert_eq!(d("0.123456"), Err(CryptoRefusal::OffStep("0.00001".into())));
        let five = Coin {
            price_step: Some("5".into()),
            ..btc()
        };
        assert!(CryptoSpec::new(&coin_draft(&five)).is_ok());
        assert_eq!(
            CryptoSpec::new(&CryptoDraft {
                limit_price: Some("80001"),
                ..coin_draft(&five)
            }),
            Err(CryptoRefusal::OffStep("5".into()))
        );
        for step in [None, Some("0"), Some("abc"), Some("-0.01"), Some("1e-2")] {
            let c = Coin {
                price_step: step.map(str::to_string),
                ..btc()
            };
            assert_eq!(
                CryptoSpec::new(&coin_draft(&c)),
                Err(CryptoRefusal::NoPriceStep),
                "{step:?}"
            );
        }
    }

    #[test]
    fn a_coin_not_tradable_is_refused_and_liquidate_only_takes_a_sale() {
        for (status, buy_ok, sell_ok) in [
            (CoinStatus::Tradable, true, true),
            (CoinStatus::LiquidateOnly, false, true),
            (CoinStatus::NotTradable, false, false),
            (CoinStatus::Other("XX".into()), false, false),
        ] {
            let c = Coin {
                status: status.clone(),
                ..btc()
            };
            for (side, ok) in [(Side::Buy, buy_ok), (Side::Sell, sell_ok)] {
                assert_eq!(
                    CryptoSpec::new(&CryptoDraft {
                        side,
                        ..coin_draft(&c)
                    })
                    .is_ok(),
                    ok,
                    "{status:?} {side:?}"
                );
            }
        }
        for s in ["", "BTC", "BTC/USD", "btcusd", "BTCEUR", "1BTCUSD", "AAPL"] {
            let c = Coin {
                symbol: s.into(),
                ..btc()
            };
            assert_eq!(
                CryptoSpec::new(&coin_draft(&c)),
                Err(CryptoRefusal::Symbol),
                "{s}"
            );
        }
        let c = btc();
        assert_eq!(
            CryptoSpec::new(&CryptoDraft {
                client_order_id: "a b",
                ..coin_draft(&c)
            }),
            Err(CryptoRefusal::ClientOrderId)
        );
    }

    #[test]
    fn a_coin_s_form_is_never_a_stock_symbol_and_real_tickers_still_are() {
        for s in ["BTCUSD", "ETHUSDT", "SOLUSDC", "ETHBTC", "DOGEUSD"] {
            assert_eq!(
                OrderSpec::new(&Draft {
                    symbol: s,
                    ..draft()
                }),
                Err(Refusal::Symbol),
                "{s}"
            );
        }
        for s in [
            "SPY", "GOOGL", "BRK.B", "BTC", "USD", "ABUSD", "AUSD", "IBIT",
        ] {
            assert!(
                OrderSpec::new(&Draft {
                    symbol: s,
                    ..draft()
                })
                .is_ok(),
                "{s}"
            );
        }
        assert!(coin_or_stock("ABUSD") && coin_or_stock("AUSD"));
        assert!(!coin_or_stock("USD") && !coin_or_stock("SPY") && !coin_or_stock("BTCUSD"));
    }

    #[test]
    fn the_coin_s_lot_least_and_most_quantity_and_most_amount_are_held() {
        let c = Coin {
            lot_size: Some("0.001".into()),
            min_trade_qty: Some("0.002".into()),
            max_trade_qty: Some("0.01".into()),
            max_trade_amt: Some("900".into()),
            ..btc()
        };
        let at = |q: &'static str, p: &'static str| {
            CryptoSpec::new(&CryptoDraft {
                quantity: q,
                limit_price: Some(p),
                ..coin_draft(&c)
            })
        };
        assert!(
            at("0.003", "80000").is_ok(),
            "on the lot, inside both bounds"
        );
        assert!(at("0.002", "80000").is_ok(), "the least quantity itself");
        assert_eq!(
            at("0.0025", "80000"),
            Err(CryptoRefusal::OffLot("0.001".into()))
        );
        assert_eq!(
            at("0.001", "80000"),
            Err(CryptoRefusal::UnderQty("0.002".into()))
        );
        assert_eq!(
            at("0.011", "80000"),
            Err(CryptoRefusal::OverQty("0.01".into()))
        );
        let rich = Coin {
            max_trade_qty: None,
            ..c.clone()
        };
        let over = |q: &'static str| {
            CryptoSpec::new(&CryptoDraft {
                quantity: q,
                limit_price: Some("90000"),
                ..coin_draft(&rich)
            })
        };
        assert!(over("0.01").is_ok(), "$900 exactly");
        assert_eq!(over("0.011"), Err(CryptoRefusal::OverAmount("900".into())));
        let market = CryptoSpec::new(&CryptoDraft {
            order_type: OrderType::Market,
            limit_price: None,
            ref_price: Some("90000"),
            quantity: "0.011",
            ..coin_draft(&rich)
        });
        assert_eq!(market, Err(CryptoRefusal::OverAmount("900".into())));
        for bad in ["", "abc", "-1", "0"] {
            let b = Coin {
                lot_size: Some(bad.into()),
                ..btc()
            };
            assert_eq!(
                CryptoSpec::new(&coin_draft(&b)),
                Err(CryptoRefusal::BadProfile("lot size")),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn a_stock_draft_never_writes_crypto_nor_a_crypto_draft_equity() {
        for d in [
            draft(),
            Draft {
                symbol: "ABUSD",
                ..draft()
            },
            Draft {
                order_type: OrderType::Limit,
                limit_price: Some("10"),
                session: TradingSession::Night,
                ..draft()
            },
        ] {
            let s = OrderSpec::new(&d).unwrap().body("SBX1");
            assert!(s.contains(r#""instrument_type":"EQUITY""#), "{s}");
            assert!(!s.contains("CRYPTO") && !s.contains("IOC"), "{s}");
        }
        let c = btc();
        for d in [
            coin_draft(&c),
            CryptoDraft {
                order_type: OrderType::Market,
                limit_price: None,
                ref_price: Some("80000"),
                ..coin_draft(&c)
            },
        ] {
            let s = CryptoSpec::new(&d).unwrap().body("C1");
            assert!(s.contains(r#""instrument_type":"CRYPTO""#), "{s}");
            assert!(
                !s.contains("EQUITY") && !s.contains("support_trading_session"),
                "{s}"
            );
        }
    }

    #[test]
    fn a_bad_symbol_quantity_or_client_order_id_is_refused() {
        for s in ["", "aapl", "AAPL OPT", "1AB", "ABCDEFGHIJK"] {
            assert_eq!(
                OrderSpec::new(&Draft {
                    symbol: s,
                    ..draft()
                }),
                Err(Refusal::Symbol),
                "{s}"
            );
        }
        let long = "a".repeat(33);
        for c in ["", "a b", "a.b", "x&y", long.as_str()] {
            assert_eq!(
                OrderSpec::new(&Draft {
                    client_order_id: c,
                    ..draft()
                }),
                Err(Refusal::ClientOrderId),
                "{c}"
            );
        }
        assert!(client_order_id_ok(&"a".repeat(32)));
        for q in ["", "abc", "1.", ".5", "+1", "1,000", "-1", "1e2"] {
            assert!(
                OrderSpec::new(&Draft {
                    quantity: q,
                    ..draft()
                })
                .is_err(),
                "{q}"
            );
        }
        assert_eq!(
            OrderSpec::new(&Draft {
                quantity: "1234567890",
                ..draft()
            }),
            Err(Refusal::TooLarge("quantity"))
        );
    }
}
