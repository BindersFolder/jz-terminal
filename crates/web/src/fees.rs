//! Upfront fees known for an order, shown on each Preview in one line. Display only: nothing here
//! is read by a check, a size, a limit or a Send.

use chrono::{DateTime, Duration, NaiveDate, Utc};
use serde_json::{Value, json};

pub struct Rate {
    pub name: &'static str,
    pub rate: f64,
    pub from: Option<(i32, u32, u32)>,
    pub until: Option<(i32, u32, u32)>,
    pub source: &'static str,
    pub read: &'static str,
}

/// SEC Section 31, on the value of a stock sale.
pub const SEC: Rate = Rate {
    name: "SEC",
    rate: 0.000_020_6,
    from: Some((2026, 4, 4)),
    until: None,
    source: "SEC Section 31 fee rate advisory",
    read: "2026-12-14",
};

/// FINRA TAF per share sold; each entry runs between its own dates.
pub const TAF: [Rate; 2] = [
    Rate {
        name: "TAF",
        rate: 0.0,
        from: Some((2026, 10, 1)),
        until: Some((2026, 12, 31)),
        source: "FINRA By-Laws Schedule A, Section 1, and its TAF holiday notice",
        read: "2026-12-14",
    },
    Rate {
        name: "TAF",
        rate: 0.000_195,
        from: Some((2027, 1, 1)),
        until: None,
        source: "FINRA By-Laws Schedule A, Section 1, and its TAF holiday notice",
        read: "2026-12-14",
    },
];
pub const TAF_MAX: f64 = 9.79;

/// Consolidated Audit Trail fee per share, buys and sells.
pub const CAT: Rate = Rate {
    name: "CAT",
    rate: 0.000_003,
    from: Some((2026, 5, 1)),
    until: None,
    source: "CAT NMS Plan fee schedule (CAT Fee 2026-1 and Historical CAT Assessment 1A)",
    read: "2026-12-14",
};

/// Webull's Microcap Orders fee per share, on select microcap and nanocap symbols, buys and sells.
pub const WEBULL_MICROCAP: Rate = Rate {
    name: "Webull microcap",
    rate: 0.003,
    from: None,
    until: None,
    source: "Webull's pricing page, Other Order Type Fees, Microcap Orders",
    read: "2026-12-14",
};
pub const WEBULL_MICROCAP_MIN: f64 = 0.01;
pub const WEBULL_MICROCAP_MAX: f64 = 50.0;
/// Builder default: Webull publishes no list, so the possible fee is shown under this price.
pub const MICROCAP_SHOWN_UNDER: f64 = 5.0;

/// Alpaca crypto, lowest volume tier, taken from what is received.
pub const ALPACA_CRYPTO_TAKER: Rate = Rate {
    name: "Alpaca crypto taker",
    rate: 0.0025,
    from: None,
    until: None,
    source: "Alpaca's Crypto Fees page, Tier 1 (page dated 2026-11-24)",
    read: "2026-12-14",
};
pub const ALPACA_CRYPTO_MAKER: Rate = Rate {
    name: "Alpaca crypto maker",
    rate: 0.0015,
    from: None,
    until: None,
    source: "Alpaca's Crypto Fees page, Tier 1 (page dated 2026-11-24)",
    read: "2026-12-14",
};

/// Moomoo's least SEC fee on a sale, a trade.
pub const MOOMOO_SEC_MIN: f64 = 0.01;

/// Moomoo's platform fee on a US stock trade: $0 during its promotion, which may end with 30
/// days' notice.
pub const MOOMOO_PLATFORM: Rate = Rate {
    name: "Moomoo platform fee",
    rate: 0.0,
    from: None,
    until: None,
    source: "Moomoo's pricing page: $0 during the promotion, which may end with 30 days' notice",
    read: "2026-12-15",
};

/// Commission on listed stocks and ETFs, online and by API.
pub const COMMISSION_SOURCES: [(&str, &str, &str); 4] = [
    (
        "Alpaca",
        "Alpaca's Brokerage Fee Schedule, revised 2026-12-11",
        "2026-12-14",
    ),
    ("Webull", "Webull's pricing page", "2026-12-14"),
    ("Schwab", "Schwab's pricing page", "2026-12-14"),
    (
        "Moomoo",
        "Moomoo Financial Inc. Fee Schedule for U.S. Residents, updated 2026-10-01, and Moomoo's pricing page",
        "2026-12-15",
    ),
];

/// Schwab options, per contract, when Schwab's preview gives no figure.
pub const SCHWAB_OPTION_CONTRACT: Rate = Rate {
    name: "Schwab option commission",
    rate: 0.65,
    from: None,
    until: None,
    source: "Schwab's pricing page",
    read: "2026-12-14",
};

fn day((y, m, d): (i32, u32, u32)) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap_or(NaiveDate::MIN)
}

impl Rate {
    fn on(&self, d: NaiveDate) -> bool {
        self.from.is_none_or(|f| d >= day(f)) && self.until.is_none_or(|u| d <= day(u))
    }
}

/// The trade date in New York, near enough for a fee that changes at midnight.
pub fn trade_date(now: DateTime<Utc>) -> NaiveDate {
    (now - Duration::hours(5)).date_naive()
}

fn rate_on(rates: &[Rate], d: NaiveDate) -> f64 {
    rates.iter().find(|r| r.on(d)).map_or(0.0, |r| r.rate)
}

fn sec_on(d: NaiveDate) -> f64 {
    if SEC.on(d) { SEC.rate } else { 0.0 }
}

fn cat_on(d: NaiveDate) -> f64 {
    if CAT.on(d) { CAT.rate } else { 0.0 }
}

pub fn money(x: f64) -> String {
    if x > 0.0 && x < 0.005 {
        "under $0.01".into()
    } else {
        format!("${x:.2}")
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Buy,
    Sell,
}

/// What a stock or coin order is known to be at its Preview.
#[derive(Clone, Copy, Debug)]
pub struct Trade {
    pub side: Side,
    pub shares: Option<f64>,
    pub price: Option<f64>,
    pub value: Option<f64>,
    pub crypto: bool,
    pub limit: bool,
}

impl Trade {
    fn value(&self) -> Option<f64> {
        self.value.or_else(|| Some(self.shares? * self.price?))
    }
    fn shares(&self) -> Option<f64> {
        self.shares.or_else(|| {
            self.value
                .zip(self.price)
                .filter(|(_, p)| *p > 0.0)
                .map(|(v, p)| v / p)
        })
    }
}

pub struct Line {
    pub line: String,
    pub parts: String,
}

/// Where every estimate on the fee line comes from.
pub const TABLE_SRC: &str = "the terminal's fee table, crates/web/src/fees.rs";

impl Line {
    pub fn json(&self) -> Value {
        json!({"line": self.line, "parts": self.parts, "src": TABLE_SRC})
    }
}

fn headline(total: f64, est: bool) -> String {
    if total == 0.0 {
        "Fees $0".into()
    } else if total < 0.005 {
        format!("Fees under $0.01{}", if est { " est." } else { "" })
    } else if est {
        format!("Fees ~${total:.2} est.")
    } else {
        format!("Fees ${total:.2}")
    }
}

/// A part that could not be estimated, and why.
type Unknown = (&'static str, &'static str);

const NO_PRICE: &str = "no price";

/// The regulatory parts of a US stock trade: SEC and TAF on sells, CAT on both. An option's TAF is
/// per contract at its own rate, not in the table: known only while the TAF rate is zero. A
/// broker's least SEC fee a trade, with its words, is charged in place of a smaller one.
fn regulatory(
    t: &Trade,
    d: NaiveDate,
    option: bool,
    sec_least: Option<(f64, &str)>,
) -> (f64, Vec<String>, Vec<Unknown>) {
    let mut total = 0.0;
    let mut parts = vec![];
    let mut unknown = vec![];
    if t.side == Side::Sell {
        match t.value() {
            Some(v) => {
                let sec = v * sec_on(d);
                match sec_least {
                    Some((least, why)) if sec > 0.0 && sec < least => {
                        total += least;
                        parts.push(format!("SEC {} ({why})", money(least)));
                    }
                    _ => {
                        total += sec;
                        parts.push(format!("SEC {}", money(sec)));
                    }
                }
            }
            None => {
                parts.push("SEC not estimated: no price".into());
                unknown.push(("SEC", NO_PRICE));
            }
        }
        let taf_rate = rate_on(&TAF, d);
        match t.shares() {
            Some(_) if option && taf_rate > 0.0 => {
                parts.push("TAF not estimated: options rate not in the table".into());
                unknown.push(("TAF", "options rate not in the table"));
            }
            Some(s) => {
                let taf = (s * taf_rate).min(TAF_MAX);
                total += taf;
                parts.push(format!("TAF {}", money(taf)));
            }
            None => {
                parts.push("TAF not estimated: no price".into());
                unknown.push(("TAF", NO_PRICE));
            }
        }
    }
    match t.shares() {
        Some(s) => {
            let cat = s * cat_on(d);
            total += cat;
            parts.push(format!("CAT {}", money(cat)));
        }
        None => {
            parts.push("CAT not estimated: no price".into());
            unknown.push(("CAT", NO_PRICE));
        }
    }
    (total, parts, unknown)
}

/// The headline, naming each part that could not be estimated; never "Fees $0" while one is not.
fn line_of(total: f64, unknown: &[Unknown]) -> String {
    if unknown.is_empty() {
        return headline(total, true);
    }
    let mut why: Vec<&str> = vec![];
    for (_, w) in unknown {
        if !why.contains(w) {
            why.push(w);
        }
    }
    let said = why
        .iter()
        .map(|w| {
            let names: Vec<&str> = unknown
                .iter()
                .filter(|(_, x)| x == w)
                .map(|(n, _)| *n)
                .collect();
            format!("{} not estimated: {w}", names.join(", "))
        })
        .collect::<Vec<_>>()
        .join(" · ");
    if total > 0.0 {
        format!("{} · {said}", headline(total, true))
    } else {
        format!("Fees: {said}")
    }
}

/// The fee line for an Alpaca or Webull Preview: the table's estimate, as no preview there gives one.
pub fn ticket(broker: &str, t: &Trade, now: DateTime<Utc>) -> Line {
    let d = trade_date(now);
    if t.crypto {
        return match broker {
            "Alpaca" => {
                let v = t.value();
                let fee = v.map(|v| v * ALPACA_CRYPTO_TAKER.rate);
                let line = match fee {
                    Some(f) if t.limit && t.side == Side::Sell => {
                        format!("{} (at limit)", headline(f, true))
                    }
                    Some(f) if t.limit => format!("{} (up to)", headline(f, true)),
                    Some(f) => headline(f, true),
                    None => "Fees: 0.25% of what you receive est.".into(),
                };
                Line {
                    line,
                    parts: format!(
                        "Alpaca crypto: taker 0.25%, maker 0.15% if a limit rests; taken from what you receive, posted end of day ({}, read {})",
                        ALPACA_CRYPTO_TAKER.source, ALPACA_CRYPTO_TAKER.read
                    ),
                }
            }
            _ => Line {
                line: "Fees: not published (Webull crypto)".into(),
                parts: "Webull's pricing page gives no crypto fee figure (read 2026-12-14); a spread may be in the price.".into(),
            },
        };
    }
    let moomoo = broker == "Moomoo";
    let least = moomoo.then_some((MOOMOO_SEC_MIN, "Moomoo's least a trade"));
    let (total, mut parts, mut unknown) = regulatory(t, d, false, least);
    parts.insert(0, "Commission $0".into());
    if moomoo {
        parts.insert(
            1,
            format!(
                "Platform fee {} (promotion; may end with 30 days' notice)",
                if MOOMOO_PLATFORM.rate > 0.0 {
                    money(MOOMOO_PLATFORM.rate)
                } else {
                    "$0".into()
                }
            ),
        );
        parts.push(
            "Non-retail orders $0.0049 a share, at least $0.99, only after Moomoo's notice: not estimated"
                .into(),
        );
    }
    let mut possible = None;
    if broker == "Webull" {
        match (t.shares(), t.price) {
            (Some(s), Some(p)) if p < MICROCAP_SHOWN_UNDER => {
                let fee =
                    (s * WEBULL_MICROCAP.rate).clamp(WEBULL_MICROCAP_MIN, WEBULL_MICROCAP_MAX);
                possible = Some(format!("possible: up to {} Webull microcap", money(fee)));
                parts.push(format!(
                    "Webull microcap {} (if on Webull's list: $0.003 a share, $0.01 to $50 an order; shown under $5 a share)",
                    money(fee)
                ));
            }
            (_, None) => {
                unknown.push(("Webull microcap", NO_PRICE));
                parts.push(
                    "Webull microcap not estimated: no price (if on Webull's list: $0.003 a share, $0.01 to $50 an order)".into(),
                );
            }
            _ => {}
        }
    }
    // A Webull order with no price says only that a part is not known; the parts name it.
    let quiet = broker == "Webull" && t.price.is_none() && !unknown.is_empty();
    let mut line = match quiet {
        true if total > 0.0 => format!("{} (part not known)", headline(total, true)),
        true => "Fees: part not known".into(),
        false => line_of(total, &unknown),
    };
    if let Some(p) = possible {
        line = format!("{line} · {p}");
    }
    let src = COMMISSION_SOURCES
        .iter()
        .find(|(b, _, _)| *b == broker)
        .map(|(_, s, r)| format!("{s}, read {r}"))
        .unwrap_or_default();
    Line {
        line,
        parts: format!(
            "{} · est. from the terminal's fee table ({src}; regulatory rates from the SEC, FINRA and the CAT NMS Plan, read {})",
            parts.join(" · "),
            SEC.read
        ),
    }
}

/// An exchange name Schwab's quote gives that says the stock trades over the counter.
fn otc(exchange: &str) -> bool {
    let e = exchange.to_ascii_lowercase();
    ["otc", "pink", "grey", "gray"]
        .iter()
        .any(|w| e.contains(w))
}

/// An exchange name Schwab's quote gives that says the stock is listed.
fn listed(exchange: &str) -> bool {
    let e = exchange.to_ascii_lowercase();
    !otc(exchange)
        && ["nyse", "nasdaq", "amex", "bats", "cboe", "iex"]
            .iter()
            .any(|w| e.starts_with(w))
}

/// The Schwab ticket's line when Schwab's own preview gave no commission or fee. A stock is
/// estimated as listed only where the exchange says so; elsewhere the line says it assumes one,
/// and over the counter the extras are not estimated.
pub fn schwab_estimate(
    sell: bool,
    shares: f64,
    contracts: Option<f64>,
    value: Option<f64>,
    exchange: Option<&str>,
    now: DateTime<Utc>,
) -> Line {
    let t = Trade {
        side: if sell { Side::Sell } else { Side::Buy },
        shares: Some(contracts.map_or(shares, |c| c * 100.0)),
        price: None,
        value,
        crypto: false,
        limit: true,
    };
    let (mut total, mut parts, mut unknown) =
        regulatory(&t, trade_date(now), contracts.is_some(), None);
    let commission = contracts.map_or(0.0, |c| c * SCHWAB_OPTION_CONTRACT.rate);
    total += commission;
    parts.insert(
        0,
        format!(
            "Commission {}",
            if commission > 0.0 {
                money(commission)
            } else {
                "$0".into()
            }
        ),
    );
    let mut assumed = false;
    if contracts.is_none() {
        match exchange.map(str::trim).filter(|e| !e.is_empty()) {
            Some(e) if otc(e) => {
                unknown.push(("OTC commission and fees", "not in the table"));
                parts.push(format!(
                    "Exchange {e}, from Schwab's quote: OTC commission and fees not estimated"
                ));
            }
            Some(e) if listed(e) => parts.push(format!("Exchange {e}, from Schwab's quote")),
            other => {
                assumed = true;
                parts.push(format!(
                    "Listed stock assumed: exchange {}; OTC commission and fees not estimated",
                    other.map_or("not given".to_string(), |e| format!(
                        "{e}, from Schwab's quote, not known as listed"
                    ))
                ));
            }
        }
    }
    let mut line = line_of(total, &unknown);
    if assumed {
        line.push_str(" · listed stock assumed");
    }
    Line {
        line,
        parts: format!(
            "{} · est. from the terminal's fee table (Schwab's pricing page, read 2026-12-14): Schwab's preview gave no figure",
            parts.join(" · ")
        ),
    }
}

/// The buying power the broker's account read gives, as given.
pub fn buying_power(bp: Option<&str>) -> Option<String> {
    let t = bp?.trim();
    t.parse::<f64>().ok().filter(|x| x.is_finite())?;
    Some(format!("Buying power {}", crate::broker::dollars_words(t)))
}

/// The account lines a stock Preview shows: only what the broker's read gives. Alpaca's
/// day-trade count and flag are legacy fields and make no line.
pub fn account_lines(a: &crate::broker::Account) -> Vec<String> {
    buying_power(Some(&a.buying_power))
        .into_iter()
        .chain(unsettled(a.unsettled_cash.as_deref()))
        .collect()
}

/// Unsettled cash, said only when the broker gives a figure above zero, as the amount alone.
pub fn unsettled(cash: Option<&str>) -> Option<String> {
    let v: f64 = cash?.trim().parse().ok()?;
    (v.is_finite() && v > 0.0).then(|| format!("Unsettled cash {}", money(v)))
}

fn num(t: Option<&str>) -> Option<f64> {
    t?.trim()
        .parse::<f64>()
        .ok()
        .filter(|x| x.is_finite() && *x > 0.0)
}

/// The keys a shared-flow Preview adds for a screen that shows them: "fees" and, where the broker's
/// account read gives them, "limits". Built from the order as held, after every check; a market
/// order with no price is priced from a fresh price already read for its position, never fetched.
pub fn preview_keys(
    broker: &str,
    order: &crate::broker::Order,
    quote: Option<&crate::broker::Quote>,
    account: Option<&crate::broker::Account>,
    account_src: &str,
    held_price: Option<f64>,
    now: DateTime<Utc>,
) -> Vec<(&'static str, Value)> {
    use crate::broker::{Asset, Side as S};
    if order.asset == Asset::Future {
        return vec![];
    }
    let price = num(order.limit_price.as_deref().filter(|_| order.limit))
        .or_else(|| num(order.ref_price.as_deref()))
        .or_else(|| num(quote.map(|q| q.price.as_str())))
        .or(held_price.filter(|p| p.is_finite() && *p > 0.0 && order.asset == Asset::Stock));
    let t = Trade {
        side: if order.side == S::Sell {
            Side::Sell
        } else {
            Side::Buy
        },
        shares: num(order.qty.as_deref()),
        price,
        value: num(order.notional.as_deref()),
        crypto: order.asset == Asset::Crypto,
        limit: order.limit,
    };
    let mut out = vec![("fees", ticket(broker, &t, now).json())];
    let limits = account
        .filter(|_| order.asset == Asset::Stock)
        .map(account_lines)
        .unwrap_or_default();
    if !limits.is_empty() {
        let said: Vec<Value> = limits
            .into_iter()
            .map(|l| json!({"line": l, "src": account_src}))
            .collect();
        out.push(("limits", Value::Array(said)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(y: i32, m: u32, d: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(y, m, d, 17, 0, 0).unwrap()
    }

    fn stock(side: Side, shares: f64, price: f64) -> Trade {
        Trade {
            side,
            shares: Some(shares),
            price: Some(price),
            value: None,
            crypto: false,
            limit: true,
        }
    }

    #[test]
    fn sec_on_sells_only() {
        let buy = ticket("Alpaca", &stock(Side::Buy, 100.0, 50.0), at(2026, 12, 14));
        assert_eq!(
            buy.line, "Fees under $0.01 est.",
            "CAT is never shown as $0"
        );
        assert!(!buy.parts.contains("SEC $") && !buy.parts.contains("TAF $"));
        assert_eq!(headline(0.0, true), "Fees $0");
        let no_shares = Trade {
            shares: None,
            ..stock(Side::Buy, 1.0, 50.0)
        };
        assert_eq!(
            ticket("Alpaca", &no_shares, at(2026, 12, 14)).line,
            "Fees: CAT not estimated: no price"
        );
        assert_eq!(
            ticket("Alpaca", &stock(Side::Buy, 1.0, 50.0), at(2026, 12, 14)).json()["src"],
            TABLE_SRC
        );
        let sell = ticket("Alpaca", &stock(Side::Sell, 100.0, 500.0), at(2026, 12, 14));
        // 50,000 × 0.0000206 = 1.03, plus CAT 0.0003.
        assert_eq!(sell.line, "Fees ~$1.03 est.");
        assert!(sell.parts.contains("SEC $1.03"));
        assert!(sell.parts.contains("TAF $0.00"));
    }

    #[test]
    fn taf_none_in_december_then_back_in_january_with_its_cap() {
        let dec = ticket(
            "Alpaca",
            &stock(Side::Sell, 10_000.0, 1.0),
            at(2026, 12, 31),
        );
        assert!(dec.parts.contains("TAF $0.00"), "{}", dec.parts);
        let jan = ticket("Alpaca", &stock(Side::Sell, 10_000.0, 1.0), at(2027, 1, 2));
        assert!(jan.parts.contains("TAF $1.95"), "{}", jan.parts);
        let big = ticket(
            "Alpaca",
            &stock(Side::Sell, 1_000_000.0, 1.0),
            at(2027, 1, 2),
        );
        assert!(big.parts.contains("TAF $9.79"), "{}", big.parts);
    }

    #[test]
    fn cat_on_both_sides() {
        let buy = ticket(
            "Webull",
            &stock(Side::Buy, 10_000.0, 20.0),
            at(2026, 12, 14),
        );
        assert!(buy.parts.contains("CAT $0.03"), "{}", buy.parts);
        assert_eq!(buy.line, "Fees ~$0.03 est.");
    }

    #[test]
    fn webull_microcap_only_under_five_dollars_with_min_and_max() {
        let at5 = ticket("Webull", &stock(Side::Buy, 2_800.0, 5.0), at(2026, 12, 14));
        assert!(!at5.line.contains("microcap"));
        let under = ticket("Webull", &stock(Side::Buy, 2_800.0, 4.99), at(2026, 12, 14));
        assert!(
            under.line.contains("possible: up to $8.40 Webull microcap"),
            "{}",
            under.line
        );
        let one = ticket("Webull", &stock(Side::Buy, 1.0, 2.0), at(2026, 12, 14));
        assert!(one.line.contains("up to $0.01 Webull"), "{}", one.line);
        let huge = ticket(
            "Webull",
            &stock(Side::Buy, 100_000.0, 0.5),
            at(2026, 12, 14),
        );
        assert!(huge.line.contains("up to $50.00 Webull"), "{}", huge.line);
        let alpaca = ticket("Alpaca", &stock(Side::Buy, 2_800.0, 2.0), at(2026, 12, 14));
        assert!(!alpaca.line.contains("microcap"));
    }

    #[test]
    fn webull_microcap_needs_a_price() {
        let t = Trade {
            price: None,
            ..stock(Side::Buy, 2_800.0, 1.0)
        };
        let l = ticket("Webull", &t, at(2026, 12, 14));
        assert_eq!(l.line, "Fees ~$0.01 est. (part not known)");
        assert!(
            l.parts.contains("Webull microcap not estimated: no price"),
            "{}",
            l.parts
        );
    }

    #[test]
    fn a_market_sale_with_no_price_names_what_is_not_estimated_and_never_says_zero() {
        let sale = Trade {
            side: Side::Sell,
            shares: Some(10_000.0),
            price: None,
            value: None,
            crypto: false,
            limit: false,
        };
        // Webull: the headline says only that a part is not known; the parts name it.
        let w = ticket("Webull", &sale, at(2026, 12, 14));
        assert_eq!(w.line, "Fees ~$0.03 est. (part not known)");
        assert!(
            w.parts.contains("SEC not estimated: no price")
                && w.parts.contains("Webull microcap not estimated: no price"),
            "{}",
            w.parts
        );
        let nothing = Trade {
            side: Side::Buy,
            shares: None,
            value: Some(500.0),
            ..sale
        };
        let n = ticket("Webull", &nothing, at(2026, 12, 14));
        assert_eq!(n.line, "Fees: part not known");
        let a = ticket("Alpaca", &sale, at(2026, 12, 14));
        assert_eq!(a.line, "Fees ~$0.03 est. · SEC not estimated: no price");
        let dollars = Trade {
            side: Side::Buy,
            shares: None,
            value: Some(500.0),
            ..sale
        };
        let d = ticket("Alpaca", &dollars, at(2026, 12, 14));
        assert_eq!(d.line, "Fees: CAT not estimated: no price");
        assert!(!d.line.contains("$0"));
    }

    fn order(side: crate::broker::Side, qty: &str) -> crate::broker::Order {
        crate::broker::Order {
            account: None,
            client_ref: "c".into(),
            symbol: "ABC".into(),
            side,
            limit: false,
            qty: Some(qty.into()),
            notional: None,
            limit_price: None,
            session: engine::sessions::Session::Regular,
            stop_price: None,
            ref_price: None,
            asset: crate::broker::Asset::Stock,
        }
    }

    #[test]
    fn a_market_sale_is_priced_from_the_fresh_position_price_already_read() {
        let o = order(crate::broker::Side::Sell, "10000");
        let keys = preview_keys("Webull", &o, None, None, "s", Some(2.0), at(2026, 12, 14));
        let line = keys[0].1["line"].as_str().unwrap().to_string();
        // 20,000 × 0.0000206 = 0.41 SEC, CAT 0.03; 10,000 × 0.003 = $30 possible.
        assert_eq!(
            line,
            "Fees ~$0.44 est. · possible: up to $30.00 Webull microcap"
        );
        let none = preview_keys("Webull", &o, None, None, "s", None, at(2026, 12, 14));
        assert_eq!(none[0].1["line"], "Fees ~$0.03 est. (part not known)");
        assert!(
            none[0].1["parts"]
                .as_str()
                .unwrap()
                .contains("Webull microcap not estimated: no price")
        );
        let coin = crate::broker::Order {
            asset: crate::broker::Asset::Crypto,
            ..o.clone()
        };
        let c = preview_keys(
            "Alpaca",
            &coin,
            None,
            None,
            "s",
            Some(2.0),
            at(2026, 12, 14),
        );
        assert_eq!(c[0].1["line"], "Fees: 0.25% of what you receive est.");
    }

    #[test]
    fn the_moomoo_lines_byte_for_byte() {
        let buy = ticket("Moomoo", &stock(Side::Buy, 10.0, 200.0), at(2026, 12, 15));
        assert_eq!(buy.line, "Fees under $0.01 est.");
        assert_eq!(
            buy.parts,
            "Commission $0 · Platform fee $0 (promotion; may end with 30 days' notice) · CAT under $0.01 · Non-retail orders $0.0049 a share, at least $0.99, only after Moomoo's notice: not estimated · est. from the terminal's fee table (Moomoo Financial Inc. Fee Schedule for U.S. Residents, updated 2026-10-01, and Moomoo's pricing page, read 2026-12-15; regulatory rates from the SEC, FINRA and the CAT NMS Plan, read 2026-12-14)"
        );
        let sell = ticket("Moomoo", &stock(Side::Sell, 100.0, 50.0), at(2026, 12, 15));
        assert_eq!(sell.line, "Fees ~$0.10 est.");
        assert!(
            sell.parts
                .contains("SEC $0.10 · TAF $0.00 · CAT under $0.01"),
            "{}",
            sell.parts
        );
        let jan = ticket("Moomoo", &stock(Side::Sell, 100.0, 50.0), at(2027, 1, 4));
        assert_eq!(jan.line, "Fees ~$0.12 est.");
        assert!(!jan.parts.contains("TAF $0.00"), "{}", jan.parts);
        let small = ticket("Moomoo", &stock(Side::Sell, 1.0, 100.0), at(2026, 12, 15));
        assert_eq!(small.line, "Fees ~$0.01 est.");
        assert!(
            small.parts.contains("SEC $0.01 (Moomoo's least a trade)"),
            "{}",
            small.parts
        );
        let elsewhere = ticket("Alpaca", &stock(Side::Sell, 1.0, 100.0), at(2026, 12, 15));
        assert_eq!(
            elsewhere.line, "Fees under $0.01 est.",
            "the floor is Moomoo's only"
        );
        let no_price = Trade {
            side: Side::Sell,
            shares: Some(10_000.0),
            price: None,
            value: None,
            crypto: false,
            limit: false,
        };
        let m = ticket("Moomoo", &no_price, at(2026, 12, 15));
        assert_eq!(m.line, "Fees ~$0.03 est. · SEC not estimated: no price");
        let cheap = ticket("Moomoo", &stock(Side::Buy, 2_800.0, 2.0), at(2026, 12, 15));
        assert!(!cheap.line.contains("microcap") && !cheap.parts.contains("microcap"));
        for l in [&buy, &sell, &small, &m, &cheap] {
            assert!(!l.line.contains("Non-retail"), "{}", l.line);
        }
        let o = crate::broker::Order {
            limit: true,
            limit_price: Some("50".into()),
            ..order(crate::broker::Side::Sell, "100")
        };
        let keys = preview_keys("Moomoo", &o, None, None, "s", None, at(2026, 12, 15));
        assert_eq!(keys[0].1["line"], "Fees ~$0.10 est.");
    }

    #[test]
    fn alpaca_crypto_taker_and_webull_crypto_unknown() {
        let t = Trade {
            side: Side::Buy,
            shares: Some(0.001),
            price: Some(100_000.0),
            value: None,
            crypto: true,
            limit: false,
        };
        let l = ticket("Alpaca", &t, at(2026, 12, 14));
        assert_eq!(l.line, "Fees ~$0.25 est.");
        assert!(l.parts.contains("taker 0.25%"));
        let lim = ticket("Alpaca", &Trade { limit: true, ..t }, at(2026, 12, 14));
        assert_eq!(lim.line, "Fees ~$0.25 est. (up to)");
        let sell = Trade {
            limit: true,
            side: Side::Sell,
            ..t
        };
        assert_eq!(
            ticket("Alpaca", &sell, at(2026, 12, 14)).line,
            "Fees ~$0.25 est. (at limit)"
        );
        let w = ticket("Webull", &t, at(2026, 12, 14));
        assert!(w.line.contains("not published"));
        assert!(!w.parts.contains("SEC $"));
    }

    #[test]
    fn schwab_estimate_when_schwab_gives_none() {
        let l = schwab_estimate(
            true,
            100.0,
            None,
            Some(50_000.0),
            Some("NYSE"),
            at(2026, 12, 14),
        );
        assert_eq!(l.line, "Fees ~$1.03 est.");
        let o = schwab_estimate(false, 0.0, Some(2.0), Some(1_290.0), None, at(2026, 12, 14));
        assert!(o.parts.contains("Commission $1.30"), "{}", o.parts);
        assert!(!o.line.contains("listed"), "{}", o.line);
    }

    #[test]
    fn schwab_estimate_says_a_sale_with_no_value_is_part_not_known() {
        let l = schwab_estimate(true, 100.0, None, None, Some("NASDAQ"), at(2026, 12, 14));
        assert_eq!(
            l.line,
            "Fees under $0.01 est. · SEC not estimated: no price"
        );
    }

    #[test]
    fn schwab_estimate_assumes_a_listed_stock_only_where_it_cannot_tell_and_leaves_otc_unknown() {
        let none = schwab_estimate(false, 100.0, None, Some(1_000.0), None, at(2026, 12, 14));
        assert_eq!(none.line, "Fees under $0.01 est. · listed stock assumed");
        assert!(
            none.parts.contains("OTC commission and fees not estimated"),
            "{}",
            none.parts
        );
        let odd = schwab_estimate(
            false,
            100.0,
            None,
            Some(1_000.0),
            Some("Mutual Fund"),
            at(2026, 12, 14),
        );
        assert!(odd.line.ends_with("listed stock assumed"), "{}", odd.line);
        let otc = schwab_estimate(
            false,
            100.0,
            None,
            Some(1_000.0),
            Some("Pink Sheet"),
            at(2026, 12, 14),
        );
        assert_eq!(
            otc.line,
            "Fees under $0.01 est. · OTC commission and fees not estimated: not in the table"
        );
        assert!(!otc.line.contains("listed"));
    }

    #[test]
    fn option_taf_is_known_only_while_the_rate_is_zero() {
        let dec = schwab_estimate(
            true,
            0.0,
            Some(100.0),
            Some(10_000.0),
            None,
            at(2026, 12, 14),
        );
        assert!(dec.parts.contains("TAF $0.00"), "{}", dec.parts);
        let jan = schwab_estimate(true, 0.0, Some(100.0), Some(10_000.0), None, at(2027, 1, 4));
        assert!(!jan.parts.contains("TAF $1.95"), "{}", jan.parts);
        assert!(jan.line.contains("TAF not estimated"), "{}", jan.line);
    }

    #[test]
    fn buying_power_as_the_broker_gives_it_and_nothing_when_not_given() {
        assert_eq!(
            buying_power(Some("8000")).as_deref(),
            Some("Buying power $8,000.00")
        );
        assert_eq!(
            buying_power(Some("0")).as_deref(),
            Some("Buying power $0.00")
        );
        assert!(buying_power(None).is_none());
        assert!(buying_power(Some("")).is_none());
        assert!(buying_power(Some("n/a")).is_none());
    }

    #[test]
    fn a_legacy_day_trade_count_or_flag_makes_no_line() {
        let a = crate::broker::Account {
            buying_power: "8000".into(),
            pattern_day_trader: true,
            daytrade_count: Some(3),
            ..Default::default()
        };
        let lines = account_lines(&a);
        assert_eq!(lines, vec!["Buying power $8,000.00".to_string()]);
    }

    #[test]
    fn unsettled_only_above_zero() {
        assert!(unsettled(Some("0")).is_none());
        assert!(unsettled(None).is_none());
        assert_eq!(
            unsettled(Some("12.5")).as_deref(),
            Some("Unsettled cash $12.50")
        );
        assert_eq!(
            unsettled(Some("0.004")).as_deref(),
            Some("Unsettled cash under $0.01")
        );
        assert!(unsettled(Some("inf")).is_none());
        assert!(unsettled(Some("NaN")).is_none());
    }
}
