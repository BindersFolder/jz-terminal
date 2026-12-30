use serde_json::json;

use crate::calls::client_order_id_ok;
use crate::shapes::{CryptoAsset, Side};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrderType {
    Market,
    Limit,
}

#[derive(Debug, Clone, Copy)]
pub struct Draft<'a> {
    pub symbol: &'a str,
    pub side: Side,
    pub order_type: OrderType,
    pub qty: Option<&'a str>,
    pub notional: Option<&'a str>,
    pub limit_price: Option<&'a str>,
    pub client_order_id: &'a str,
    pub extended_hours: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    QtyAndNotional,
    NeitherQtyNorNotional,
    NotANumber(&'static str),
    NotAboveZero(&'static str),
    TooManyDecimals(&'static str, usize),
    TooLarge(&'static str),
    LimitMissing,
    LimitOnMarket,
    NotionalWithLimit,
    FractionWithLimit,
    Symbol,
    ClientOrderId,
    ExtendedNeedsLimit,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::QtyAndNotional => f.write_str("give shares or dollars, not both"),
            Refusal::NeitherQtyNorNotional => f.write_str("give shares or dollars"),
            Refusal::NotANumber(w) => write!(f, "the {w} is not a plain number"),
            Refusal::NotAboveZero(w) => write!(f, "the {w} must be above zero"),
            Refusal::TooManyDecimals(w, n) => write!(f, "the {w} takes at most {n} decimals"),
            Refusal::TooLarge(w) => write!(f, "the {w} is too large"),
            Refusal::LimitMissing => f.write_str("a limit order needs a limit price"),
            Refusal::LimitOnMarket => f.write_str("a market order takes no limit price"),
            Refusal::NotionalWithLimit => {
                f.write_str("a dollar amount goes with a market order only")
            }
            Refusal::FractionWithLimit => {
                f.write_str("a fraction of a share goes with a market order only")
            }
            Refusal::Symbol => f.write_str("not a stock or ETF symbol"),
            Refusal::ClientOrderId => {
                f.write_str("the client_order_id must be 1 to 48 letters, digits, _ - or .")
            }
            Refusal::ExtendedNeedsLimit => {
                f.write_str("outside the regular session an order is a limit")
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Amount {
    Qty(String),
    Notional(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrderSpec {
    symbol: String,
    side: Side,
    amount: Amount,
    limit_price: Option<String>,
    client_order_id: String,
    extended_hours: bool,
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

fn symbol_ok(s: &str) -> bool {
    (1..=10).contains(&s.len())
        && s.starts_with(|c: char| c.is_ascii_uppercase())
        && s.chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '.')
        && !old_pair_form(s)
}

/// Alpaca's old pair form, BTCUSD for BTC/USD: six letters or more with no class dot, ending in
/// a quote coin. No US stock ticker is that long.
fn old_pair_form(s: &str) -> bool {
    s.len() >= 6
        && !s.contains('.')
        && ["USD", "USDT", "USDC", "BTC"]
            .iter()
            .any(|q| s.ends_with(q))
}

/// Five letters ending in USD, such as ABUSD: a stock ticker or the old form of a pair like
/// AB/USD. The pattern cannot tell; only Alpaca's own asset for the symbol can.
pub fn pair_or_stock(s: &str) -> bool {
    s.len() == 5 && !s.contains('.') && s.ends_with("USD")
}

impl OrderSpec {
    pub fn new(d: &Draft) -> Result<Self, Refusal> {
        if !symbol_ok(d.symbol) {
            return Err(Refusal::Symbol);
        }
        if !client_order_id_ok(d.client_order_id) {
            return Err(Refusal::ClientOrderId);
        }
        let amount = match (d.qty, d.notional) {
            (Some(_), Some(_)) => return Err(Refusal::QtyAndNotional),
            (None, None) => return Err(Refusal::NeitherQtyNorNotional),
            (Some(q), None) => Amount::Qty(decimal("quantity", q, 9)?),
            (None, Some(n)) => Amount::Notional(decimal("dollar amount", n, 2)?),
        };
        let limit_price = match (d.order_type, d.limit_price) {
            (OrderType::Market, Some(_)) => return Err(Refusal::LimitOnMarket),
            (OrderType::Market, None) => None,
            (OrderType::Limit, None) => return Err(Refusal::LimitMissing),
            (OrderType::Limit, Some(p)) => Some(limit(p)?),
        };
        match &amount {
            _ if limit_price.is_none() => {}
            Amount::Notional(_) => return Err(Refusal::NotionalWithLimit),
            Amount::Qty(q) if q.contains('.') => return Err(Refusal::FractionWithLimit),
            Amount::Qty(_) => {}
        }
        if d.extended_hours && limit_price.is_none() {
            return Err(Refusal::ExtendedNeedsLimit);
        }
        Ok(Self {
            symbol: d.symbol.to_string(),
            side: d.side,
            amount,
            limit_price,
            client_order_id: d.client_order_id.to_string(),
            extended_hours: d.extended_hours,
        })
    }

    pub fn symbol(&self) -> &str {
        &self.symbol
    }

    pub fn side(&self) -> Side {
        self.side
    }

    pub fn amount(&self) -> &Amount {
        &self.amount
    }

    pub fn limit_price(&self) -> Option<&str> {
        self.limit_price.as_deref()
    }

    pub fn client_order_id(&self) -> &str {
        &self.client_order_id
    }

    pub(crate) fn body(&self) -> String {
        let mut b = json!({
            "symbol": self.symbol,
            "side": self.side.word(),
            "type": if self.limit_price.is_some() { "limit" } else { "market" },
            "time_in_force": "day",
            "client_order_id": self.client_order_id,
        });
        match &self.amount {
            Amount::Qty(q) => b["qty"] = json!(q),
            Amount::Notional(n) => b["notional"] = json!(n),
        }
        if let Some(p) = &self.limit_price {
            b["limit_price"] = json!(p);
        }
        if self.extended_hours {
            b["extended_hours"] = json!(true);
        }
        b.to_string()
    }
}

/// Alpaca's crypto time in force: "gtc, and ioc" only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CryptoTif {
    Gtc,
    Ioc,
}

impl CryptoTif {
    pub fn word(self) -> &'static str {
        match self {
            CryptoTif::Gtc => "gtc",
            CryptoTif::Ioc => "ioc",
        }
    }
}

const COIN_PLACES: usize = 9;
const PRICE_PLACES: usize = 9;
/// Alpaca's most for one crypto order: "must not exceed $200k in notional".
pub const CRYPTO_MAX_DOLLARS: u128 = 200_000;

/// A crypto order before checks. Its own type, so it cannot go where a stock order goes:
/// `OrderSpec` always writes `day` and a stock symbol; `CryptoSpec` writes gtc or ioc and a pair.
#[derive(Debug, Clone, Copy)]
pub struct CryptoDraft<'a> {
    pub asset: &'a CryptoAsset,
    pub side: Side,
    pub order_type: OrderType,
    pub qty: Option<&'a str>,
    pub notional: Option<&'a str>,
    pub limit_price: Option<&'a str>,
    /// The caller's own price per coin, for a market order's size checks: this crate holds no
    /// prices.
    pub ref_price: Option<&'a str>,
    pub time_in_force: CryptoTif,
    pub client_order_id: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CryptoRefusal {
    Number(Refusal),
    Symbol,
    NotTradable(String),
    NoIncrement(&'static str),
    OffIncrement(&'static str, String),
    UnderMinimum(String),
    OverMaximum,
    MarketNeedsPrice,
}

impl std::fmt::Display for CryptoRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CryptoRefusal::Number(r) => write!(f, "{r}"),
            CryptoRefusal::Symbol => {
                f.write_str("not a coin pair against USD from Alpaca's crypto list")
            }
            CryptoRefusal::NotTradable(s) => write!(f, "Alpaca lists this pair as {s}"),
            CryptoRefusal::NoIncrement(w) => {
                write!(f, "Alpaca's asset gives no usable {w} for this pair")
            }
            CryptoRefusal::OffIncrement(w, s) => write!(f, "the {w} is not a whole number of {s}"),
            CryptoRefusal::UnderMinimum(m) => write!(f, "a crypto order is at least {m} coins"),
            CryptoRefusal::OverMaximum => f.write_str("a crypto order must not exceed $200,000"),
            CryptoRefusal::MarketNeedsPrice => f.write_str(
                "a market buy, or a sale in dollars, needs a price per coin and none was read: use a limit",
            ),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CryptoSpec {
    symbol: String,
    side: Side,
    amount: Amount,
    limit_price: Option<String>,
    time_in_force: CryptoTif,
    client_order_id: String,
}

/// BTC/USD: a coin, a slash, USD.
pub fn crypto_symbol_ok(s: &str) -> bool {
    match s.split_once('/') {
        Some((base, "USD")) => {
            (2..=10).contains(&base.len())
                && base.starts_with(|c: char| c.is_ascii_uppercase())
                && base
                    .chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        }
        _ => false,
    }
}

fn scaled(t: &str, places: usize) -> u128 {
    let (whole, frac) = t.split_once('.').unwrap_or((t, ""));
    format!("{whole}{frac:0<places$}").parse().unwrap_or(0)
}

fn step(t: &Option<String>, places: usize) -> Option<u128> {
    decimal("increment", t.as_deref()?.trim(), places)
        .ok()
        .map(|t| scaled(&t, places))
        .filter(|s| *s > 0)
}

impl CryptoSpec {
    pub fn new(d: &CryptoDraft) -> Result<Self, CryptoRefusal> {
        let a = d.asset;
        let num = CryptoRefusal::Number;
        if !crypto_symbol_ok(&a.symbol) {
            return Err(CryptoRefusal::Symbol);
        }
        if !client_order_id_ok(d.client_order_id) {
            return Err(num(Refusal::ClientOrderId));
        }
        if !a.tradable || a.status != "active" {
            return Err(CryptoRefusal::NotTradable(if a.tradable {
                a.status.clone()
            } else {
                "not tradable".into()
            }));
        }
        let amount = match (d.qty, d.notional) {
            (Some(_), Some(_)) => return Err(num(Refusal::QtyAndNotional)),
            (None, None) => return Err(num(Refusal::NeitherQtyNorNotional)),
            (Some(q), None) => Amount::Qty(decimal("quantity", q, COIN_PLACES).map_err(num)?),
            (None, Some(n)) => Amount::Notional(decimal("dollar amount", n, 2).map_err(num)?),
        };
        let limit_price = match (d.order_type, d.limit_price) {
            (OrderType::Market, Some(_)) => return Err(num(Refusal::LimitOnMarket)),
            (OrderType::Market, None) => None,
            (OrderType::Limit, None) => return Err(num(Refusal::LimitMissing)),
            (OrderType::Limit, Some(p)) => {
                Some(decimal("limit price", p, PRICE_PLACES).map_err(num)?)
            }
        };
        if limit_price.is_some() && matches!(amount, Amount::Notional(_)) {
            return Err(num(Refusal::NotionalWithLimit));
        }
        let price_step = step(&a.price_increment, PRICE_PLACES)
            .ok_or(CryptoRefusal::NoIncrement("price increment"))?;
        let qty_step = step(&a.min_trade_increment, COIN_PLACES)
            .ok_or(CryptoRefusal::NoIncrement("trade increment"))?;
        let least = step(&a.min_order_size, COIN_PLACES)
            .ok_or(CryptoRefusal::NoIncrement("least order size"))?;
        let price = match (&limit_price, d.ref_price) {
            (Some(p), _) => {
                if !scaled(p, PRICE_PLACES).is_multiple_of(price_step) {
                    return Err(CryptoRefusal::OffIncrement(
                        "limit price",
                        a.price_increment.clone().unwrap_or_default(),
                    ));
                }
                scaled(p, PRICE_PLACES)
            }
            (None, Some(r)) => scaled(
                &decimal("reference price", r, PRICE_PLACES).map_err(num)?,
                PRICE_PLACES,
            ),
            // A MARKET sale of a count of coins needs no price: its worth is Alpaca's to check.
            (None, None) if d.side == Side::Sell && matches!(amount, Amount::Qty(_)) => 0,
            (None, None) => return Err(CryptoRefusal::MarketNeedsPrice),
        };
        let one_dollar = 10u128.pow((COIN_PLACES + PRICE_PLACES) as u32);
        let (coins, value) = match &amount {
            Amount::Qty(q) => {
                let c = scaled(q, COIN_PLACES);
                if !c.is_multiple_of(qty_step) {
                    return Err(CryptoRefusal::OffIncrement(
                        "quantity",
                        a.min_trade_increment.clone().unwrap_or_default(),
                    ));
                }
                (c, c * price)
            }
            Amount::Notional(n) => {
                let v = scaled(n, 2) * 10u128.pow((COIN_PLACES + PRICE_PLACES - 2) as u32);
                (v / price, v)
            }
        };
        if coins < least {
            return Err(CryptoRefusal::UnderMinimum(
                a.min_order_size.clone().unwrap_or_default(),
            ));
        }
        if value > CRYPTO_MAX_DOLLARS * one_dollar {
            return Err(CryptoRefusal::OverMaximum);
        }
        Ok(Self {
            symbol: a.symbol.clone(),
            side: d.side,
            amount,
            limit_price,
            time_in_force: d.time_in_force,
            client_order_id: d.client_order_id.to_string(),
        })
    }

    pub fn symbol(&self) -> &str {
        &self.symbol
    }

    pub fn side(&self) -> Side {
        self.side
    }

    pub fn amount(&self) -> &Amount {
        &self.amount
    }

    pub fn limit_price(&self) -> Option<&str> {
        self.limit_price.as_deref()
    }

    pub fn time_in_force(&self) -> CryptoTif {
        self.time_in_force
    }

    pub fn client_order_id(&self) -> &str {
        &self.client_order_id
    }

    /// Alpaca's crypto order example, with our client_order_id.
    pub(crate) fn body(&self) -> String {
        let mut b = json!({
            "symbol": self.symbol,
            "side": self.side.word(),
            "type": if self.limit_price.is_some() { "limit" } else { "market" },
            "time_in_force": self.time_in_force.word(),
            "client_order_id": self.client_order_id,
        });
        match &self.amount {
            Amount::Qty(q) => b["qty"] = json!(q),
            Amount::Notional(n) => b["notional"] = json!(n),
        }
        if let Some(p) = &self.limit_price {
            b["limit_price"] = json!(p);
        }
        b.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn draft() -> Draft<'static> {
        Draft {
            symbol: "SPY",
            side: Side::Buy,
            order_type: OrderType::Market,
            qty: Some("1"),
            notional: None,
            limit_price: None,
            client_order_id: "me-20261204-SPY-buy",
            extended_hours: false,
        }
    }

    fn body(d: Draft) -> Value {
        serde_json::from_str(&OrderSpec::new(&d).unwrap().body()).unwrap()
    }

    #[test]
    fn market_and_limit_by_shares_or_dollars_go_as_day_orders() {
        let b = body(draft());
        assert_eq!(b["type"], "market");
        assert_eq!(b["time_in_force"], "day");
        assert_eq!(b["qty"], "1");
        assert_eq!(b["client_order_id"], "me-20261204-SPY-buy");
        assert!(b.get("notional").is_none() && b.get("limit_price").is_none());

        let b = body(Draft {
            qty: Some("0.123456789"),
            side: Side::Sell,
            ..draft()
        });
        assert_eq!(b["qty"], "0.123456789");
        assert_eq!(b["type"], "market");
        let b = body(Draft {
            qty: Some("3"),
            order_type: OrderType::Limit,
            limit_price: Some("600.12"),
            side: Side::Sell,
            ..draft()
        });
        assert_eq!(b["qty"], "3");
        assert_eq!(b["limit_price"], "600.12");
        assert_eq!(b["side"], "sell");
        assert_eq!(b["type"], "limit");
        assert_eq!(b["time_in_force"], "day");

        let b = body(Draft {
            qty: None,
            notional: Some("25.50"),
            symbol: "BRK.B",
            ..draft()
        });
        assert_eq!(b["notional"], "25.50");
        assert!(b.get("qty").is_none());
        assert_eq!(b["time_in_force"], "day");
    }

    #[test]
    fn extended_hours_go_on_a_whole_share_limit_only() {
        let b = body(Draft {
            qty: Some("10"),
            order_type: OrderType::Limit,
            limit_price: Some("9.50"),
            extended_hours: true,
            ..draft()
        });
        assert_eq!(b["extended_hours"], true);
        assert_eq!(b["type"], "limit");
        assert_eq!(b["time_in_force"], "day");
        assert_eq!(
            OrderSpec::new(&Draft {
                extended_hours: true,
                ..draft()
            }),
            Err(Refusal::ExtendedNeedsLimit)
        );
        assert_eq!(
            OrderSpec::new(&Draft {
                qty: Some("1.5"),
                order_type: OrderType::Limit,
                limit_price: Some("9.50"),
                extended_hours: true,
                ..draft()
            }),
            Err(Refusal::FractionWithLimit)
        );
    }

    #[test]
    fn amounts_and_prices_go_as_json_strings_and_extended_hours_never() {
        for d in [
            draft(),
            Draft {
                qty: None,
                notional: Some("25.5"),
                ..draft()
            },
            Draft {
                order_type: OrderType::Limit,
                limit_price: Some("600.12"),
                ..draft()
            },
        ] {
            let b = body(d);
            for k in ["qty", "notional", "limit_price"] {
                assert!(b.get(k).is_none_or(Value::is_string), "{k}: {b}");
            }
            assert!(b.get("extended_hours").is_none(), "{b}");
        }
        let b = body(Draft {
            order_type: OrderType::Limit,
            limit_price: Some("600.12"),
            ..draft()
        });
        assert!(b["qty"].is_string() && b["limit_price"].is_string());
    }

    #[test]
    fn a_fraction_or_dollars_go_as_market_orders_only() {
        for q in ["0.5", "2.25", "1.0", "0.000000001"] {
            assert_eq!(
                OrderSpec::new(&Draft {
                    qty: Some(q),
                    order_type: OrderType::Limit,
                    limit_price: Some("10"),
                    ..draft()
                })
                .unwrap_err(),
                Refusal::FractionWithLimit,
                "{q}"
            );
            assert_eq!(
                body(Draft {
                    qty: Some(q),
                    ..draft()
                })["type"],
                "market"
            );
        }
        assert_eq!(
            OrderSpec::new(&Draft {
                qty: None,
                notional: Some("50"),
                order_type: OrderType::Limit,
                limit_price: Some("10"),
                ..draft()
            })
            .unwrap_err(),
            Refusal::NotionalWithLimit
        );
        assert_eq!(
            body(Draft {
                qty: Some("7"),
                order_type: OrderType::Limit,
                limit_price: Some("10"),
                ..draft()
            })["type"],
            "limit"
        );
        assert_eq!(
            Refusal::FractionWithLimit.to_string(),
            "a fraction of a share goes with a market order only"
        );
    }

    #[test]
    fn a_limit_price_takes_2_decimals_from_1_dollar_and_4_under() {
        let limit = |p: &'static str| {
            OrderSpec::new(&Draft {
                order_type: OrderType::Limit,
                limit_price: Some(p),
                ..draft()
            })
        };
        for p in [
            "1", "1.00", "1.5", "600.12", "0.9999", "0.5", "0.0001", "00.1234",
        ] {
            assert_eq!(limit(p).unwrap().limit_price(), Some(p), "{p}");
        }
        for p in ["1.001", "1.0000", "600.123", "10.1234", "01.001"] {
            assert_eq!(
                limit(p).unwrap_err(),
                Refusal::TooManyDecimals("limit price", 2),
                "{p}"
            );
        }
        for p in ["0.12345", "0.00001"] {
            assert_eq!(
                limit(p).unwrap_err(),
                Refusal::TooManyDecimals("limit price", 4),
                "{p}"
            );
        }
    }

    #[test]
    fn a_draft_that_is_not_an_order_is_refused() {
        let r = |d: Draft| OrderSpec::new(&d).unwrap_err();
        assert_eq!(
            r(Draft {
                notional: Some("5"),
                ..draft()
            }),
            Refusal::QtyAndNotional
        );
        assert_eq!(
            r(Draft {
                qty: None,
                ..draft()
            }),
            Refusal::NeitherQtyNorNotional
        );
        assert_eq!(
            r(Draft {
                limit_price: Some("1"),
                ..draft()
            }),
            Refusal::LimitOnMarket
        );
        assert_eq!(
            r(Draft {
                order_type: OrderType::Limit,
                ..draft()
            }),
            Refusal::LimitMissing
        );
        assert_eq!(
            r(Draft {
                order_type: OrderType::Limit,
                limit_price: Some("10"),
                qty: None,
                notional: Some("100"),
                ..draft()
            }),
            Refusal::NotionalWithLimit
        );
        for q in ["0", "0.00", "-1", "-0.5"] {
            assert_eq!(
                r(Draft {
                    qty: Some(q),
                    ..draft()
                }),
                Refusal::NotAboveZero("quantity"),
                "{q}"
            );
        }
        for q in [
            "", " 1", "1 ", "1e3", "NaN", "inf", ".5", "5.", "1.2.3", "+1", "1,000", "0x10",
        ] {
            assert_eq!(
                r(Draft {
                    qty: Some(q),
                    ..draft()
                }),
                Refusal::NotANumber("quantity"),
                "{q}"
            );
        }
        assert_eq!(
            r(Draft {
                qty: Some("0.0000000001"),
                ..draft()
            }),
            Refusal::TooManyDecimals("quantity", 9)
        );
        assert_eq!(
            r(Draft {
                qty: None,
                notional: Some("10.001"),
                ..draft()
            }),
            Refusal::TooManyDecimals("dollar amount", 2)
        );
        assert_eq!(
            r(Draft {
                qty: None,
                notional: Some("0"),
                ..draft()
            }),
            Refusal::NotAboveZero("dollar amount")
        );
        assert_eq!(
            r(Draft {
                order_type: OrderType::Limit,
                limit_price: Some("-3"),
                ..draft()
            }),
            Refusal::NotAboveZero("limit price")
        );
        assert_eq!(
            r(Draft {
                qty: Some("1234567890"),
                ..draft()
            }),
            Refusal::TooLarge("quantity")
        );
        for s in [
            "",
            "spy",
            "S PY",
            "BTC/USD",
            "TOOLONGSYMB",
            "1ABC",
            "BTCUSD",
            "ETHUSDT",
            "SOLUSDC",
            "ETHBTC",
        ] {
            assert_eq!(
                r(Draft {
                    symbol: s,
                    ..draft()
                }),
                Refusal::Symbol,
                "{s}"
            );
        }
        for c in ["", "a b", "x&y", "é"] {
            assert_eq!(
                r(Draft {
                    client_order_id: c,
                    ..draft()
                }),
                Refusal::ClientOrderId,
                "{c}"
            );
        }
        assert_eq!(
            Refusal::NotionalWithLimit.to_string(),
            "a dollar amount goes with a market order only"
        );
    }

    fn btc() -> CryptoAsset {
        CryptoAsset {
            symbol: "BTC/USD".into(),
            status: "active".into(),
            tradable: true,
            min_order_size: Some("0.0001".into()),
            min_trade_increment: Some("0.0001".into()),
            price_increment: Some("1".into()),
        }
    }

    fn cdraft(a: &CryptoAsset) -> CryptoDraft<'_> {
        CryptoDraft {
            asset: a,
            side: Side::Buy,
            order_type: OrderType::Market,
            qty: Some("0.0001"),
            notional: None,
            limit_price: None,
            ref_price: Some("80000"),
            time_in_force: CryptoTif::Gtc,
            client_order_id: "me-20261213-BTCUSD-buy",
        }
    }

    fn cbody(d: CryptoDraft) -> Value {
        serde_json::from_str(&CryptoSpec::new(&d).unwrap().body()).unwrap()
    }

    #[test]
    fn a_crypto_order_is_alpaca_s_example_with_our_client_order_id() {
        let a = btc();
        let b = cbody(cdraft(&a));
        for (k, v) in [
            ("symbol", "BTC/USD"),
            ("qty", "0.0001"),
            ("side", "buy"),
            ("type", "market"),
            ("time_in_force", "gtc"),
            ("client_order_id", "me-20261213-BTCUSD-buy"),
        ] {
            assert_eq!(b[k], Value::String(v.into()), "{k}");
        }
        assert_eq!(b.as_object().unwrap().len(), 6);
        assert!(b.get("extended_hours").is_none());
        let b = cbody(CryptoDraft {
            order_type: OrderType::Limit,
            limit_price: Some("80001"),
            time_in_force: CryptoTif::Ioc,
            side: Side::Sell,
            ..cdraft(&a)
        });
        assert_eq!(b["type"], "limit");
        assert_eq!(b["limit_price"], "80001");
        assert_eq!(b["time_in_force"], "ioc");
        assert_eq!(b["side"], "sell");
        assert_eq!(b.as_object().unwrap().len(), 7);
        let b = cbody(CryptoDraft {
            qty: None,
            notional: Some("25.50"),
            ..cdraft(&a)
        });
        assert_eq!(b["notional"], "25.50");
        assert!(b.get("qty").is_none());
    }

    #[test]
    fn a_crypto_pair_never_writes_day_and_a_stock_order_never_writes_a_pair() {
        let a = btc();
        for tif in [CryptoTif::Gtc, CryptoTif::Ioc] {
            let s = CryptoSpec::new(&CryptoDraft {
                time_in_force: tif,
                ..cdraft(&a)
            })
            .unwrap()
            .body();
            assert!(!s.contains("\"day\"") && s.contains("BTC/USD"), "{s}");
        }
        let s = OrderSpec::new(&draft()).unwrap().body();
        assert!(s.contains("\"day\"") && !s.contains('/'), "{s}");
        for sym in ["BTC/USD", "BTCUSD", "ETHUSDT"] {
            assert_eq!(
                OrderSpec::new(&Draft {
                    symbol: sym,
                    ..draft()
                }),
                Err(Refusal::Symbol),
                "{sym}"
            );
        }
        for s in [
            "SPY", "BTC", "BTCUSD", "BTC/EUR", "ETH/BTC", "btc/usd", "/USD", "B/USD",
        ] {
            let x = CryptoAsset {
                symbol: s.into(),
                ..btc()
            };
            assert_eq!(
                CryptoSpec::new(&cdraft(&x)),
                Err(CryptoRefusal::Symbol),
                "{s}"
            );
        }
    }

    #[test]
    fn crypto_sizes_follow_the_pair_s_increments_least_size_and_200k_most() {
        let a = btc();
        let q = |q| {
            CryptoSpec::new(&CryptoDraft {
                qty: Some(q),
                ..cdraft(&a)
            })
        };
        assert!(q("0.0002").is_ok());
        assert_eq!(
            q("0.00015"),
            Err(CryptoRefusal::OffIncrement("quantity", "0.0001".into()))
        );
        assert_eq!(
            q("0.0000000001"),
            Err(CryptoRefusal::Number(Refusal::TooManyDecimals(
                "quantity", 9
            )))
        );
        let fine = CryptoAsset {
            min_order_size: Some("0.000000002".into()),
            min_trade_increment: Some("0.000000001".into()),
            ..btc()
        };
        assert!(
            CryptoSpec::new(&CryptoDraft {
                qty: Some("0.000000002"),
                ..cdraft(&fine)
            })
            .is_ok(),
            "nine decimals"
        );
        let least = CryptoAsset {
            min_order_size: Some("0.001".into()),
            ..btc()
        };
        assert_eq!(
            CryptoSpec::new(&CryptoDraft {
                qty: Some("0.0009"),
                ..cdraft(&least)
            }),
            Err(CryptoRefusal::UnderMinimum("0.001".into()))
        );
        let n = |n| {
            CryptoSpec::new(&CryptoDraft {
                qty: None,
                notional: Some(n),
                ..cdraft(&least)
            })
        };
        assert!(n("80.00").is_ok());
        assert_eq!(n("79.99"), Err(CryptoRefusal::UnderMinimum("0.001".into())));
        assert_eq!(q("2.5001"), Err(CryptoRefusal::OverMaximum));
        assert!(q("2.5").is_ok(), "exactly $200,000");
        assert_eq!(
            CryptoSpec::new(&CryptoDraft {
                qty: None,
                notional: Some("200000.01"),
                ..cdraft(&a)
            }),
            Err(CryptoRefusal::OverMaximum)
        );
    }

    #[test]
    fn a_crypto_price_off_its_increment_or_a_pair_without_steps_is_refused() {
        let a = btc();
        let l = |p| {
            CryptoSpec::new(&CryptoDraft {
                order_type: OrderType::Limit,
                limit_price: Some(p),
                ..cdraft(&a)
            })
        };
        assert!(l("80000").is_ok());
        assert_eq!(
            l("80000.5"),
            Err(CryptoRefusal::OffIncrement("limit price", "1".into()))
        );
        assert_eq!(
            CryptoSpec::new(&CryptoDraft {
                order_type: OrderType::Limit,
                limit_price: Some("80000"),
                qty: None,
                notional: Some("10"),
                ..cdraft(&a)
            }),
            Err(CryptoRefusal::Number(Refusal::NotionalWithLimit))
        );
        assert_eq!(
            CryptoSpec::new(&CryptoDraft {
                ref_price: None,
                ..cdraft(&a)
            }),
            Err(CryptoRefusal::MarketNeedsPrice)
        );
        for (which, x) in [
            (
                "price increment",
                CryptoAsset {
                    price_increment: None,
                    ..btc()
                },
            ),
            (
                "trade increment",
                CryptoAsset {
                    min_trade_increment: Some("0".into()),
                    ..btc()
                },
            ),
            (
                "least order size",
                CryptoAsset {
                    min_order_size: Some("abc".into()),
                    ..btc()
                },
            ),
        ] {
            assert_eq!(
                CryptoSpec::new(&cdraft(&x)),
                Err(CryptoRefusal::NoIncrement(which))
            );
        }
        for x in [
            CryptoAsset {
                tradable: false,
                ..btc()
            },
            CryptoAsset {
                status: "inactive".into(),
                ..btc()
            },
        ] {
            assert!(matches!(
                CryptoSpec::new(&cdraft(&x)),
                Err(CryptoRefusal::NotTradable(_))
            ));
        }
    }

    // Order rule A5: a MARKET sale of a count of coins needs no price; the $200,000 most is
    // Alpaca's to apply then. A buy, or a sale in dollars, still needs one.
    #[test]
    fn a_market_sale_by_coins_needs_no_price_and_dollars_are_told_to_use_a_limit() {
        let a = btc();
        let m = |side, qty: Option<&'static str>, notional| {
            CryptoSpec::new(&CryptoDraft {
                side,
                qty,
                notional,
                ref_price: None,
                ..cdraft(&a)
            })
        };
        let s = m(Side::Sell, Some("3"), None).unwrap();
        let b: Value = serde_json::from_str(&s.body()).unwrap();
        assert_eq!(b["qty"], "3");
        assert_eq!(b["type"], "market");
        assert!(b.get("limit_price").is_none() && b.get("notional").is_none());
        assert_eq!(
            m(Side::Sell, Some("0.00015"), None),
            Err(CryptoRefusal::OffIncrement("quantity", "0.0001".into())),
            "the pair's own steps still apply"
        );
        assert_eq!(
            m(Side::Buy, Some("0.0001"), None),
            Err(CryptoRefusal::MarketNeedsPrice)
        );
        assert_eq!(
            m(Side::Sell, None, Some("10")),
            Err(CryptoRefusal::MarketNeedsPrice)
        );
        assert!(
            CryptoRefusal::MarketNeedsPrice
                .to_string()
                .contains("use a limit")
        );
    }
}
