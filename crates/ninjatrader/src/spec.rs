use serde_json::{Value, json};

use crate::shapes::Side;

pub const MAX_QTY: u32 = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrderType {
    Market,
    Limit,
    Stop,
}

impl OrderType {
    pub fn word(self) -> &'static str {
        match self {
            OrderType::Market => "Market",
            OrderType::Limit => "Limit",
            OrderType::Stop => "Stop",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeInForce {
    Day,
    Gtc,
}

impl TimeInForce {
    pub fn word(self) -> &'static str {
        match self {
            TimeInForce::Day => "Day",
            TimeInForce::Gtc => "GTC",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Draft<'a> {
    pub symbol: &'a str,
    pub side: Side,
    pub order_type: OrderType,
    pub qty: u32,
    pub price: Option<&'a str>,
    pub stop_price: Option<&'a str>,
    pub time_in_force: TimeInForce,
    pub cl_ord_id: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    Symbol,
    QtyZero,
    QtyTooLarge,
    NotANumber(&'static str),
    NotAboveZero(&'static str),
    TooManyDecimals(&'static str, usize),
    PriceMissing,
    PriceForbidden,
    StopPriceMissing,
    StopPriceForbidden,
    ClOrdId,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::Symbol => {
                f.write_str("symbol must be 1 to 32 uppercase letters, digits, _, -, . or /")
            }
            Refusal::QtyZero => f.write_str("contract quantity must be at least 1"),
            Refusal::QtyTooLarge => write!(f, "contract quantity exceeds limit ({MAX_QTY})"),
            Refusal::NotANumber(w) => write!(f, "the {w} is not a plain number"),
            Refusal::NotAboveZero(w) => write!(f, "the {w} must be above zero"),
            Refusal::TooManyDecimals(w, n) => write!(f, "the {w} takes at most {n} decimals"),
            Refusal::PriceMissing => f.write_str("a limit order needs a limit price"),
            Refusal::PriceForbidden => f.write_str("only a limit order takes a limit price"),
            Refusal::StopPriceMissing => f.write_str("a stop order needs a stop price"),
            Refusal::StopPriceForbidden => f.write_str("only a stop order takes a stop price"),
            Refusal::ClOrdId => f.write_str("clOrdId must be 1 to 64 letters, digits, _ or -"),
        }
    }
}

pub fn symbol_ok(s: &str) -> bool {
    (1..=32).contains(&s.len())
        && !s.contains("..")
        && s.bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b"_-./".contains(&b))
}

pub fn cl_ord_id_ok(cid: &str) -> bool {
    (1..=64).contains(&cid.len())
        && cid
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
}

pub fn account_spec_ok(spec: &str) -> bool {
    (1..=64).contains(&spec.len())
        && spec
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
}

fn decimal_f64(what: &'static str, raw: &str, max_places: usize) -> Result<f64, Refusal> {
    let t = raw.trim();
    let (neg, unsigned) = match t.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, t),
    };
    let (whole, frac) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if whole.is_empty()
        || !digits(whole)
        || !digits(frac)
        || (unsigned.contains('.') && frac.is_empty())
    {
        return Err(Refusal::NotANumber(what));
    }
    if neg || !unsigned.bytes().any(|b| (b'1'..=b'9').contains(&b)) {
        return Err(Refusal::NotAboveZero(what));
    }
    if frac.len() > max_places {
        return Err(Refusal::TooManyDecimals(what, max_places));
    }
    let val: f64 = unsigned.parse().map_err(|_| Refusal::NotANumber(what))?;
    if !val.is_finite() || val <= 0.0 {
        return Err(Refusal::NotAboveZero(what));
    }
    Ok(val)
}

#[derive(Debug, Clone, PartialEq)]
pub struct OrderSpec {
    symbol: String,
    side: Side,
    order_type: OrderType,
    qty: u32,
    price: Option<f64>,
    stop_price: Option<f64>,
    time_in_force: TimeInForce,
    cl_ord_id: String,
}

impl OrderSpec {
    pub fn new(d: &Draft<'_>) -> Result<Self, Refusal> {
        let sym = d.symbol.trim();
        if !symbol_ok(sym) {
            return Err(Refusal::Symbol);
        }
        if d.qty == 0 {
            return Err(Refusal::QtyZero);
        }
        if d.qty > MAX_QTY {
            return Err(Refusal::QtyTooLarge);
        }
        if !cl_ord_id_ok(d.cl_ord_id) {
            return Err(Refusal::ClOrdId);
        }
        let price = match (d.order_type, d.price) {
            (OrderType::Limit, Some(p)) => Some(decimal_f64("limit price", p, 8)?),
            (OrderType::Limit, None) => return Err(Refusal::PriceMissing),
            (_, Some(_)) => return Err(Refusal::PriceForbidden),
            (_, None) => None,
        };
        let stop_price = match (d.order_type, d.stop_price) {
            (OrderType::Stop, Some(p)) => Some(decimal_f64("stop price", p, 8)?),
            (OrderType::Stop, None) => return Err(Refusal::StopPriceMissing),
            (_, Some(_)) => return Err(Refusal::StopPriceForbidden),
            (_, None) => None,
        };
        Ok(Self {
            symbol: sym.to_string(),
            side: d.side,
            order_type: d.order_type,
            qty: d.qty,
            price,
            stop_price,
            time_in_force: d.time_in_force,
            cl_ord_id: d.cl_ord_id.to_string(),
        })
    }

    pub fn symbol(&self) -> &str {
        &self.symbol
    }

    pub fn side(&self) -> Side {
        self.side
    }

    pub fn order_type(&self) -> OrderType {
        self.order_type
    }

    pub fn qty(&self) -> u32 {
        self.qty
    }

    pub fn cl_ord_id(&self) -> &str {
        &self.cl_ord_id
    }

    pub(crate) fn body(
        &self,
        account_id: i64,
        account_spec: &str,
        custom_tag50: Option<&str>,
    ) -> String {
        let mut obj = json!({
            "accountSpec": account_spec,
            "accountId": account_id,
            "action": self.side.word(),
            "symbol": self.symbol,
            "orderQty": self.qty,
            "orderType": self.order_type.word(),
            "timeInForce": self.time_in_force.word(),
            "isAutomated": false,
            "clOrdId": self.cl_ord_id,
        });
        if let Value::Object(ref mut m) = obj {
            if let Some(p) = self.price {
                m.insert("price".into(), json!(p));
            }
            if let Some(sp) = self.stop_price {
                m.insert("stopPrice".into(), json!(sp));
            }
            if let Some(tag) = custom_tag50 {
                m.insert("customTag50".into(), json!(tag));
            }
        }
        obj.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_valid_market_limit_and_stop_futures_orders() {
        let mkt = OrderSpec::new(&Draft {
            symbol: "NESZ6",
            side: Side::Buy,
            order_type: OrderType::Market,
            qty: 2,
            price: None,
            stop_price: None,
            time_in_force: TimeInForce::Day,
            cl_ord_id: "me-nes-1",
        })
        .unwrap();
        let v: Value = serde_json::from_str(&mkt.body(101, "DEMO101", None)).unwrap();
        assert_eq!(v["symbol"], "NESZ6");
        assert_eq!(v["action"], "Buy");
        assert_eq!(v["orderType"], "Market");
        assert_eq!(v["orderQty"], 2);
        assert_eq!(v["isAutomated"], false);
        assert_eq!(v["clOrdId"], "me-nes-1");
        assert!(v.get("customTag50").is_none());
        assert!(v.get("price").is_none());

        let lmt = OrderSpec::new(&Draft {
            symbol: "NVDAZ6",
            side: Side::Sell,
            order_type: OrderType::Limit,
            qty: 1,
            price: Some("142.50"),
            stop_price: None,
            time_in_force: TimeInForce::Gtc,
            cl_ord_id: "me-nvda-1",
        })
        .unwrap();
        let v: Value = serde_json::from_str(&lmt.body(101, "DEMO101", Some("OP123"))).unwrap();
        assert_eq!(v["price"], 142.5);
        assert_eq!(v["timeInForce"], "GTC");
        assert_eq!(v["customTag50"], "OP123");

        let stp = OrderSpec::new(&Draft {
            symbol: "BITZ6",
            side: Side::Sell,
            order_type: OrderType::Stop,
            qty: 3,
            price: None,
            stop_price: Some("95000.5"),
            time_in_force: TimeInForce::Day,
            cl_ord_id: "me-bit-1",
        })
        .unwrap();
        let v: Value = serde_json::from_str(&stp.body(101, "DEMO101", None)).unwrap();
        assert_eq!(v["stopPrice"], 95000.5);
        assert!(v.get("price").is_none());
    }

    #[test]
    fn refuses_bad_drafts() {
        let base = Draft {
            symbol: "NESZ6",
            side: Side::Buy,
            order_type: OrderType::Market,
            qty: 1,
            price: None,
            stop_price: None,
            time_in_force: TimeInForce::Day,
            cl_ord_id: "me-1",
        };
        assert_eq!(
            OrderSpec::new(&Draft {
                symbol: "nesz6",
                ..base
            }),
            Err(Refusal::Symbol)
        );
        assert_eq!(
            OrderSpec::new(&Draft {
                symbol: "../ES",
                ..base
            }),
            Err(Refusal::Symbol)
        );
        assert_eq!(
            OrderSpec::new(&Draft { qty: 0, ..base }),
            Err(Refusal::QtyZero)
        );
        assert_eq!(
            OrderSpec::new(&Draft {
                qty: MAX_QTY + 1,
                ..base
            }),
            Err(Refusal::QtyTooLarge)
        );
        assert_eq!(
            OrderSpec::new(&Draft {
                price: Some("10"),
                ..base
            }),
            Err(Refusal::PriceForbidden)
        );
        assert_eq!(
            OrderSpec::new(&Draft {
                order_type: OrderType::Limit,
                ..base
            }),
            Err(Refusal::PriceMissing)
        );
        assert_eq!(
            OrderSpec::new(&Draft {
                order_type: OrderType::Limit,
                price: Some("-5"),
                ..base
            }),
            Err(Refusal::NotAboveZero("limit price"))
        );
        assert_eq!(
            OrderSpec::new(&Draft {
                order_type: OrderType::Stop,
                ..base
            }),
            Err(Refusal::StopPriceMissing)
        );
        assert_eq!(
            OrderSpec::new(&Draft {
                cl_ord_id: "bad id!",
                ..base
            }),
            Err(Refusal::ClOrdId)
        );
    }
}
