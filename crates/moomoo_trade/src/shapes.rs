//! What both codecs read into: accounts, money, long US holdings, orders. Shapes only; nothing
//! here decides an order.

use serde_json::Value;

/// An account id at Moomoo, digits only. Shown only shortened.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct AccId(String);

impl AccId {
    pub fn parse(s: &str) -> Option<Self> {
        crate::id_ok(s).then(|| Self(s.to_string()))
    }

    /// The whole id, for a request path only.
    pub fn path(&self) -> &str {
        &self.0
    }

    /// The last four digits, for the screen and the store.
    pub fn short(&self) -> String {
        let n = self.0.len();
        format!("…{}", &self.0[n.saturating_sub(4)..])
    }
}

impl std::fmt::Debug for AccId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "AccId({})", self.short())
    }
}

/// `Other` is any side Moomoo names but a plain buy or sale.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Buy,
    Sell,
    Other,
}

/// A US stock or fund symbol this program trades: 1 to 6 capital letters, then at most one `.`
/// or `-` and 1 or 2 capital letters (BRK.B). Options, futures and numeric codes are not.
pub fn plain_symbol(s: &str) -> bool {
    let letters = |p: &str, lo: usize, hi: usize| {
        (lo..=hi).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_uppercase())
    };
    match s.find(['.', '-']) {
        None => letters(s, 1, 6),
        Some(i) => letters(&s[..i], 1, 6) && letters(&s[i + 1..], 1, 2),
    }
}

/// A LIVE code read as a plain symbol: `US.` taken off once.
pub fn us_code(code: &str) -> Option<String> {
    code.strip_prefix("US.")
        .filter(|s| plain_symbol(s))
        .map(str::to_string)
}

/// A decimal string read as a number; anything else is no number.
pub fn decimal(v: &Value) -> Option<f64> {
    let s = v.as_str()?.trim();
    if s.is_empty()
        || !s
            .bytes()
            .all(|b| b.is_ascii_digit() || b == b'.' || b == b'-')
    {
        return None;
    }
    s.parse::<f64>().ok().filter(|x| x.is_finite())
}

/// Moomoo's LIVE order status in the shared ticket's words, and whether it has ended. An
/// unknown status keeps Moomoo's word and has not ended.
pub fn live_status(s: &str) -> (String, bool) {
    let (w, ended) = match s {
        "WAITING_SUBMIT" | "SUBMITTING" => ("pending_new", false),
        "SUBMITTED" => ("new", false),
        "FILLED_PART" => ("partially_filled", false),
        "FILLED_ALL" => ("filled", true),
        "CANCELLED_ALL" | "CANCELLED_PART" | "DELETED" => ("canceled", true),
        "FAILED" | "DISABLED" => ("rejected", true),
        other => return (other.to_string(), false),
    };
    (w.to_string(), ended)
}

/// Moomoo's paper order status (1 to 7) in the shared ticket's words, and whether it has ended.
pub fn paper_status(n: i64) -> (String, bool) {
    let (w, ended) = match n {
        1 => ("pending_new", false),
        2 => ("new", false),
        3 => ("partially_filled", false),
        4 => ("filled", true),
        5 | 7 => ("canceled", true),
        6 => ("rejected", true),
        other => return (other.to_string(), false),
    };
    (w.to_string(), ended)
}

/// A long holding of a plain US symbol. `available` is Moomoo's sellable count, at least 0, or
/// none when it did not read.
#[derive(Debug, Clone, PartialEq)]
pub struct Holding {
    pub symbol: String,
    pub qty: f64,
    pub available: Option<f64>,
}

/// The holdings this program trades, and how many others Moomoo listed and this program left
/// out (shorts, options, other markets, odd symbols).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Holdings {
    pub long: Vec<Holding>,
    pub left_out: usize,
}

/// One order as Moomoo lists it. `tag` is the order's remark (LIVE) or text (paper), where the
/// ticket's reference goes. `avg_price` is Moomoo's average fill price when it gave one.
#[derive(Debug, Clone, PartialEq)]
pub struct Order {
    pub order_id: String,
    pub symbol: String,
    pub side: Option<Side>,
    pub qty: f64,
    pub filled: f64,
    pub price: Option<f64>,
    pub avg_price: Option<f64>,
    pub status: String,
    pub ended: bool,
    pub tag: String,
    pub exchange: Option<String>,
    pub created_us: i64,
}

impl Order {
    /// The average fill price to show: only once something filled, and only above 0.
    pub fn shown_avg(&self) -> Option<f64> {
        self.avg_price.filter(|p| self.filled > 0.0 && *p > 0.0)
    }
}

/// An optional price Moomoo may leave out: absent, null or "" is no price (Ok(None)); anything
/// else must be a finite number 0 or more, or the read is not whole (Err).
pub fn optional_price(v: Option<&Value>) -> crate::Got<Option<f64>> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s.trim().is_empty() => Ok(None),
        Some(x) => decimal(x).filter(|p| *p >= 0.0).map(Some).ok_or_else(|| {
            crate::Fail::Unknown(format!(
                "{}: a price that is not a number",
                crate::NOT_KNOWN
            ))
        }),
    }
}

/// A list read in full: every page, every order well formed. Orders of other markets and odd
/// symbols are left out and counted.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Orders {
    pub orders: Vec<Order>,
    pub left_out: usize,
}

/// Lists are read at most this many pages; a longer one is not whole (a builder default).
pub const MOST_PAGES: usize = 20;
/// Each page asks for this many rows.
pub const PAGE_SIZE: u32 = 100;
/// A read-back window: from an hour before the order's time to a day after (a builder default).
pub const WINDOW_BEFORE_MS: i64 = 3_600_000;
pub const WINDOW_AFTER_MS: i64 = 86_400_000;

pub fn window_us(around_ms: i64) -> (i64, i64) {
    (
        (around_ms - WINDOW_BEFORE_MS).max(0) * 1000,
        (around_ms + WINDOW_AFTER_MS) * 1000,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_plain_symbol_is_a_us_stock_or_fund_and_nothing_else() {
        for ok in ["A", "AAPL", "GOOGL", "BRK.B", "BF-B", "ABCDEF", "XY.ZW"] {
            assert!(plain_symbol(ok), "{ok}");
        }
        for bad in [
            "",
            "aapl",
            "00700",
            "AAPL261120C275000",
            "ABCDEFG",
            "BRK.",
            "BRK.ABC",
            "A.B.C",
            "US.AAPL",
            "A B",
            "ES1!",
        ] {
            assert!(!plain_symbol(bad), "{bad}");
        }
        assert_eq!(us_code("US.AAPL").as_deref(), Some("AAPL"));
        assert_eq!(us_code("US.BRK.B").as_deref(), Some("BRK.B"));
        assert_eq!(us_code("US.US.AAPL"), None);
        assert_eq!(us_code("HK.00700"), None);
        assert_eq!(us_code("AAPL"), None);
    }

    #[test]
    fn statuses_take_the_ticket_s_words_and_an_unknown_one_never_ends() {
        assert_eq!(live_status("SUBMITTED"), ("new".into(), false));
        assert_eq!(live_status("SUBMITTING"), ("pending_new".into(), false));
        assert_eq!(
            live_status("FILLED_PART"),
            ("partially_filled".into(), false)
        );
        assert_eq!(live_status("CANCELLED_PART"), ("canceled".into(), true));
        assert_eq!(live_status("DELETED"), ("canceled".into(), true));
        assert_eq!(live_status("DISABLED"), ("rejected".into(), true));
        assert_eq!(live_status("NEW_WORD"), ("NEW_WORD".into(), false));
        assert_eq!(paper_status(2), ("new".into(), false));
        assert_eq!(paper_status(7), ("canceled".into(), true));
        assert_eq!(paper_status(6), ("rejected".into(), true));
        assert_eq!(paper_status(9), ("9".into(), false));
    }

    #[test]
    fn a_decimal_is_a_plain_number_string_only() {
        assert_eq!(decimal(&json!("10")), Some(10.0));
        assert_eq!(decimal(&json!("-50")), Some(-50.0));
        assert_eq!(decimal(&json!("180.000")), Some(180.0));
        for bad in [
            json!(10),
            json!(""),
            json!("1e3"),
            json!("NaN"),
            json!("1,000"),
            json!(null),
        ] {
            assert_eq!(decimal(&bad), None, "{bad}");
        }
    }

    #[test]
    fn an_average_price_is_optional_and_shown_only_once_something_filled() {
        assert_eq!(optional_price(None), Ok(None));
        assert_eq!(optional_price(Some(&json!(null))), Ok(None));
        assert_eq!(optional_price(Some(&json!(""))), Ok(None));
        assert_eq!(optional_price(Some(&json!("0.000"))), Ok(Some(0.0)));
        assert_eq!(optional_price(Some(&json!("180.25"))), Ok(Some(180.25)));
        for bad in [json!("abc"), json!("-1"), json!(5), json!("NaN")] {
            assert!(optional_price(Some(&bad)).is_err(), "{bad}");
        }
        let o = |filled: f64, avg: Option<f64>| Order {
            order_id: "1".into(),
            symbol: "AAPL".into(),
            side: Some(Side::Buy),
            qty: 10.0,
            filled,
            price: None,
            avg_price: avg,
            status: "new".into(),
            ended: false,
            tag: String::new(),
            exchange: None,
            created_us: 0,
        };
        assert_eq!(o(0.0, Some(0.0)).shown_avg(), None);
        assert_eq!(o(0.0, None).shown_avg(), None);
        assert_eq!(o(5.0, Some(0.0)).shown_avg(), None);
        assert_eq!(o(5.0, Some(181.5)).shown_avg(), Some(181.5));
    }

    #[test]
    fn an_account_id_is_shown_only_shortened() {
        let a = AccId::parse("281756476993717634").unwrap();
        assert_eq!(a.short(), "…7634");
        assert_eq!(format!("{a:?}"), "AccId(…7634)");
        assert!(AccId::parse("12a").is_none());
        assert!(AccId::parse("").is_none());
    }
}
