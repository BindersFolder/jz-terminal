use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use zeroize::Zeroizing;

use crate::market::{Lane, Lanes, Problem, bearer};
use crate::words::{Scrub, mask};
use crate::{ACCOUNT_NUMBERS_PATH, ACCOUNT_PATH, BASE, Client, Req, Resp};

const PREVIEW: &str = "previewOrder";
const ORDERS: &str = "orders";
pub const CONFIRM_FOR: Duration = Duration::from_secs(60);
const WORDS_MAX: usize = 400;
const LOOK_BACK: chrono::Duration = chrono::Duration::minutes(2);
const LOOK_AGAIN: Duration = if cfg!(test) {
    Duration::from_millis(10)
} else {
    Duration::from_secs(3)
};
const PAGE: usize = 200;
pub const PAGES_MAX: usize = 8;
const READ_AGAIN: chrono::Duration = chrono::Duration::days(3);
const KEPT_FOR: chrono::Duration = chrono::Duration::days(1);

pub struct Pass(());

impl std::fmt::Debug for Pass {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Pass")
    }
}

fn plain_hash(h: &str) -> bool {
    !h.is_empty()
        && h.len() <= 128
        && h != "accountNumbers"
        && h.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn order_id_ok(id: &str) -> bool {
    (1..=20).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit())
}

pub(crate) fn gate(method: &str, url: &str) -> Result<(), String> {
    let refuse = || Err("not an address the ticket sends to".to_string());
    let Some(rest) = url.strip_prefix(BASE) else {
        return refuse();
    };
    if rest.contains(['%', '#', '\\', '@']) || rest.contains("..") {
        return refuse();
    }
    let (path, query) = match rest.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (rest, None),
    };
    let Some(tail) = path.strip_prefix(ACCOUNT_PATH) else {
        return refuse();
    };
    let parts: Vec<&str> = tail.split('/').collect();
    if parts.is_empty() || !plain_hash(parts[0]) {
        return refuse();
    }
    let ok = match (method, &parts[1..], query) {
        ("POST", [p], None) => *p == PREVIEW || *p == ORDERS,
        ("DELETE", [o, id], None) => *o == ORDERS && order_id_ok(id),
        ("GET", [o], Some(q)) => *o == ORDERS && !q.is_empty(),
        ("GET", [o, id], None) => *o == ORDERS && order_id_ok(id),
        _ => false,
    };
    if ok { Ok(()) } else { refuse() }
}

#[cfg(test)]
pub(crate) fn tests_addresses() -> Vec<(&'static str, String)> {
    let a = format!("{BASE}{ACCOUNT_PATH}HASH1");
    vec![
        ("POST", format!("{a}/{PREVIEW}")),
        ("POST", format!("{a}/{ORDERS}")),
        ("DELETE", format!("{a}/{ORDERS}/123")),
        ("GET", format!("{a}/{ORDERS}?fromEnteredTime=x")),
        ("GET", format!("{a}/{ORDERS}/123")),
    ]
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "UPPERCASE")]
pub enum Side {
    Buy,
    Sell,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "UPPERCASE")]
pub enum Kind {
    Market,
    Limit,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "UPPERCASE")]
pub enum Tif {
    Day,
    Gtc,
}

pub const FRACTION_SEND: &str = "Fractions can be previewed only for now: this test shows whether Schwab takes them from a program.";
pub const FILL_NOTE: &str = "A preview that passes does not prove an order would fill.";

#[derive(Clone, Debug, PartialEq)]
pub enum Quantity {
    Whole(u32),
    Typed(String),
}

impl Serialize for Quantity {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Quantity::Whole(n) => s.serialize_u32(*n),
            Quantity::Typed(t) => s.serialize_str(t),
        }
    }
}

impl<'de> Deserialize<'de> for Quantity {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl serde::de::Visitor<'_> for V {
            type Value = Quantity;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("u32")
            }
            fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<Quantity, E> {
                u32::try_from(v)
                    .map(Quantity::Whole)
                    .map_err(|_| E::invalid_value(serde::de::Unexpected::Unsigned(v), &self))
            }
            fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<Quantity, E> {
                match u64::try_from(v) {
                    Ok(u) => self.visit_u64(u),
                    Err(_) => Err(E::invalid_value(serde::de::Unexpected::Signed(v), &self)),
                }
            }
            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Quantity, E> {
                Ok(Quantity::Typed(v.to_string()))
            }
        }
        d.deserialize_any(V)
    }
}

const QTY_ONE: u64 = 10_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Qty(u64);

impl Qty {
    pub fn units(self) -> u64 {
        self.0
    }

    pub fn as_whole(self) -> Option<u64> {
        self.0.is_multiple_of(QTY_ONE).then_some(self.0 / QTY_ONE)
    }

    pub fn is_whole(self) -> bool {
        self.as_whole().is_some()
    }

    pub fn text(self) -> String {
        let (w, f) = (self.0 / QTY_ONE, self.0 % QTY_ONE);
        if f == 0 {
            w.to_string()
        } else {
            format!("{w}.{}", format!("{f:04}").trim_end_matches('0'))
        }
    }
}

pub fn quantity_units(text: &str) -> Result<u64, String> {
    let t = text.trim();
    let (whole, frac) = t.split_once('.').unwrap_or((t, ""));
    if whole.is_empty() && frac.is_empty()
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || !frac.bytes().all(|b| b.is_ascii_digit())
        || whole.len() > 6
    {
        return Err(format!(
            "the quantity {t:?} is not a quantity: digits, one point, up to 4 decimals"
        ));
    }
    if frac.len() > 4 {
        return Err(format!(
            "the quantity {t} has more than 4 decimals: the ticket takes down to 0.0001"
        ));
    }
    let w: u64 = if whole.is_empty() {
        0
    } else {
        whole
            .parse()
            .map_err(|_| format!("the quantity {t:?} is not a quantity"))?
    };
    let f: u64 = format!("{frac:0<4}")
        .parse()
        .map_err(|_| format!("the quantity {t:?} is not a quantity"))?;
    Ok(w * QTY_ONE + f)
}

const WHOLE_RANGE: &str = "the quantity is a whole number from 1 to 100,000";

fn quantity_of(q: &Quantity, option: bool) -> Result<Qty, String> {
    let units = match q {
        Quantity::Whole(n) => u64::from(*n) * QTY_ONE,
        Quantity::Typed(t) => quantity_units(t)?,
    };
    if units.is_multiple_of(QTY_ONE) {
        if units == 0 || units > 100_000 * QTY_ONE {
            return Err(WHOLE_RANGE.into());
        }
    } else if option {
        return Err("an option's quantity is a whole number of contracts".into());
    } else if units > 100_000 * QTY_ONE {
        return Err("a quantity from 0.0001 to 100,000 shares, up to 4 decimals".into());
    }
    Ok(Qty(units))
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Ticket {
    pub symbol: String,
    #[serde(default)]
    pub option: bool,
    pub side: Side,
    pub quantity: Quantity,
    pub order_type: Kind,
    #[serde(default)]
    pub limit: Option<String>,
    pub duration: Tif,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Osi {
    pub underlying: String,
    pub expiration: NaiveDate,
    pub call: bool,
    pub strike_milli: u64,
}

impl Osi {
    pub fn symbol(&self) -> String {
        format!(
            "{:<6}{}{}{:08}",
            self.underlying,
            self.expiration.format("%y%m%d"),
            if self.call { 'C' } else { 'P' },
            self.strike_milli
        )
    }

    pub fn strike(&self) -> f64 {
        self.strike_milli as f64 / 1000.0
    }

    pub fn words(&self) -> String {
        format!(
            "{} {} {} {}",
            self.underlying,
            self.expiration.format("%Y-%m-%d"),
            trim_num(self.strike()),
            if self.call { "CALL" } else { "PUT" }
        )
    }
}

fn trim_num(x: f64) -> String {
    let s = format!("{x:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

pub fn osi(s: &str) -> Option<Osi> {
    let t: String = s.chars().filter(|c| *c != ' ').collect();
    if !t.is_ascii() || t.len() < 16 || t.len() > 21 {
        return None;
    }
    let (root, rest) = t.split_at(t.len() - 15);
    if root.is_empty()
        || root.len() > 6
        || !root
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '.')
    {
        return None;
    }
    let expiration = NaiveDate::parse_from_str(&rest[..6], "%y%m%d").ok()?;
    let call = match &rest[6..7] {
        "C" => true,
        "P" => false,
        _ => return None,
    };
    let digits = &rest[7..];
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let strike_milli: u64 = digits.parse().ok()?;
    (strike_milli > 0).then(|| Osi {
        underlying: root.to_string(),
        expiration,
        call,
        strike_milli,
    })
}

pub fn stock_ok(s: &str) -> bool {
    (1..=10).contains(&s.len())
        && s.chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '.' || c == '-')
        && s.chars().next().is_some_and(|c| c.is_ascii_uppercase())
}

pub fn price_units(text: &str) -> Result<u64, String> {
    let t = text.trim();
    let bad = || {
        format!(
            "the price {t:?} is not a price: digits, one point, up to two decimals (four under $1)"
        )
    };
    let (whole, frac) = t.split_once('.').unwrap_or((t, ""));
    if whole.is_empty() && frac.is_empty()
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || !frac.bytes().all(|b| b.is_ascii_digit())
        || whole.len() > 7
        || frac.len() > 4
    {
        return Err(bad());
    }
    let w: u64 = if whole.is_empty() {
        0
    } else {
        whole.parse().map_err(|_| bad())?
    };
    let f: u64 = format!("{frac:0<4}").parse().map_err(|_| bad())?;
    let units = w * 10_000 + f;
    if units == 0 {
        return Err("a limit price above $0".into());
    }
    if units >= 10_000 && !units.is_multiple_of(100) {
        return Err(format!(
            "the price {t} has more than two decimals: at $1 or more Schwab takes cents only"
        ));
    }
    Ok(units)
}

pub fn price_text(units: u64) -> String {
    if units >= 10_000 {
        format!("{}.{:02}", units / 10_000, (units % 10_000) / 100)
    } else {
        format!("0.{units:04}")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Built {
    pub body: String,
    pub symbol: String,
    pub option: Option<Osi>,
    pub instruction: &'static str,
    pub side: Side,
    pub quantity: Qty,
    pub kind: Kind,
    pub price: Option<u64>,
    pub duration: Tif,
    pub what: String,
}

impl Built {
    pub fn multiplier(&self) -> f64 {
        if self.option.is_some() { 100.0 } else { 1.0 }
    }

    pub fn opening(&self) -> bool {
        self.side == Side::Buy
    }
}

pub fn build(t: &Ticket) -> Result<Built, String> {
    let quantity = quantity_of(&t.quantity, t.option)?;
    let option = if t.option {
        Some(osi(&t.symbol).ok_or("not an option symbol this ticket can read")?)
    } else {
        None
    };
    let symbol = match &option {
        Some(o) => o.symbol(),
        None => {
            let s = t.symbol.trim().to_string();
            if !stock_ok(&s) {
                return Err("a stock or fund symbol: capital letters, digits, . or -".into());
            }
            s
        }
    };
    if option.is_some() && t.order_type == Kind::Market {
        return Err("an option is limit only on this ticket".into());
    }
    let price = match (t.order_type, &t.limit) {
        (Kind::Limit, Some(p)) => Some(price_units(p)?),
        (Kind::Limit, None) => return Err("a limit order needs a limit price".into()),
        (Kind::Market, None) => None,
        (Kind::Market, Some(_)) => return Err("a market order has no limit price".into()),
    };
    let instruction = match (&option, t.side) {
        (None, Side::Buy) => "BUY",
        (None, Side::Sell) => "SELL",
        (Some(_), Side::Buy) => "BUY_TO_OPEN",
        (Some(_), Side::Sell) => "SELL_TO_CLOSE",
    };
    let duration = match t.duration {
        Tif::Day => "DAY",
        Tif::Gtc => "GOOD_TILL_CANCEL",
    };
    let kind = match t.order_type {
        Kind::Market => "MARKET",
        Kind::Limit => "LIMIT",
    };
    let asset = if option.is_some() { "OPTION" } else { "EQUITY" };
    let mut o = serde_json::Map::new();
    if option.is_some() {
        o.insert("complexOrderStrategyType".into(), json!("NONE"));
    }
    o.insert("orderType".into(), json!(kind));
    o.insert("session".into(), json!("NORMAL"));
    if let Some(p) = price {
        o.insert("price".into(), json!(price_text(p)));
    }
    o.insert("duration".into(), json!(duration));
    o.insert("orderStrategyType".into(), json!("SINGLE"));
    const MARK: &str = "\u{1}quantity";
    let leg_quantity = match quantity.as_whole() {
        Some(n) => json!(n),
        None => json!(MARK),
    };
    o.insert(
        "orderLegCollection".into(),
        json!([{"instruction": instruction, "quantity": leg_quantity, "instrument": {"symbol": symbol, "assetType": asset}}]),
    );
    let mut body = Value::Object(o).to_string();
    if !quantity.is_whole() {
        body = body.replacen(&json!(MARK).to_string(), &quantity.text(), 1);
    }
    let unit = match (&option, quantity.units() <= QTY_ONE) {
        (Some(_), true) => "contract".to_string(),
        (Some(_), false) => "contracts".to_string(),
        (None, true) => "share".to_string(),
        (None, false) => "shares".to_string(),
    };
    let thing = match &option {
        Some(o) => format!("{} (1 contract = 100 shares)", o.words()),
        None => symbol.clone(),
    };
    let what = format!(
        "{} {} {unit} of {thing}, {}{}, {}",
        instruction.replace('_', " "),
        quantity.text(),
        kind,
        price
            .map(|p| format!(" {}", price_text(p)))
            .unwrap_or_default(),
        if t.duration == Tif::Day {
            "day"
        } else {
            "good till cancelled"
        }
    );
    Ok(Built {
        body,
        symbol,
        option,
        instruction,
        side: t.side,
        quantity,
        kind: t.order_type,
        price,
        duration: t.duration,
        what,
    })
}

pub fn ticket_of_body(body: &str) -> Option<Built> {
    let v: Value = serde_json::from_str(body).ok()?;
    let leg = &v["orderLegCollection"][0];
    let option = leg["instrument"]["assetType"].as_str()? == "OPTION";
    let t = Ticket {
        symbol: leg["instrument"]["symbol"].as_str()?.to_string(),
        option,
        side: match leg["instruction"].as_str()? {
            "BUY" | "BUY_TO_OPEN" => Side::Buy,
            _ => Side::Sell,
        },
        quantity: Quantity::Whole(u32::try_from(leg["quantity"].as_u64()?).ok()?),
        order_type: if v["orderType"].as_str()? == "MARKET" {
            Kind::Market
        } else {
            Kind::Limit
        },
        limit: v["price"].as_str().map(str::to_string),
        duration: if v["duration"].as_str()? == "DAY" {
            Tif::Day
        } else {
            Tif::Gtc
        },
    };
    build(&t).ok().filter(|b| b.body == body)
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    pub per_order_cents: i64,
    pub per_day: u32,
    pub far_pct: f64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            per_order_cents: 50_000,
            per_day: 10,
            far_pct: 5.0,
        }
    }
}

pub const NOT_COUNTED: u32 = u32::MAX;

#[derive(Clone, Debug, Default)]
pub struct Facts {
    pub long: f64,
    pub short: f64,
    pub working_sell: f64,
    pub orders_cut: bool,
    pub bid: Option<f64>,
    pub ask: Option<f64>,
    pub quote_age: Option<i64>,
    pub realtime: Option<bool>,
    pub regular: bool,
    /// Orders sent today, NOT_COUNTED when they could not be read.
    pub today: u32,
    pub limits: Limits,
    pub date: NaiveDate,
    pub limits_problem: Option<String>,
    pub security: String,
    pub instrument: Option<Result<crate::market::Named, String>>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Stop {
    Refused(String),
    AskSure(String),
}

#[derive(Clone, Debug)]
pub struct Checked {
    pub built: Built,
    pub value_cents: Option<i64>,
    pub notes: Vec<String>,
    /// What of the Limits page's numbers a buy is past: a note, never a refusal.
    pub over: Option<String>,
}

pub const FRESH_SECS: i64 = 5;

fn quote_flaw(f: &Facts) -> Option<String> {
    let age = match f.quote_age {
        None => return Some("given with no time".into()),
        Some(a) if a > FRESH_SECS => Some(format!("{a} seconds old")),
        Some(_) => None,
    };
    let kind = match f.realtime {
        Some(true) => None,
        Some(false) => Some("delayed".to_string()),
        None => Some("not said to be real-time".to_string()),
    };
    match (age, kind) {
        (None, None) => None,
        (a, k) => Some(
            [a, k]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" and "),
        ),
    }
}

fn missing_words(bid: Option<f64>, ask: Option<f64>) -> &'static str {
    match (bid, ask) {
        (None, None) => "no buyers' price (bid) and no sellers' price (ask)",
        (None, Some(_)) => "no buyers' price (bid)",
        _ => "no sellers' price (ask)",
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    Fine,
    Refuse(String),
    Ask(String),
}

pub fn verdict(shown: &str, n: &crate::market::Named, option: bool) -> Verdict {
    if !n.known {
        return Verdict::Refuse(if n.invalid {
            format!("Schwab does not know {shown}")
        } else {
            format!("Schwab gave no answer for {shown} right now: try again")
        });
    }
    let Some(main) = n.main_type.as_deref() else {
        return Verdict::Fine;
    };
    let kind = crate::market::kind_words(Some(main), n.sub_type.as_deref())
        .unwrap_or_else(|| main.to_string());
    let no = |w: String| Verdict::Refuse(w);
    match (option, main) {
        (false, "EQUITY") | (true, "OPTION") => Verdict::Fine,
        (false, "OPTION") => no(format!(
            "{shown} is an option: open it from the option chain's Ticket"
        )),
        (_, "INDEX") => no(format!(
            "{shown} is an index: an index itself cannot be bought or sold"
        )),
        (_, "MUTUAL_FUND") => no(format!(
            "Schwab lists {shown} as a {}: this ticket trades stocks and ETFs; buy it in Schwab's own app",
            kind.to_lowercase()
        )),
        (_, "FUTURE" | "FUTURE_OPTION" | "FOREX") => no(format!(
            "Schwab lists {shown} as: {kind}. This ticket trades stocks, ETFs and single options only"
        )),
        _ => Verdict::Ask(format!(
            "Schwab lists {shown} as \"{kind}\" (its word: {main}), a word this ticket does not know; Schwab's own preview will judge the order."
        )),
    }
}

pub fn sale_note(
    shown: &str,
    got: &Result<crate::market::Named, String>,
    option: bool,
    held: f64,
) -> Option<String> {
    let first = match got {
        Err(why) => format!("Schwab's name for {shown} could not be read right now ({why})"),
        Ok(n) if !n.known => format!("Schwab gave no name for {shown} right now"),
        Ok(n) => {
            if verdict(shown, n, option) == Verdict::Fine {
                return None;
            }
            let main = n.main_type.as_deref().unwrap_or("");
            let kind = crate::market::kind_words(Some(main), n.sub_type.as_deref())
                .unwrap_or_else(|| main.to_string());
            format!("Schwab lists {shown} as \"{kind}\"")
        }
    };
    let unit = if option { "contracts" } else { "shares" };
    Some(format!(
        "{first}; you hold {} {unit}: you can still sell them. Schwab's own preview judges the sale.",
        trim_num(held)
    ))
}

pub fn shape_stop(s: &str) -> String {
    let s = s.trim();
    if s.starts_with('$') {
        format!("{s} is an index ($ in front): an index itself cannot be bought or sold")
    } else if s.starts_with('/') {
        format!("{s} is a future (/ in front): not traded on this ticket")
    } else if osi(s).is_some() {
        format!("{s} is an option contract: open it from the option chain's Ticket")
    } else {
        "a stock or fund symbol: capital letters, digits, . or -".to_string()
    }
}

fn cents(x: f64) -> i64 {
    (x * 100.0).round() as i64
}

fn price_of(p: f64) -> u64 {
    (p * 10_000.0).round().max(0.0) as u64
}

fn held_units(free: f64) -> u64 {
    ((free + 1e-9) * QTY_ONE as f64).floor().max(0.0) as u64
}

fn fraction_cents(q: Qty, price_units: u64) -> i64 {
    let v = (u128::from(q.units()) * u128::from(price_units) + 500_000) / 1_000_000;
    i64::try_from(v).unwrap_or(i64::MAX)
}

fn dollars(c: i64) -> String {
    let neg = c < 0;
    let c = c.abs();
    let w = (c / 100).to_string();
    let mut g = String::new();
    for (i, ch) in w.chars().enumerate() {
        if i > 0 && (w.len() - i).is_multiple_of(3) {
            g.push(',');
        }
        g.push(ch);
    }
    format!("{}${g}.{:02}", if neg { "-" } else { "" }, c % 100)
}

pub fn check(t: &Ticket, f: &Facts, sure: bool) -> Result<Checked, Stop> {
    let b = build(t).map_err(Stop::Refused)?;
    if let Some(o) = &b.option {
        if o.underlying.chars().any(|c| c.is_ascii_digit()) {
            return Err(Stop::Refused(format!(
                "{} is an adjusted option (a digit in its root): one contract may not be 100 shares. Not built on this ticket.",
                o.underlying
            )));
        }
        if o.expiration < f.date {
            return Err(Stop::Refused(format!(
                "this contract expired on {}: it cannot be traded",
                o.expiration.format("%Y-%m-%d")
            )));
        }
    }
    let whole = b.quantity.as_whole();
    let mut notes = vec![];
    let unit = if b.option.is_some() {
        "contracts"
    } else {
        "shares"
    };
    match b.side {
        Side::Sell => {
            let free = (f.long - f.working_sell).max(0.0);
            let over = match whole {
                Some(n) => n as f64 > free + 1e-9,
                None => b.quantity.units() > held_units(free),
            };
            if over {
                return Err(Stop::Refused(format!(
                    "Schwab shows {} {unit} held and {} already working to sell: at most {} can be sold. Selling more than is held is not built (a short sale{}).",
                    trim_num(f.long),
                    trim_num(f.working_sell),
                    trim_num(free),
                    if b.option.is_some() {
                        ", or writing an option"
                    } else {
                        ""
                    }
                )));
            }
            if f.orders_cut {
                notes.push(
                    "Not every order of the last six months could be read (the newest were): an older order still working to sell may not be counted here."
                        .into(),
                );
            }
        }
        Side::Buy => {
            if f.short > 0.0 {
                return Err(Stop::Refused(format!(
                    "Schwab shows a short position of {} {unit} here: covering it is not built on this ticket",
                    trim_num(f.short)
                )));
            }
        }
    }
    if let Some(got) = &f.instrument {
        let shown = b.symbol.split_whitespace().collect::<Vec<_>>().join(" ");
        let option = b.option.is_some();
        match (b.side, got) {
            (Side::Sell, _) => notes.extend(sale_note(&shown, got, option, f.long)),
            (Side::Buy, Err(why)) => return Err(Stop::Refused(why.clone())),
            (Side::Buy, Ok(n)) => match verdict(&shown, n, option) {
                Verdict::Fine => {}
                Verdict::Refuse(w) => return Err(Stop::Refused(w)),
                Verdict::Ask(q) if sure => notes.push(q),
                Verdict::Ask(q) => {
                    let mut g = f.clone();
                    g.instrument = None;
                    return Err(match check(t, &g, false) {
                        Err(Stop::Refused(r)) => Stop::Refused(r),
                        Err(Stop::AskSure(more)) => Stop::AskSure(format!("{q} Also: {more}")),
                        Ok(_) => Stop::AskSure(format!("{q} Are you sure?")),
                    });
                }
            },
        }
    }
    let security = if f.security.is_empty() {
        b.symbol.split_whitespace().collect::<Vec<_>>().join(" ")
    } else {
        f.security.clone()
    };
    let live = |x: Option<f64>| x.filter(|p| p.is_finite() && *p > 0.0);
    let (bid, ask) = (live(f.bid), live(f.ask));
    let shown = |x: Option<f64>| x.map_or("none".into(), |p| format!("{p:.2}"));
    if b.kind == Kind::Market {
        if !f.regular {
            return Err(Stop::Refused(
                "a market order only while New York's regular session is open (9:30 am to the close): outside it, the prices buyers and sellers show at Schwab are not what it would meet. Use a limit."
                    .into(),
            ));
        }
        let missing = missing_words(bid, ask);
        if b.side == Side::Buy && ask.is_none() {
            return Err(Stop::Refused(format!(
                "Schwab is showing {missing} for {security} right now, so a market order cannot be previewed. Use a limit."
            )));
        }
        let when = match quote_flaw(f) {
            Some(w) if bid.is_some() || ask.is_some() => {
                format!(", prices that are {w}: the market may be elsewhere now")
            }
            _ => " now".to_string(),
        };
        notes.push(format!(
            "A market order meets the market: buyers at {} (bid), sellers at {} (ask) at Schwab{when}.",
            shown(bid),
            shown(ask)
        ));
        if bid.is_none() || ask.is_none() {
            notes.push(format!(
                "Schwab is showing {missing} for {security} right now: what a market order would get is not known."
            ));
        }
    }
    let limit = b.price.map(|u| u as f64 / 10_000.0);
    if let Some(p) = &f.limits_problem {
        if b.opening() {
            return Err(Stop::Refused(p.clone()));
        }
        if !sure {
            return Err(Stop::AskSure(format!(
                "{p}. A sale of what you hold is not stopped by your limits, but it could not be checked against them. Are you sure?"
            )));
        }
        notes.push(format!(
            "{p}: this sale was not checked against your limits."
        ));
    }
    if let Some(l) = limit.filter(|_| f.limits_problem.is_none()) {
        let far = f.limits.far_pct / 100.0;
        match (b.side, ask, bid) {
            (_, None, _) | (_, _, None) => {
                let missing = missing_words(bid, ask);
                if !sure {
                    return Err(Stop::AskSure(format!(
                        "Schwab is showing {missing} for {security} right now (a closed market or a halt), so the ticket cannot check your limit of ${l:.2} against the market. Are you sure?"
                    )));
                }
                notes.push(format!(
                    "Your limit was not checked against the market: Schwab showed {missing}."
                ));
            }
            (Side::Buy, Some(a), _) if !sure && l > a * (1.0 + far) => {
                return Err(Stop::AskSure(format!(
                    "Your buy limit {l:.2} is {:.1}% above what sellers ask at Schwab ({a:.2}, the ask): it would buy at the market, up to your limit. Are you sure?",
                    (l / a - 1.0) * 100.0
                )));
            }
            (Side::Sell, _, Some(bd)) if !sure && l < bd * (1.0 - far) => {
                return Err(Stop::AskSure(format!(
                    "Your sell limit {l:.2} is {:.1}% below what buyers bid at Schwab ({bd:.2}, the bid): it would sell at the market, down to your limit. Are you sure?",
                    (1.0 - l / bd) * 100.0
                )));
            }
            _ => {}
        }
        if bid.is_some()
            && ask.is_some()
            && let Some(w) = quote_flaw(f)
        {
            notes.push(format!(
                "Your limit was compared with Schwab's prices that are {w}: the market may be elsewhere now."
            ));
        }
    }
    let per = match b.side {
        Side::Buy => limit.or(ask),
        Side::Sell => limit.or(bid),
    };
    let value_cents = per.map(|p| match whole {
        Some(n) => cents(p * n as f64 * b.multiplier()),
        None => fraction_cents(b.quantity, b.price.unwrap_or_else(|| price_of(p))),
    });
    let over = b.opening().then(|| past_limits(value_cents, f)).flatten();
    Ok(Checked {
        built: b,
        value_cents,
        notes,
        over,
    })
}

fn past_limits(value_cents: Option<i64>, f: &Facts) -> Option<String> {
    let l = &f.limits;
    let size = value_cents.filter(|v| *v > l.per_order_cents).map(|v| {
        format!(
            "about {} is over {} an order",
            dollars(v),
            dollars(l.per_order_cents)
        )
    });
    let count = match f.today {
        NOT_COUNTED => Some("today's orders could not be counted".to_string()),
        n if n >= l.per_day => Some(format!("order {} today, past {} a day", n + 1, l.per_day)),
        _ => None,
    };
    let past: Vec<String> = size.into_iter().chain(count).collect();
    (!past.is_empty()).then(|| format!("Limits page: {}.", past.join("; ")))
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct AccountFacts {
    pub kind: Option<String>,
    pub cash: Option<f64>,
    pub buying_power: Option<f64>,
}

pub fn account_facts(v: &Value) -> AccountFacts {
    let b = &v["securitiesAccount"]["currentBalances"];
    let n = |x: &Value| x.as_f64().filter(|f| f.is_finite());
    AccountFacts {
        kind: account_type(v),
        cash: n(&b["cashAvailableForTrading"]),
        buying_power: n(&b["buyingPower"]).or_else(|| n(&b["cashAvailableForTrading"])),
    }
}

pub fn account_type(v: &Value) -> Option<String> {
    let t = v["securitiesAccount"]["type"].as_str()?.trim();
    match t {
        "" => None,
        "CASH" => Some("Cash".into()),
        "MARGIN" => Some("Margin".into()),
        other
            if other.chars().all(|c| c.is_ascii_alphabetic() || c == '_') && other.len() <= 20 =>
        {
            Some(other.replace('_', " ").to_lowercase())
        }
        _ => None,
    }
}

#[derive(Clone)]
pub struct Account {
    pub key: String,
    pub masked: String,
    number: Zeroizing<String>,
    hash: Zeroizing<String>,
}

impl std::fmt::Debug for Account {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Account({})", self.masked)
    }
}

fn key_of(hash: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in hash.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("a{h:016x}")
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct Position {
    pub symbol: String,
    pub asset: String,
    pub long: f64,
    pub short: f64,
    pub average: Option<f64>,
    pub market_value: Option<f64>,
    pub day_pl: Option<f64>,
    pub put_call: Option<String>,
    pub underlying: Option<String>,
    pub description: Option<String>,
}

fn bare(s: &str) -> String {
    s.chars().filter(|c| *c != ' ').collect()
}

pub fn held(positions: &[Position], symbol: &str) -> (f64, f64) {
    let want = bare(symbol);
    positions
        .iter()
        .filter(|p| bare(&p.symbol) == want)
        .fold((0.0, 0.0), |(l, s), p| (l + p.long, s + p.short))
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct Order {
    pub id: String,
    pub status: String,
    pub entered: Option<String>,
    pub closed: Option<String>,
    pub instruction: String,
    pub symbol: String,
    pub asset: String,
    pub quantity: f64,
    pub filled: f64,
    pub remaining: f64,
    pub order_type: String,
    pub price: Option<f64>,
    pub duration: String,
    pub session: String,
    pub cancelable: bool,
    pub fill_price: Option<f64>,
    pub words: Option<String>,
    #[serde(skip)]
    pub parts: Vec<Part>,
}

impl Order {
    /// It and every order tied to it (a bracket's sale) are over: it will not change again.
    fn ended(&self) -> bool {
        is_final(&self.status) && self.parts.iter().all(|p| p.done)
    }
}

type Window = (DateTime<Utc>, DateTime<Utc>);

/// One account's orders as last read. What ended is kept; the last days and what still works
/// are read again each time.
#[derive(Clone, Debug)]
pub struct KeptOrders {
    pub orders: Vec<Order>,
    at: DateTime<Utc>,
    all_at: DateTime<Utc>,
    /// The requests it took to read everything.
    reads: usize,
    /// The times the reads have not reached yet, the newest last.
    left: Vec<Window>,
    crowded: bool,
}

impl KeptOrders {
    /// Some orders are still unread.
    pub fn cut(&self) -> bool {
        self.crowded || !self.left.is_empty()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Part {
    pub instruction: String,
    pub symbol: String,
    pub remaining: f64,
    pub done: bool,
    pub replaced: bool,
}

fn parts_of(v: &Value, depth: u8, out: &mut Vec<Part>) {
    let status = text(&v["status"]).unwrap_or_default();
    let quantity = num(&v["quantity"]);
    let left = num(&v["remainingQuantity"])
        .or_else(|| quantity.map(|q| (q - num(&v["filledQuantity"]).unwrap_or(0.0)).max(0.0)));
    for l in v["orderLegCollection"].as_array().into_iter().flatten() {
        let lq = num(&l["quantity"]).unwrap_or(0.0);
        let remaining = match (quantity, left) {
            (Some(q), Some(r)) if q > 0.0 => lq * (r / q).clamp(0.0, 1.0),
            _ => lq,
        };
        out.push(Part {
            instruction: text(&l["instruction"]).unwrap_or_default(),
            symbol: text(&l["instrument"]["symbol"]).unwrap_or_default(),
            remaining,
            done: is_final(&status),
            replaced: status == "REPLACED",
        });
    }
    if depth > 0 {
        for c in v["childOrderStrategies"].as_array().into_iter().flatten() {
            parts_of(c, depth - 1, out);
        }
    }
}

pub const FINAL: [&str; 5] = ["FILLED", "CANCELED", "REJECTED", "EXPIRED", "REPLACED"];

pub fn is_final(status: &str) -> bool {
    FINAL.contains(&status)
}

/// What filled of an order that ended with something filled: "60 of 100 filled at 12.34".
pub fn filled_words(o: &Order) -> Option<String> {
    (o.filled > 0.0).then(|| {
        let at = match o.fill_price {
            Some(p) if p < 1.0 => format!(" at {p:.4}"),
            Some(p) => format!(" at {p:.2}"),
            None => String::new(),
        };
        format!(
            "{} of {} filled{at}",
            trim_num(o.filled),
            trim_num(o.quantity)
        )
    })
}

pub fn working_sell(orders: &[Order], symbol: &str) -> f64 {
    let want = bare(symbol);
    orders
        .iter()
        .flat_map(|o| o.parts.iter())
        .filter(|p| {
            !p.done
                && (p.instruction == "SELL" || p.instruction == "SELL_TO_CLOSE")
                && bare(&p.symbol) == want
        })
        .map(|p| p.remaining)
        .sum()
}

fn num(v: &Value) -> Option<f64> {
    v.as_f64().filter(|x| x.is_finite())
}

fn text(v: &Value) -> Option<String> {
    v.as_str().map(str::to_string)
}

fn parse_order(v: &Value, scrub: &Scrub) -> Option<Order> {
    let id = match &v["orderId"] {
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        _ => return None,
    };
    if !order_id_ok(&id) {
        return None;
    }
    let leg = &v["orderLegCollection"][0];
    let mut paid = 0.0;
    let mut got = 0.0;
    for a in v["orderActivityCollection"]
        .as_array()
        .into_iter()
        .flatten()
    {
        for l in a["executionLegs"].as_array().into_iter().flatten() {
            if let (Some(p), Some(q)) = (num(&l["price"]), num(&l["quantity"])) {
                paid += p * q;
                got += q;
            }
        }
    }
    let quantity = num(&v["quantity"])
        .or_else(|| num(&leg["quantity"]))
        .unwrap_or(0.0);
    let filled = num(&v["filledQuantity"]).unwrap_or(0.0);
    Some(Order {
        id,
        status: text(&v["status"]).unwrap_or_else(|| "UNKNOWN".into()),
        entered: text(&v["enteredTime"]),
        closed: text(&v["closeTime"]),
        instruction: text(&leg["instruction"]).unwrap_or_default(),
        symbol: text(&leg["instrument"]["symbol"]).unwrap_or_default(),
        asset: text(&leg["instrument"]["assetType"]).unwrap_or_default(),
        quantity,
        filled,
        remaining: num(&v["remainingQuantity"]).unwrap_or((quantity - filled).max(0.0)),
        order_type: text(&v["orderType"]).unwrap_or_default(),
        price: num(&v["price"]).or_else(|| v["price"].as_str().and_then(|s| s.parse().ok())),
        duration: text(&v["duration"]).unwrap_or_default(),
        session: text(&v["session"]).unwrap_or_default(),
        cancelable: v["cancelable"].as_bool().unwrap_or(false),
        fill_price: (got > 0.0).then(|| paid / got),
        words: text(&v["statusDescription"])
            .map(|w| scrub.text(&w).chars().take(WORDS_MAX).collect()),
        parts: {
            let mut p = vec![];
            parts_of(v, 4, &mut p);
            p
        },
    })
}

fn parse_positions(v: &Value) -> Vec<Position> {
    v["securitiesAccount"]["positions"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|p| {
            let i = &p["instrument"];
            Position {
                symbol: text(&i["symbol"]).unwrap_or_default(),
                asset: text(&i["assetType"]).unwrap_or_default(),
                long: num(&p["longQuantity"]).unwrap_or(0.0),
                short: num(&p["shortQuantity"]).unwrap_or(0.0),
                average: num(&p["averagePrice"]),
                market_value: num(&p["marketValue"]),
                day_pl: num(&p["currentDayProfitLoss"]),
                put_call: text(&i["putCall"]),
                underlying: text(&i["underlyingSymbol"]),
                description: text(&i["description"]),
            }
        })
        .collect()
}

pub fn list_time(t: DateTime<Utc>) -> String {
    t.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}

pub fn entered_at(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S%z")
        .or_else(|_| DateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S%.f%z"))
        .or_else(|_| DateTime::parse_from_rfc3339(s))
        .ok()
        .map(|t| t.with_timezone(&Utc))
}

const SKEW: chrono::Duration = chrono::Duration::seconds(2);

#[derive(Clone, Debug, Default)]
pub struct Step {
    pub kind: &'static str,
    pub account: String,
    pub account_key: String,
    pub what: String,
    pub body: String,
    pub order_id: Option<String>,
    pub known: Vec<String>,
    pub watcher: bool,
}

#[derive(Clone, Debug, Default)]
pub struct After {
    pub status: &'static str,
    pub http: Option<u16>,
    pub order_id: Option<String>,
    pub state: Option<String>,
    pub words: String,
}

pub trait Journal: Send + Sync {
    fn before(&self, s: &Step) -> Result<i64, String>;
    fn after(&self, id: i64, a: &After) -> Result<(), String>;
    fn twin(&self, account_key: &str, body: &str) -> Result<Option<String>, String>;
    fn taken(&self, account_key: &str) -> Vec<String>;
}

#[derive(Clone, Copy, Debug)]
struct Made {
    at: Instant,
    wall: DateTime<Utc>,
}

impl Made {
    fn now() -> Self {
        Self {
            at: Instant::now(),
            wall: Utc::now(),
        }
    }

    fn over(&self, at: Instant, wall: DateTime<Utc>) -> bool {
        at.duration_since(self.at) >= CONFIRM_FOR
            || wall - self.wall >= chrono::Duration::from_std(CONFIRM_FOR).expect("60 s")
    }

    fn ends(&self) -> DateTime<Utc> {
        self.wall + chrono::Duration::from_std(CONFIRM_FOR).expect("60 s")
    }
}

struct Pending {
    id: Zeroizing<String>,
    session: Zeroizing<String>,
    account: Account,
    built: Built,
    made: Made,
}

struct PendingCancel {
    id: Zeroizing<String>,
    session: Zeroizing<String>,
    account: Account,
    order: Order,
    made: Made,
}

#[derive(Default)]
pub struct Confirmations {
    send: Mutex<Option<Pending>>,
    cancel: Mutex<Option<PendingCancel>>,
}

pub struct Live {
    id: Zeroizing<String>,
    session: Zeroizing<String>,
    account: Account,
    built: Built,
    made: Made,
}

pub struct LiveCancel {
    account: Account,
    order: Order,
}

impl std::fmt::Debug for Live {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Live({:?}, {})", self.account, self.built.what)
    }
}

impl std::fmt::Debug for LiveCancel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "LiveCancel({:?}, {})", self.account, self.order.id)
    }
}

fn new_id() -> Zeroizing<String> {
    let mut b = [0u8; 16];
    getrandom::getrandom(&mut b).expect("the system's random numbers");
    Zeroizing::new(b.iter().map(|x| format!("{x:02x}")).collect())
}

fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

impl Confirmations {
    pub fn end(&self) {
        *self.send.lock().expect("confirmations") = None;
    }

    pub fn end_cancel(&self) {
        *self.cancel.lock().expect("confirmations") = None;
    }

    pub fn live_for(&self, now: Instant) -> Option<u64> {
        let g = self.send.lock().expect("confirmations");
        g.as_ref()
            .filter(|p| !p.made.over(now, Utc::now()))
            .and_then(|p| CONFIRM_FOR.checked_sub(now.duration_since(p.made.at)))
            .map(|d| d.as_secs())
    }

    fn mint(&self, session: &str, account: &Account, built: &Built) -> String {
        let id = new_id();
        let out = id.to_string();
        *self.send.lock().expect("confirmations") = Some(Pending {
            id,
            session: Zeroizing::new(session.to_string()),
            account: account.clone(),
            built: built.clone(),
            made: Made::now(),
        });
        out
    }

    pub fn redeem(
        &self,
        id: &str,
        session: &str,
        account_key: &str,
        built: &Built,
        now: Instant,
    ) -> Result<Live, String> {
        let p = self
            .send
            .lock()
            .expect("confirmations")
            .take()
            .ok_or("no live Preview to confirm: Preview again")?;
        if !same(&p.id, id) {
            return Err("that confirmation is not the live one: Preview again".into());
        }
        if !same(&p.session, session) {
            return Err("the Preview was made on another screen: Preview again here".into());
        }
        if p.made.over(now, Utc::now()) {
            return Err("the Preview is more than 60 seconds old: Preview again".into());
        }
        if p.account.key != account_key {
            return Err("the account is not the one previewed: Preview again".into());
        }
        if p.built.body != built.body {
            return Err("the ticket changed after the Preview: Preview again".into());
        }
        Ok(Live {
            id: p.id,
            session: p.session,
            account: p.account,
            built: p.built,
            made: p.made,
        })
    }

    pub fn give_back(&self, live: Live) -> Option<u64> {
        let mut g = self.send.lock().expect("confirmations");
        if g.is_some() || live.made.over(Instant::now(), Utc::now()) {
            return None;
        }
        let left = CONFIRM_FOR.checked_sub(live.made.at.elapsed())?.as_secs();
        *g = Some(Pending {
            id: live.id,
            session: live.session,
            account: live.account,
            built: live.built,
            made: live.made,
        });
        Some(left)
    }

    pub fn redeem_cancel(
        &self,
        id: &str,
        session: &str,
        order_id: &str,
        now: Instant,
    ) -> Result<LiveCancel, String> {
        let p = self
            .cancel
            .lock()
            .expect("confirmations")
            .take()
            .ok_or("no live cancel to confirm: tap Cancel again")?;
        if !same(&p.id, id) || !same(&p.session, session) || p.order.id != order_id {
            return Err("that is not the cancel asked for: tap Cancel again".into());
        }
        if p.made.over(now, Utc::now()) {
            return Err("the cancel was asked more than 60 seconds ago: tap Cancel again".into());
        }
        Ok(LiveCancel {
            account: p.account,
            order: p.order,
        })
    }
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct Previewed {
    pub confirm: Option<String>,
    pub what: String,
    pub account: String,
    pub http: Option<u16>,
    pub problem: Option<String>,
    pub order_value: Option<f64>,
    pub projected_buying_power: Option<f64>,
    pub projected_available_fund: Option<f64>,
    pub commission: Option<f64>,
    pub fees: Option<f64>,
    pub rejects: Vec<String>,
    pub warns: Vec<String>,
    pub reviews: Vec<String>,
    pub alerts: Vec<String>,
    pub accepts: Vec<String>,
    pub terminal_value: Option<f64>,
    pub value_note: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview_only: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fill_note: Option<&'static str>,
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct Placed {
    pub status: &'static str,
    #[serde(skip)]
    pub row: Option<i64>,
    pub order_id: Option<String>,
    pub http: Option<u16>,
    pub words: String,
    pub read: Option<Order>,
    pub found: Vec<Order>,
    pub what: String,
    pub account: String,
    pub ran_out_at: Option<String>,
    pub journal_failed: Option<String>,
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct Cancelled {
    pub status: &'static str,
    pub order_id: String,
    pub http: Option<u16>,
    pub words: String,
    pub read: Option<Order>,
    pub what: String,
    pub account: String,
    pub journal_failed: Option<String>,
}

const NOT_SENT: [&str; 3] = [
    "this build does not reach Schwab",
    "Schwab's address could not be looked up",
    "no connection to Schwab",
];

fn not_sent(e: &str) -> bool {
    NOT_SENT.contains(&e) || e.contains("nothing more was sent")
}

pub struct Door<'a> {
    pub root: &'a Path,
    pub client: &'a Client,
    pub journal: &'a dyn Journal,
    pub lanes: Option<&'a Lanes>,
    pub lane: Lane,
}

pub fn held_by_pace(p: &Problem) -> bool {
    matches!(p, Problem::Paced(_)) || p.words().contains("nothing more was sent")
}

fn add_preview_words(v: &Value, key: &str, out: &mut Vec<String>, scrub: &Scrub) {
    for r in v["orderValidationResult"][key]
        .as_array()
        .into_iter()
        .flatten()
    {
        let w = text(&r["message"])
            .or_else(|| text(&r["activityMessage"]))
            .or_else(|| text(&r["validationRuleName"]))
            .unwrap_or_else(|| "(Schwab gave no words)".into());
        out.push(scrub.text(&w).chars().take(WORDS_MAX).collect());
    }
}

fn sum_values(legs: &Value, list: &str) -> Option<f64> {
    let mut total = None;
    for l in legs.as_array().into_iter().flatten() {
        for v in l[list].as_array().into_iter().flatten() {
            if let Some(x) = num(&v["value"]) {
                *total.get_or_insert(0.0) += x;
            }
        }
    }
    total
}

pub const QUEUED_WORDS: &str = "a regular-session order (9:30 am-4:00 pm): queued for the 9:30 open, it does not trade before then";

fn read_preview(v: &Value, scrub: &Scrub, p: &mut Previewed) -> bool {
    if !v.get("orderValidationResult").is_some_and(Value::is_object) {
        return false;
    }
    add_preview_words(v, "rejects", &mut p.rejects, scrub);
    add_preview_words(v, "warns", &mut p.warns, scrub);
    for w in &mut p.warns {
        if w.to_ascii_lowercase().contains("market is closed") {
            *w = QUEUED_WORDS.into();
        }
    }
    add_preview_words(v, "reviews", &mut p.reviews, scrub);
    add_preview_words(v, "alerts", &mut p.alerts, scrub);
    add_preview_words(v, "accepts", &mut p.accepts, scrub);
    let bal = &v["orderStrategy"]["orderBalance"];
    p.order_value = num(&bal["orderValue"]).or_else(|| num(&v["orderStrategy"]["orderValue"]));
    p.projected_buying_power = num(&bal["projectedBuyingPower"]);
    p.projected_available_fund = num(&bal["projectedAvailableFund"]);
    let cf = &v["commissionAndFee"];
    p.commission = sum_values(&cf["commission"]["commissionLegs"], "commissionValues")
        .or_else(|| num(&bal["projectedCommission"]));
    p.fees = sum_values(&cf["fee"]["feeLegs"], "feeValues");
    p.rejects.is_empty()
}

fn id_from_location(loc: &str, hash: &str) -> Option<String> {
    let want = format!("{ACCOUNT_PATH}{hash}/{ORDERS}/");
    let at = loc.find(&want)?;
    let id = loc[at + want.len()..].split(['?', '/']).next()?;
    order_id_ok(id).then(|| id.to_string())
}

impl Door<'_> {
    fn ready(&self, now: DateTime<Utc>) -> Result<(Zeroizing<String>, Scrub), Problem> {
        bearer(self.root, now, chrono::Duration::seconds(60))
    }

    fn view_pace(&self) -> Result<(), Problem> {
        match self.lanes {
            Some(l) => l.take(self.lane, Instant::now()),
            None => Ok(()),
        }
    }

    pub fn room(&self) -> bool {
        self.lane != Lane::Ticket || self.lanes.is_none_or(|l| l.ticket_room(Instant::now()) > 0)
    }

    fn get_plain(&self, path_q: &str, auth: &str, scrub: &Scrub) -> Result<Value, Problem> {
        let req = Req {
            method: "GET",
            url: format!("{BASE}{path_q}"),
            authorization: auth.to_string(),
            form: None,
            json: None,
            trade: None,
        };
        let r = self
            .client
            .send(req)
            .map_err(|e| Problem::Failed(scrub.text(&e)))?;
        answer_json(r, scrub)
    }

    fn call(
        &self,
        method: &'static str,
        path_q: &str,
        json: Option<String>,
        auth: &str,
    ) -> Result<Resp, String> {
        if let Some(l) = self.lanes {
            l.take(self.lane, Instant::now()).map_err(|p| {
                let w = p.words();
                if w.contains("nothing more was sent") {
                    w
                } else {
                    format!("{w}; nothing more was sent")
                }
            })?;
        }
        let r = self.client.send_trade(Req {
            method,
            url: format!("{BASE}{path_q}"),
            authorization: auth.to_string(),
            form: None,
            json,
            trade: Some(Pass(())),
        })?;
        if r.status == 429
            && let Some(l) = self.lanes
        {
            l.cool(Instant::now(), Utc::now());
        }
        Ok(r)
    }

    pub fn accounts(&self, now: DateTime<Utc>) -> Result<Vec<Account>, Problem> {
        let (auth, scrub) = self.ready(now)?;
        self.view_pace()?;
        let v = self.get_plain(ACCOUNT_NUMBERS_PATH, &auth, &scrub)?;
        let mut out = vec![];
        for a in v.as_array().into_iter().flatten() {
            let (Some(n), Some(h)) = (a["accountNumber"].as_str(), a["hashValue"].as_str()) else {
                continue;
            };
            if !plain_hash(h) {
                continue;
            }
            out.push(Account {
                key: key_of(h),
                masked: mask(n),
                number: Zeroizing::new(n.to_string()),
                hash: Zeroizing::new(h.to_string()),
            });
        }
        Ok(out)
    }

    fn scrub_for(&self, mut s: Scrub, a: &Account) -> Scrub {
        s.add(&a.number);
        s.add(&a.hash);
        s
    }

    pub fn holdings(
        &self,
        a: &Account,
        now: DateTime<Utc>,
    ) -> Result<(Vec<Position>, AccountFacts), Problem> {
        let (auth, scrub) = self.ready(now)?;
        let scrub = self.scrub_for(scrub, a);
        self.view_pace()?;
        let v = self.get_plain(
            &format!("{ACCOUNT_PATH}{}?fields=positions", a.hash.as_str()),
            &auth,
            &scrub,
        )?;
        Ok((parse_positions(&v), account_facts(&v)))
    }

    fn list_with(
        &self,
        a: &Account,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
        auth: &str,
        scrub: &Scrub,
    ) -> Result<Vec<Order>, Problem> {
        let q = format!(
            "{ACCOUNT_PATH}{}/{ORDERS}?fromEnteredTime={}&toEnteredTime={}&maxResults={PAGE}",
            a.hash.as_str(),
            list_time(from),
            list_time(to)
        );
        let r = self
            .call("GET", &q, None, auth)
            .map_err(|e| Problem::Failed(scrub.text(&e)))?;
        let v = answer_json(r, scrub)?;
        Ok(v.as_array()
            .into_iter()
            .flatten()
            .filter_map(|o| parse_order(o, scrub))
            .collect())
    }

    fn pages(
        &self,
        a: &Account,
        mut left: Vec<Window>,
        now: DateTime<Utc>,
        auth: &str,
        scrub: &Scrub,
    ) -> Result<KeptOrders, Problem> {
        let mut orders: Vec<Order> = vec![];
        let mut reads = 0;
        let mut crowded = false;
        while reads < PAGES_MAX
            && let Some((f, t)) = left.pop()
        {
            reads += 1;
            let page = self.list_with(a, f, t, auth, scrub)?;
            let full = page.len() >= PAGE;
            for o in page {
                if !orders.iter().any(|x| x.id == o.id) {
                    orders.push(o);
                }
            }
            if full {
                if t - f < chrono::Duration::seconds(2) {
                    crowded = true;
                    continue;
                }
                let mid = f + (t - f) / 2;
                // The newest are read first: when the reads run out, the oldest stay unread.
                left.push((f, mid));
                left.push((mid, t));
            }
        }
        Ok(KeptOrders {
            orders,
            at: now,
            all_at: now,
            reads,
            left,
            crowded,
        })
    }

    pub fn orders_all(
        &self,
        a: &Account,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<(Vec<Order>, bool), Problem> {
        let k = self.orders_again(a, from, to, now, None)?;
        let cut = k.cut();
        Ok((k.orders, cut))
    }

    /// Every order from `from` on, asking again only for the last days, for what still works
    /// and for what no read has reached yet. Everything is read when that takes no more
    /// requests, and once a day.
    pub fn orders_again(
        &self,
        a: &Account,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
        now: DateTime<Utc>,
        was: Option<KeptOrders>,
    ) -> Result<KeptOrders, Problem> {
        let (auth, scrub) = self.ready(now)?;
        let scrub = self.scrub_for(scrub, a);
        let all = || self.pages(a, vec![(from, to)], now, &auth, &scrub);
        let Some(was) = was.filter(|w| now - w.all_at < KEPT_FOR) else {
            return all();
        };
        let since = was.at.min(now) - READ_AGAIN;
        let (mut ended, mut open) = (vec![], vec![]);
        for o in was.orders {
            match o.entered.as_deref().and_then(entered_at) {
                Some(t) if t < from || t >= since => {}
                Some(_) if o.ended() => ended.push(o),
                _ => open.push(o),
            }
        }
        if open.len() >= was.reads {
            return all();
        }
        let replaced = |o: &Order| o.parts.iter().filter(|p| p.replaced).count();
        let mut still = vec![];
        for was in &open {
            match self.one_with(a, &was.id, &auth, &scrub) {
                Ok(o)
                    if o.status != "REPLACED"
                        && replaced(&o) <= replaced(was)
                        && o.parts.len() >= was.parts.len() =>
                {
                    still.push(o);
                }
                Err(e) if held_by_pace(&e) => return Err(e),
                // What took its place can be anywhere in the list; and an order that cannot be
                // read alone, or comes without the orders tied to it, never stops the reading.
                _ => return all(),
            }
        }
        let mut left = was.left;
        left.retain(|(_, t)| *t > from);
        left.push((since.max(from), to));
        let mut k = self.pages(a, left, now, &auth, &scrub)?;
        for o in still.into_iter().chain(ended) {
            if !k.orders.iter().any(|x| x.id == o.id) {
                k.orders.push(o);
            }
        }
        Ok(KeptOrders {
            all_at: was.all_at,
            reads: was.reads,
            crowded: k.crowded || was.crowded,
            ..k
        })
    }

    fn one_with(&self, a: &Account, id: &str, auth: &str, scrub: &Scrub) -> Result<Order, Problem> {
        if !order_id_ok(id) {
            return Err(Problem::Failed("not an order id".into()));
        }
        let r = self
            .call(
                "GET",
                &format!("{ACCOUNT_PATH}{}/{ORDERS}/{id}", a.hash.as_str()),
                None,
                auth,
            )
            .map_err(|e| Problem::Failed(scrub.text(&e)))?;
        let v = answer_json(r, scrub)?;
        parse_order(&v, scrub)
            .ok_or_else(|| Problem::Failed("Schwab's answer was not an order".into()))
    }

    pub fn order(&self, a: &Account, id: &str, now: DateTime<Utc>) -> Result<Order, Problem> {
        let (auth, scrub) = self.ready(now)?;
        let scrub = self.scrub_for(scrub, a);
        self.one_with(a, id, &auth, &scrub)
    }

    fn step(&self, s: &Step) -> Result<i64, String> {
        self.journal
            .before(s)
            .map_err(|e| format!("the store could not take the step's row ({e}); nothing was sent"))
    }

    pub fn preview(
        &self,
        a: &Account,
        c: &Checked,
        session: &str,
        note_over: Option<i64>,
        confs: &Confirmations,
        now: DateTime<Utc>,
    ) -> Previewed {
        confs.end();
        let b = &c.built;
        let fraction = !b.quantity.is_whole();
        let mut p = Previewed {
            what: b.what.clone(),
            account: a.masked.clone(),
            terminal_value: c.value_cents.map(|v| v as f64 / 100.0),
            preview_only: fraction.then_some(FRACTION_SEND),
            fill_note: fraction.then_some(FILL_NOTE),
            ..Default::default()
        };
        let (auth, scrub) = match self.ready(now) {
            Ok(x) => x,
            Err(e) => {
                p.problem = Some(e.words());
                return p;
            }
        };
        let scrub = self.scrub_for(scrub, a);
        let step = Step {
            kind: "preview",
            account: a.masked.clone(),
            account_key: a.key.clone(),
            what: b.what.clone(),
            body: b.body.clone(),
            ..Default::default()
        };
        let row = match self.step(&step) {
            Ok(r) => r,
            Err(e) => {
                p.problem = Some(e);
                return p;
            }
        };
        let path = format!("{ACCOUNT_PATH}{}/{PREVIEW}", a.hash.as_str());
        let mut after = After::default();
        match self.call("POST", &path, Some(b.body.clone()), &auth) {
            Err(e) => {
                let w = scrub.text(&e);
                after.status = if not_sent(&e) { "not_sent" } else { "unclear" };
                after.words = w.clone();
                p.problem = Some(format!("no preview: {w}"));
            }
            Ok(r) => {
                p.http = Some(r.status);
                after.http = Some(r.status);
                let words: String = scrub.text(r.body.trim()).chars().take(WORDS_MAX).collect();
                if !(200..300).contains(&r.status) {
                    after.status = "refused";
                    after.words = words.clone();
                    p.problem = Some(format!("Schwab answered {}: {words}", r.status));
                } else {
                    match serde_json::from_str::<Value>(&r.body) {
                        Ok(v) if read_preview(&v, &scrub, &mut p) => {
                            let theirs = p.order_value.map(|ov| cents(ov.abs()));
                            let over = theirs.zip(note_over).filter(|(v, most)| {
                                // Only when the ticket's own value did not say it already.
                                b.opening()
                                    && v > most
                                    && c.value_cents.is_none_or(|ours| ours <= *most)
                            });
                            let apart = b.option.is_some()
                                && c.value_cents.zip(p.order_value).is_some_and(|(ours, ov)| {
                                    let theirs = cents(ov.abs());
                                    (theirs - ours).abs() as f64 > ours.max(1) as f64 * 0.10
                                });
                            if apart {
                                after.status = "refused";
                                after.words =
                                    "Schwab's value and the terminal's do not agree".into();
                                p.problem = Some(format!(
                                    "Schwab values it at {}, the terminal at {} (price x 100 x contracts): they do not agree, so it cannot be confirmed",
                                    dollars(cents(p.order_value.unwrap_or(0.0).abs())),
                                    dollars(c.value_cents.unwrap_or(0))
                                ));
                            } else {
                                after.status = "ok";
                                after.words = "previewed".into();
                                if !fraction {
                                    p.confirm = Some(confs.mint(session, a, b));
                                }
                            }
                            if let Some((v, most)) = over {
                                p.value_note = Some(format!(
                                    "Schwab values it at {}, over {} an order (Limits page).",
                                    dollars(v),
                                    dollars(most)
                                ));
                            } else if p.order_value.is_none() {
                                p.value_note = Some(format!(
                                    "Schwab gave no value: the terminal's {} is used",
                                    if b.option.is_some() {
                                        "price × 100 × contracts"
                                    } else {
                                        "price × shares"
                                    }
                                ));
                            }
                        }
                        Ok(v) if v.get("orderValidationResult").is_some_and(Value::is_object) => {
                            after.status = "refused";
                            after.words = p.rejects.join("; ");
                            p.problem = Some(
                                "Schwab would refuse this order, so it cannot be sent. Schwab's reason:"
                                    .into(),
                            );
                        }
                        _ => {
                            after.status = "unclear";
                            after.words = "the preview's answer could not be read".into();
                            p.problem = Some("Schwab's preview answer could not be read, so it cannot be confirmed".into());
                        }
                    }
                }
            }
        }
        if let Err(e) = self.journal.after(row, &after) {
            confs.end();
            p.confirm = None;
            p.problem = Some(format!(
                "the store could not take the preview's answer ({e}): Preview again"
            ));
        }
        p
    }

    pub fn place(&self, live: Live, known: &[String], now: DateTime<Utc>) -> Placed {
        let Live {
            account: a,
            built: b,
            made,
            ..
        } = live;
        let mut out = Placed {
            what: b.what.clone(),
            account: a.masked.clone(),
            ..Default::default()
        };
        if !b.quantity.is_whole() {
            out.status = "not_sent";
            out.words = FRACTION_SEND.into();
            return out;
        }
        let ran_out = |out: &mut Placed| {
            out.status = "not_sent";
            out.ran_out_at = Some(made.ends().to_rfc3339());
            out.words = "the 60 seconds after the Preview ran out before the send began (an earlier step or the reads took the rest): nothing was sent. Preview again.".into();
        };
        if made.over(Instant::now(), now) {
            ran_out(&mut out);
            return out;
        }
        let (auth, scrub) = match self.ready(now) {
            Ok(x) => x,
            Err(e) => {
                out.status = "not_sent";
                out.words = e.words();
                return out;
            }
        };
        let scrub = self.scrub_for(scrub, &a);
        let path = format!("{ACCOUNT_PATH}{}/{ORDERS}", a.hash.as_str());
        if let Err(e) = gate("POST", &format!("{BASE}{path}")) {
            out.status = "not_sent";
            out.words = e;
            return out;
        }
        match self.journal.twin(&a.key, &b.body) {
            Ok(None) => {}
            Ok(Some(when)) => {
                out.status = "not_sent";
                out.words = format!(
                    "this same order was sent {when}. Look at Working orders here and in Schwab's own app before you send it again. Nothing was sent now."
                );
                return out;
            }
            Err(e) => {
                out.status = "not_sent";
                out.words = format!(
                    "the store could not say whether this order was just sent ({e}); nothing was sent"
                );
                return out;
            }
        }
        if made.over(Instant::now(), now.max(Utc::now())) {
            ran_out(&mut out);
            return out;
        }
        let row = match self.step(&Step {
            kind: "place",
            account: a.masked.clone(),
            account_key: a.key.clone(),
            what: b.what.clone(),
            body: b.body.clone(),
            order_id: None,
            known: known.to_vec(),
            watcher: false,
        }) {
            Ok(r) => r,
            Err(e) => {
                out.status = "not_sent";
                out.words = e;
                return out;
            }
        };
        out.row = Some(row);
        let sent_at = Utc::now();
        let mut after = After::default();
        match self.call("POST", &path, Some(b.body.clone()), &auth) {
            Err(e) if not_sent(&e) => {
                out.status = "not_sent";
                out.words = scrub.text(&e);
            }
            Err(e) => {
                out.status = "unclear";
                out.words = scrub.text(&e);
            }
            Ok(r) => {
                out.http = Some(r.status);
                let words: String = scrub.text(r.body.trim()).chars().take(WORDS_MAX).collect();
                if (200..300).contains(&r.status) {
                    match r
                        .location
                        .as_deref()
                        .and_then(|l| id_from_location(l, &a.hash))
                    {
                        Some(id) => {
                            out.status = "placed";
                            out.order_id = Some(id);
                            out.words = "Schwab took the order".into();
                        }
                        None => {
                            out.status = "unclear";
                            out.words =
                                format!("Schwab answered {} without the new order's id", r.status);
                        }
                    }
                } else if r.status == 401 {
                    out.status = "unclear";
                    out.words = format!(
                        "Schwab answered 401 (its sign-in was not taken, perhaps as the token was renewed): {words}"
                    );
                } else if (400..500).contains(&r.status) {
                    out.status = "refused";
                    out.words = format!("Schwab answered {}: {words}", r.status);
                } else {
                    out.status = "unclear";
                    out.words = format!("Schwab answered {}: {words}", r.status);
                }
            }
        }
        let (auth, scrub) = match self.ready(Utc::now().max(now)) {
            Ok((t, s)) => (t, self.scrub_for(s, &a)),
            Err(_) => (auth, scrub),
        };
        let mut looked = None;
        if out.status == "refused" {
            let mut got = self.look_for(&a, &b, sent_at, known, &auth, &scrub, false);
            if got.as_ref().is_ok_and(Vec::is_empty) {
                std::thread::sleep(LOOK_AGAIN);
                got = self.look_for(&a, &b, sent_at, known, &auth, &scrub, false);
            }
            if got.as_ref().is_ok_and(Vec::is_empty) {
                out.words = format!(
                    "Schwab refused it ({}). The account's orders were read twice after it, {} s apart: no order like it.",
                    out.words,
                    LOOK_AGAIN.as_secs()
                );
            } else {
                out.status = "unclear";
            }
            looked = Some(got);
        }
        after.status = match out.status {
            "placed" => "ok",
            s => s,
        };
        after.http = out.http;
        after.order_id = out.order_id.clone();
        after.words = out.words.clone();
        if let Err(e) = self.journal.after(row, &after) {
            out.journal_failed = Some(format!(
                "the store could not take this send's answer ({e}): its row stays unclear until the order is read back"
            ));
        }
        match out.status {
            "placed" => {
                let id = out.order_id.clone().unwrap_or_default();
                out.read = self.read_back(&a, &id, &b.what, &auth, &scrub);
            }
            "unclear" => {
                let got = looked
                    .unwrap_or_else(|| self.look_for(&a, &b, sent_at, known, &auth, &scrub, false));
                out.words = format!(
                    "answer not clear: check before you try again. {} {}",
                    out.words,
                    possibly(&got)
                );
                out.found = got.unwrap_or_default();
            }
            _ => {}
        }
        out
    }

    fn read_back(
        &self,
        a: &Account,
        id: &str,
        what: &str,
        auth: &str,
        scrub: &Scrub,
    ) -> Option<Order> {
        let row = self
            .journal
            .before(&Step {
                kind: "read",
                account: a.masked.clone(),
                account_key: a.key.clone(),
                what: what.to_string(),
                order_id: Some(id.to_string()),
                ..Default::default()
            })
            .ok()?;
        let got = self.one_with(a, id, auth, scrub);
        let after = match &got {
            Ok(o) => After {
                status: "ok",
                order_id: Some(o.id.clone()),
                state: Some(o.status.clone()),
                words: o.words.clone().unwrap_or_default(),
                ..Default::default()
            },
            Err(e) => After {
                status: "unclear",
                order_id: Some(id.to_string()),
                words: e.words(),
                ..Default::default()
            },
        };
        let _ = self.journal.after(row, &after);
        got.ok()
    }

    #[allow(clippy::too_many_arguments)]
    fn look_for(
        &self,
        a: &Account,
        b: &Built,
        sent_at: DateTime<Utc>,
        known: &[String],
        auth: &str,
        scrub: &Scrub,
        watcher: bool,
    ) -> Result<Vec<Order>, String> {
        let from = sent_at - LOOK_BACK;
        let to = Utc::now() + chrono::Duration::minutes(1);
        let row = self.journal.before(&Step {
            kind: "read",
            account: a.masked.clone(),
            account_key: a.key.clone(),
            what: b.what.clone(),
            watcher,
            ..Default::default()
        })?;
        let taken = self.journal.taken(&a.key);
        let got = self.list_with(a, from, to, auth, scrub);
        let found: Vec<Order> = got
            .as_ref()
            .map(|l| {
                l.iter()
                    .filter(|o| {
                        matches(o, b)
                            && !known.contains(&o.id)
                            && !taken.contains(&o.id)
                            && o.entered
                                .as_deref()
                                .and_then(entered_at)
                                .is_some_and(|t| t >= sent_at - SKEW)
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        let _ = self.journal.after(
            row,
            &After {
                status: if got.is_ok() { "ok" } else { "unclear" },
                order_id: found.first().map(|o| o.id.clone()),
                state: found.first().map(|o| o.status.clone()),
                words: match &got {
                    Ok(_) => format!("{} possibly it", found.len()),
                    Err(e) => e.words(),
                },
                ..Default::default()
            },
        );
        got.map(|_| found).map_err(|e| e.words())
    }

    pub fn settle(
        &self,
        a: &Account,
        b: &Built,
        sent_at: DateTime<Utc>,
        known: &[String],
        now: DateTime<Utc>,
    ) -> Result<Vec<Order>, Problem> {
        let (auth, scrub) = self.ready(now)?;
        let scrub = self.scrub_for(scrub, a);
        let watcher = !matches!(self.lane, Lane::Ticket | Lane::Exit);
        self.look_for(a, b, sent_at, known, &auth, &scrub, watcher)
            .map_err(Problem::Failed)
    }

    pub fn ask_cancel(
        &self,
        a: &Account,
        id: &str,
        session: &str,
        confs: &Confirmations,
        now: DateTime<Utc>,
    ) -> Result<(String, Order), String> {
        confs.end_cancel();
        let o = self.order(a, id, now).map_err(|p| p.words())?;
        if is_final(&o.status) || !o.cancelable {
            return Err(format!(
                "Schwab shows order {id} as {}{}: nothing to cancel",
                o.status,
                if o.cancelable { "" } else { ", not cancelable" }
            ));
        }
        let cid = new_id();
        let out = cid.to_string();
        *confs.cancel.lock().expect("confirmations") = Some(PendingCancel {
            id: cid,
            session: Zeroizing::new(session.to_string()),
            account: a.clone(),
            order: o.clone(),
            made: Made::now(),
        });
        Ok((out, o))
    }

    pub fn cancel(&self, live: LiveCancel, now: DateTime<Utc>) -> Cancelled {
        let LiveCancel {
            account: a,
            order: o,
        } = live;
        let what = format!(
            "cancel {} {} {} ({})",
            o.instruction.replace('_', " "),
            trim_num(o.quantity),
            o.symbol.split_whitespace().collect::<Vec<_>>().join(" "),
            o.id
        );
        let mut out = Cancelled {
            order_id: o.id.clone(),
            what: what.clone(),
            account: a.masked.clone(),
            ..Default::default()
        };
        let (auth, scrub) = match self.ready(now) {
            Ok(x) => x,
            Err(e) => {
                out.status = "not_sent";
                out.words = e.words();
                return out;
            }
        };
        let scrub = self.scrub_for(scrub, &a);
        let row = match self.step(&Step {
            kind: "cancel",
            account: a.masked.clone(),
            account_key: a.key.clone(),
            what: what.clone(),
            order_id: Some(o.id.clone()),
            ..Default::default()
        }) {
            Ok(r) => r,
            Err(e) => {
                out.status = "not_sent";
                out.words = e;
                return out;
            }
        };
        let path = format!("{ACCOUNT_PATH}{}/{ORDERS}/{}", a.hash.as_str(), o.id);
        match self.call("DELETE", &path, None, &auth) {
            Err(e) if not_sent(&e) => {
                out.status = "not_sent";
                out.words = scrub.text(&e);
            }
            Err(e) => {
                out.status = "unclear";
                out.words = scrub.text(&e);
            }
            Ok(r) => {
                out.http = Some(r.status);
                let words: String = scrub.text(r.body.trim()).chars().take(WORDS_MAX).collect();
                if (200..300).contains(&r.status) {
                    out.status = "taken";
                    out.words = "Schwab took the cancel".into();
                } else if (400..500).contains(&r.status) && r.status != 401 {
                    out.status = "refused";
                    out.words = format!("Schwab answered {}: {words}", r.status);
                } else {
                    out.status = "unclear";
                    out.words = format!("Schwab answered {}: {words}", r.status);
                }
            }
        }
        if let Err(e) = self.journal.after(
            row,
            &After {
                status: if out.status == "taken" {
                    "ok"
                } else {
                    out.status
                },
                http: out.http,
                order_id: Some(o.id.clone()),
                words: out.words.clone(),
                ..Default::default()
            },
        ) {
            out.journal_failed = Some(format!(
                "the store could not take this cancel's answer ({e}): its row stays unclear"
            ));
        }
        let (auth, scrub) = match self.ready(Utc::now().max(now)) {
            Ok((t, s)) => (t, self.scrub_for(s, &a)),
            Err(_) => (auth, scrub),
        };
        out.read = self.read_back(&a, &o.id, &what, &auth, &scrub);
        if out.status == "taken" {
            match out.read.as_ref().map(|r| r.status.as_str()) {
                Some("CANCELED") => {
                    out.status = "cancelled";
                    out.words = "Cancelled: read back CANCELED".into();
                    if let Some(f) = out.read.as_ref().and_then(filled_words) {
                        out.words += &format!(", with {f}");
                    }
                }
                Some(s) => {
                    out.words = format!(
                        "Schwab took the cancel; read back {s}: not cancelled yet. Watch Working and Today's orders."
                    );
                }
                None => {
                    out.words = "Schwab took the cancel; not read back yet: not known to be cancelled. Watch Working and Today's orders.".into();
                }
            }
        }
        if out.status == "unclear" {
            out.words = format!(
                "answer not clear: check before you try again. {} Read back: {}.",
                out.words,
                out.read
                    .as_ref()
                    .map_or("not read".into(), |r| r.status.clone())
            );
        }
        out
    }
}

pub fn possibly(got: &Result<Vec<Order>, String>) -> String {
    match got {
        Err(e) => format!("The account's orders could not be read ({e})."),
        Ok(f) => match f.as_slice() {
            [] => {
                "No order like it entered after the send began is among the account's orders yet."
                    .to_string()
            }
            [o] => format!(
                "Possibly this one: order {} ({}), the same order entered after the send began.",
                o.id, o.status
            ),
            l => format!(
                "{} orders like it were entered after the send began: possibly one of them.",
                l.len()
            ),
        },
    }
}

pub fn matches(o: &Order, b: &Built) -> bool {
    let price_ok = match (b.price, o.price) {
        (Some(u), Some(p)) => (p - u as f64 / 10_000.0).abs() < 1e-6,
        (None, _) => o.order_type == "MARKET",
        _ => false,
    };
    bare(&o.symbol) == bare(&b.symbol)
        && o.instruction == b.instruction
        && b.quantity
            .as_whole()
            .is_some_and(|n| (o.quantity - n as f64).abs() < 1e-9)
        && o.order_type
            == if b.kind == Kind::Market {
                "MARKET"
            } else {
                "LIMIT"
            }
        && price_ok
        && o.duration
            == if b.duration == Tif::Day {
                "DAY"
            } else {
                "GOOD_TILL_CANCEL"
            }
}

fn answer_json(r: Resp, scrub: &Scrub) -> Result<Value, Problem> {
    if !(200..300).contains(&r.status) {
        let words: String = scrub.text(r.body.trim()).chars().take(WORDS_MAX).collect();
        return Err(Problem::Refused {
            status: r.status,
            words,
        });
    }
    serde_json::from_str(&r.body)
        .map_err(|_| Problem::Failed("Schwab's answer was not JSON".into()))
}

pub fn pick<'a>(list: &'a [Account], key: &str) -> Option<&'a Account> {
    list.iter().find(|a| a.key == key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::Fake;
    use crate::{auth, keep};
    use std::sync::Arc;

    const HASH: &str = "HASHVALUE0123456789ABCDEF0123456789ABCDEF";
    const NUMBER: &str = "11112222";

    #[derive(Default)]
    struct Mem {
        rows: Mutex<Vec<(Step, Option<After>)>>,
        broken: Mutex<bool>,
        deaf: Mutex<bool>,
    }

    impl Journal for Mem {
        fn before(&self, s: &Step) -> Result<i64, String> {
            if *self.broken.lock().unwrap() {
                return Err("full disk".into());
            }
            let mut r = self.rows.lock().unwrap();
            r.push((s.clone(), None));
            Ok(r.len() as i64 - 1)
        }
        fn after(&self, id: i64, a: &After) -> Result<(), String> {
            if *self.deaf.lock().unwrap() {
                return Err("disk full".into());
            }
            self.rows.lock().unwrap()[id as usize].1 = Some(a.clone());
            Ok(())
        }
        fn twin(&self, key: &str, body: &str) -> Result<Option<String>, String> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .iter()
                .any(|(s, a)| {
                    s.kind == "place"
                        && s.account_key == key
                        && s.body == body
                        && a.as_ref().is_none_or(|a| a.status != "not_sent")
                })
                .then(|| "a moment ago".to_string()))
        }
        fn taken(&self, key: &str) -> Vec<String> {
            self.rows
                .lock()
                .unwrap()
                .iter()
                .filter(|(s, _)| s.kind == "place" && s.account_key == key)
                .filter_map(|(_, a)| a.as_ref().and_then(|a| a.order_id.clone()))
                .collect()
        }
    }

    impl Mem {
        fn text(&self) -> String {
            format!("{:?}", self.rows.lock().unwrap())
        }
    }

    fn base(p: &str) -> String {
        format!("{ACCOUNT_PATH}{HASH}{p}")
    }

    const PREVIEW_OK: &str = r#"{"orderId":0,"orderStrategy":{"accountNumber":"11112222","orderBalance":{"orderValue":400.0,"projectedBuyingPower":9600.0,"projectedAvailableFund":9600.0,"projectedCommission":0.0}},"orderValidationResult":{"warns":[{"validationRuleName":"w","message":"The market is closed; it will be placed for the next session"}],"rejects":[]},"commissionAndFee":{"commission":{"commissionLegs":[{"commissionValues":[{"value":0.0,"type":"COMMISSION"}]}]},"fee":{"feeLegs":[{"feeValues":[{"value":0.02,"type":"SEC_FEE"}]}]}}}"#;
    const ORDER_WORKING: &str = r#"{"orderId":987654321,"status":"WORKING","accountNumber":11112222,"enteredTime":"2026-11-30T15:00:00+0000","orderType":"LIMIT","price":400.0,"duration":"DAY","session":"NORMAL","quantity":1.0,"filledQuantity":0.0,"remainingQuantity":1.0,"cancelable":true,"orderLegCollection":[{"instruction":"BUY","quantity":1.0,"instrument":{"symbol":"SPY","assetType":"EQUITY"}}]}"#;

    struct World {
        _d: tempfile::TempDir,
        fake: Arc<Fake>,
        client: Client,
        mem: Mem,
        root: std::path::PathBuf,
    }

    fn world() -> World {
        let d = tempfile::tempdir().unwrap();
        keep::save_app(d.path(), "CLIENT-ID-0001", "CLIENT-SECRET-0001").unwrap();
        let fake = Arc::new(Fake::full());
        let client = Client::with(fake.clone());
        auth::sign_in(
            d.path(),
            &client,
            "CODE-1",
            "https://127.0.0.1",
            &[],
            Utc::now(),
        )
        .unwrap();
        fake.answer_to("POST", &base(&format!("/{PREVIEW}")), 200, PREVIEW_OK, None);
        fake.answer_to(
            "POST",
            &base(&format!("/{ORDERS}")),
            201,
            "",
            Some(&format!("{BASE}{}", base(&format!("/{ORDERS}/987654321")))),
        );
        fake.answer_to(
            "GET",
            &base(&format!("/{ORDERS}/987654321")),
            200,
            ORDER_WORKING,
            None,
        );
        fake.answer_to(
            "GET",
            &base(&format!("/{ORDERS}")),
            200,
            &format!("[{ORDER_WORKING}]"),
            None,
        );
        fake.answer_to(
            "DELETE",
            &base(&format!("/{ORDERS}/987654321")),
            200,
            "",
            None,
        );
        let root = d.path().to_path_buf();
        World {
            _d: d,
            fake,
            client,
            mem: Mem::default(),
            root,
        }
    }

    impl World {
        fn door(&self) -> Door<'_> {
            Door {
                root: &self.root,
                client: &self.client,
                journal: &self.mem,
                lanes: None,
                lane: Lane::Ticket,
            }
        }
        fn account(&self) -> Account {
            let list = self.door().accounts(Utc::now()).unwrap();
            assert_eq!(list.len(), 2);
            list[0].clone()
        }
        fn posts(&self, part: &str) -> usize {
            self.fake.count_of("POST", part)
        }
    }

    fn ticket() -> Ticket {
        Ticket {
            symbol: "SPY".into(),
            option: false,
            side: Side::Buy,
            quantity: Quantity::Whole(1),
            order_type: Kind::Limit,
            limit: Some("400".into()),
            duration: Tif::Day,
        }
    }

    fn facts() -> Facts {
        Facts {
            bid: Some(600.0),
            ask: Some(600.1),
            quote_age: Some(1),
            realtime: Some(true),
            regular: true,
            ..Default::default()
        }
    }

    fn checked(t: &Ticket) -> Checked {
        check(t, &facts(), false).unwrap()
    }

    #[test]
    fn the_ticket_s_gate_lets_through_its_five_addresses_and_nothing_else() {
        for (m, u) in tests_addresses() {
            assert!(gate(m, &u).is_ok(), "{m} {u}");
        }
        let a = format!("{BASE}{ACCOUNT_PATH}HASH1");
        for (m, u) in [
            ("PUT", format!("{a}/{ORDERS}/123")),
            ("PATCH", format!("{a}/{ORDERS}/123")),
            ("GET", format!("{a}/{PREVIEW}")),
            ("DELETE", format!("{a}/{ORDERS}")),
            ("POST", format!("{a}/{ORDERS}/123")),
            ("POST", format!("{a}/{ORDERS}?x=1")),
            ("POST", format!("{a}/{PREVIEW}?x=1")),
            ("GET", format!("{a}/{ORDERS}")),
            ("DELETE", format!("{a}/{ORDERS}/12a")),
            ("DELETE", format!("{a}/{ORDERS}/123/x")),
            (
                "POST",
                format!("{BASE}{ACCOUNT_PATH}accountNumbers/{ORDERS}"),
            ),
            ("POST", format!("{BASE}{ACCOUNT_PATH}HA%53H/{ORDERS}")),
            ("POST", format!("{BASE}{ACCOUNT_PATH}../{ORDERS}")),
            ("POST", format!("{BASE}/trader/v1/{ORDERS}")),
            (
                "POST",
                format!("https://evil.example{ACCOUNT_PATH}H/{ORDERS}"),
            ),
            ("POST", format!("{BASE}:444{ACCOUNT_PATH}H/{ORDERS}")),
            ("POST", format!("{a}/{ORDERS}#x")),
            ("GET", format!("{BASE}{ACCOUNT_PATH}HASH1")),
            ("POST", crate::TOKEN_PATH.to_string()),
        ] {
            assert!(gate(m, &u).is_err(), "{m} {u}");
        }
    }

    #[test]
    fn each_kind_the_ticket_builds_is_schwabs_shape() {
        let b = build(&ticket()).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&b.body).unwrap(),
            json!({"orderType":"LIMIT","session":"NORMAL","price":"400.00","duration":"DAY","orderStrategyType":"SINGLE","orderLegCollection":[{"instruction":"BUY","quantity":1,"instrument":{"symbol":"SPY","assetType":"EQUITY"}}]})
        );
        let mut t = ticket();
        t.side = Side::Sell;
        t.order_type = Kind::Market;
        t.limit = None;
        t.duration = Tif::Gtc;
        let b = build(&t).unwrap();
        let v: Value = serde_json::from_str(&b.body).unwrap();
        assert_eq!(v["orderType"], "MARKET");
        assert_eq!(v["duration"], "GOOD_TILL_CANCEL");
        assert!(v.get("price").is_none());
        assert_eq!(v["orderLegCollection"][0]["instruction"], "SELL");
        let o = Ticket {
            symbol: "SPY261218C00600000".into(),
            option: true,
            side: Side::Buy,
            quantity: Quantity::Whole(2),
            order_type: Kind::Limit,
            limit: Some("6.45".into()),
            duration: Tif::Day,
        };
        let b = build(&o).unwrap();
        let v: Value = serde_json::from_str(&b.body).unwrap();
        assert_eq!(v["complexOrderStrategyType"], "NONE");
        assert_eq!(v["orderLegCollection"][0]["instruction"], "BUY_TO_OPEN");
        assert_eq!(
            v["orderLegCollection"][0]["instrument"]["symbol"],
            "SPY   261218C00600000"
        );
        assert_eq!(
            v["orderLegCollection"][0]["instrument"]["assetType"],
            "OPTION"
        );
        assert!(
            b.what
                .contains("SPY 2026-12-18 600 CALL (1 contract = 100 shares)"),
            "{}",
            b.what
        );
        assert_eq!(ticket_of_body(&b.body), Some(b.clone()));
        let plain = build(&ticket()).unwrap();
        assert_eq!(ticket_of_body(&plain.body), Some(plain));
        let mut s = o.clone();
        s.side = Side::Sell;
        s.duration = Tif::Gtc;
        let v: Value = serde_json::from_str(&build(&s).unwrap().body).unwrap();
        assert_eq!(v["orderLegCollection"][0]["instruction"], "SELL_TO_CLOSE");
        let mut m = o.clone();
        m.order_type = Kind::Market;
        m.limit = None;
        assert!(build(&m).is_err());
        assert_eq!(price_units("0.0525").unwrap(), 525);
        assert_eq!(price_text(525), "0.0525");
        assert_eq!(price_text(price_units("12.3").unwrap()), "12.30");
        for bad in ["1.234", "abc", "0", "", "-1", "1e3", "12345678"] {
            assert!(price_units(bad).is_err(), "{bad}");
        }
        assert_eq!(osi("SPY   261218P00012500").unwrap().strike(), 12.5);
        assert!(osi("SPY").is_none());
    }

    #[test]
    fn what_is_not_built_is_refused_at_the_door() {
        let mut t = ticket();
        t.side = Side::Sell;
        t.quantity = Quantity::Whole(5);
        let mut f = facts();
        f.long = 6.0;
        f.working_sell = 2.0;
        assert!(matches!(check(&t, &f, true), Err(Stop::Refused(w)) if w.contains("at most 4")));
        f.working_sell = 1.0;
        assert!(check(&t, &f, true).is_ok());
        assert!(check(&t, &facts(), true).is_err());
        let o = Ticket {
            symbol: "SPY   261218C00600000".into(),
            option: true,
            side: Side::Sell,
            quantity: Quantity::Whole(1),
            order_type: Kind::Limit,
            limit: Some("1".into()),
            duration: Tif::Day,
        };
        assert!(
            matches!(check(&o, &facts(), true), Err(Stop::Refused(w)) if w.contains("writing an option"))
        );
        let mut f = facts();
        f.short = 3.0;
        assert!(check(&ticket(), &f, true).is_err());
        let mut m = ticket();
        m.order_type = Kind::Market;
        m.limit = None;
        let mut f = facts();
        f.regular = false;
        assert!(check(&m, &f, true).is_err());
        let mut f = facts();
        f.ask = None;
        assert!(check(&m, &f, true).is_err());
        m.quantity = Quantity::Whole(1);
        let mut f = facts();
        f.ask = Some(400.0);
        assert!(check(&m, &f, false).is_ok());
    }

    #[test]
    fn the_limits_warn_on_buys_and_ask_before_a_limit_far_through_the_market() {
        let mut f = facts();
        f.ask = Some(100.0);
        f.bid = Some(99.9);
        let mut t = ticket();
        t.limit = Some("106".into());
        assert!(
            matches!(check(&t, &f, false), Err(Stop::AskSure(w)) if w.contains("above what sellers ask"))
        );
        assert_eq!(check(&t, &f, true).unwrap().over, None);
        t.quantity = Quantity::Whole(5);
        assert_eq!(
            check(&t, &f, true).unwrap().over.as_deref(),
            Some("Limits page: about $530.00 is over $500.00 an order.")
        );
        let o = Ticket {
            symbol: "SPY   261218C00600000".into(),
            option: true,
            side: Side::Buy,
            quantity: Quantity::Whole(1),
            order_type: Kind::Limit,
            limit: Some("5.01".into()),
            duration: Tif::Day,
        };
        let mut f = facts();
        f.ask = Some(5.0);
        f.bid = Some(4.9);
        assert_eq!(
            check(&o, &f, true).unwrap().over.as_deref(),
            Some("Limits page: about $501.00 is over $500.00 an order.")
        );
        let mut s = ticket();
        s.side = Side::Sell;
        s.quantity = Quantity::Whole(10);
        s.limit = Some("590".into());
        let mut f = facts();
        f.long = 10.0;
        f.today = 50;
        let c = check(&s, &f, true).unwrap();
        assert_eq!((c.over, c.notes), (None, vec![]));
        s.limit = Some("500".into());
        assert!(
            matches!(check(&s, &f, false), Err(Stop::AskSure(w)) if w.contains("below what buyers bid"))
        );
        let mut f = facts();
        f.ask = None;
        assert!(matches!(check(&ticket(), &f, false), Err(Stop::AskSure(_))));
    }

    #[test]
    fn an_option_s_value_is_worked_out_here_too_and_one_schwab_does_not_agree_with_is_not_confirmable()
     {
        let w = world();
        let a = w.account();
        let confs = Confirmations::default();
        let mut f = facts();
        f.bid = Some(3.9);
        f.ask = Some(4.1);
        let opt = |limit: &str| Ticket {
            symbol: "SPY   261218C00600000".into(),
            option: true,
            side: Side::Buy,
            quantity: Quantity::Whole(1),
            order_type: Kind::Limit,
            limit: Some(limit.into()),
            duration: Tif::Day,
        };
        let c = check(&opt("4"), &f, true).unwrap();
        assert_eq!(c.value_cents, Some(40_000));
        let p = w.door().preview(&a, &c, "S1", None, &confs, Utc::now());
        assert_eq!(p.terminal_value, Some(400.0));
        assert!(p.confirm.is_some(), "{:?}", p.problem);
        let c = check(&opt("0.04"), &f, true).unwrap();
        let p = w.door().preview(&a, &c, "S1", None, &confs, Utc::now());
        assert!(p.confirm.is_none());
        assert!(
            p.problem.as_deref().unwrap().contains("do not agree"),
            "{:?}",
            p.problem
        );
        assert!(confs.live_for(Instant::now()).is_none());
        assert!(p.value_note.is_none());
        w.fake.answer_to(
            "POST",
            &base(&format!("/{PREVIEW}")),
            200,
            r#"{"orderStrategy":{"orderBalance":{}},"orderValidationResult":{"rejects":[]}}"#,
            None,
        );
        let c = check(&opt("4"), &f, true).unwrap();
        let p = w.door().preview(&a, &c, "S1", None, &confs, Utc::now());
        assert!(p.confirm.is_some(), "{:?}", p.problem);
        assert_eq!(p.order_value, None);
        assert_eq!(p.terminal_value, Some(400.0));
        assert!(
            p.value_note
                .as_deref()
                .unwrap()
                .starts_with("Schwab gave no value"),
            "{:?}",
            p.value_note
        );
    }

    #[test]
    fn an_old_delayed_or_timeless_quote_is_said_and_stops_no_order() {
        let mut m = ticket();
        m.order_type = Kind::Market;
        m.limit = None;
        let facts = || {
            let mut f = facts();
            f.limits.per_order_cents = 1_000_000;
            f
        };
        let mut sale = m.clone();
        sale.side = Side::Sell;
        let fresh = check(&m, &facts(), true).unwrap();
        assert!(fresh.notes[0].ends_with("(ask) at Schwab now."));
        for (age, rt, said) in [
            (Some(31), Some(true), "31 seconds old"),
            (None, Some(true), "no time"),
            (Some(1), Some(false), "delayed"),
            (Some(1), None, "not said to be real-time"),
        ] {
            let mut f = facts();
            f.long = 10.0;
            f.quote_age = age;
            f.realtime = rt;
            for t in [&m, &sale, &ticket()] {
                let c = check(t, &f, true).unwrap();
                assert!(
                    c.notes.iter().any(|n| n.contains(said)),
                    "{said}: {:?}",
                    c.notes
                );
            }
        }
        assert!(check(&ticket(), &facts(), true).unwrap().notes.is_empty());
    }

    #[test]
    fn an_expired_contract_and_an_adjusted_option_are_refused_before_schwab_s_preview() {
        let mut f = facts();
        f.date = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        f.bid = Some(6.4);
        f.ask = Some(6.5);
        let opt = |s: &str| Ticket {
            symbol: s.into(),
            option: true,
            side: Side::Buy,
            quantity: Quantity::Whole(1),
            order_type: Kind::Limit,
            limit: Some("1".into()),
            duration: Tif::Day,
        };
        assert!(
            matches!(check(&opt("SPY   261128C00600000"), &f, true), Err(Stop::Refused(w)) if w.contains("expired on 2026-11-28"))
        );
        assert!(
            matches!(check(&opt("SPY1  261218C00600000"), &f, true), Err(Stop::Refused(w)) if w.contains("adjusted option"))
        );
        assert!(check(&opt("SPY   261201C00600000"), &f, true).is_ok());
        assert!(check(&opt("SPY   261218C00600000"), &f, true).is_ok());
    }

    #[test]
    fn limits_not_known_refuse_a_buy_and_only_ask_before_a_sale() {
        let mut f = facts();
        f.long = 10.0;
        f.limits_problem = Some("your Schwab limits could not be read".into());
        let mut small = ticket();
        small.limit = Some("1".into());
        assert!(
            matches!(check(&small, &f, true), Err(Stop::Refused(w)) if w.contains("could not be read"))
        );
        let mut sell = ticket();
        sell.side = Side::Sell;
        sell.quantity = Quantity::Whole(10);
        sell.limit = Some("1".into());
        assert!(
            matches!(check(&sell, &f, false), Err(Stop::AskSure(w)) if w.contains("not stopped by your limits"))
        );
        let c = check(&sell, &f, true).unwrap();
        assert!(
            c.notes
                .iter()
                .any(|n| n.contains("not checked against your limits"))
        );
    }

    #[test]
    fn a_zero_or_missing_bid_or_ask_is_no_quote() {
        let mut sell = ticket();
        sell.side = Side::Sell;
        sell.limit = Some("1".into());
        for (bid, ask) in [
            (Some(0.0), Some(600.1)),
            (Some(600.0), Some(0.0)),
            (None, Some(600.1)),
            (Some(600.0), None),
            (Some(-1.0), Some(600.1)),
        ] {
            let mut f = facts();
            f.long = 10.0;
            f.bid = bid;
            f.ask = ask;
            for t in [ticket(), sell.clone()] {
                match check(&t, &f, false) {
                    Err(Stop::AskSure(w)) => {
                        assert!(w.contains("cannot check your limit"), "{w}");
                        assert!(!w.contains("two-sided"), "{w}");
                    }
                    other => panic!("{bid:?} {ask:?} {t:?}: {other:?}"),
                }
                let c = check(&t, &f, true).unwrap();
                assert!(
                    c.notes
                        .iter()
                        .any(|n| n.contains("not checked against the market")),
                    "{:?}",
                    c.notes
                );
            }
            for side in [Side::Buy, Side::Sell] {
                let mut m = ticket();
                m.side = side;
                m.order_type = Kind::Market;
                m.limit = None;
                f.limits.per_order_cents = 1_000_000;
                let c = check(&m, &f, true);
                if side == Side::Buy && !ask.is_some_and(|a| a > 0.0) {
                    assert!(
                        matches!(c, Err(Stop::Refused(w)) if w.contains("Schwab is showing no") && !w.contains("two-sided")),
                        "no price to size a buy by: {bid:?} {ask:?}"
                    );
                    continue;
                }
                let notes = c.unwrap().notes;
                assert!(
                    notes.iter().any(|n| n.contains("Schwab is showing no")),
                    "{bid:?} {ask:?} {side:?}: {notes:?}"
                );
            }
        }
    }

    #[test]
    fn an_unknown_symbol_is_refused_and_a_known_one_with_no_prices_names_the_security_in_its_question()
     {
        use crate::market::Named;
        assert_eq!(
            verdict("ETF", &Named::default(), false),
            Verdict::Refuse("Schwab gave no answer for ETF right now: try again".into())
        );
        let unknown = Named {
            invalid: true,
            ..Default::default()
        };
        assert_eq!(
            verdict("ETF", &unknown, false),
            Verdict::Refuse("Schwab does not know ETF".into())
        );
        let mut f = facts();
        f.bid = None;
        f.ask = None;
        f.instrument = Some(Ok(unknown));
        let mut t = ticket();
        t.symbol = "ETF".into();
        t.limit = Some("12.34".into());
        for sure in [false, true] {
            assert_eq!(
                check(&t, &f, sure).unwrap_err(),
                Stop::Refused("Schwab does not know ETF".into())
            );
        }
        let schb = Named {
            known: true,
            name: Some("Schwab U.S. Broad Market ETF".into()),
            exchange: Some("NYSE Arca".into()),
            main_type: Some("EQUITY".into()),
            sub_type: Some("ETF".into()),
            ..Default::default()
        };
        assert_eq!(verdict("SCHB", &schb, false), Verdict::Fine);
        assert_eq!(
            schb.words(),
            "Schwab U.S. Broad Market ETF · ETF · NYSE Arca"
        );
        f.security = format!("SCHB ({})", schb.words());
        f.instrument = Some(Ok(schb));
        t.symbol = "SCHB".into();
        match check(&t, &f, false) {
            Err(Stop::AskSure(w)) => assert_eq!(
                w,
                "Schwab is showing no buyers' price (bid) and no sellers' price (ask) for SCHB (Schwab U.S. Broad Market ETF · ETF · NYSE Arca) right now (a closed market or a halt), so the ticket cannot check your limit of $12.34 against the market. Are you sure?"
            ),
            other => panic!("{other:?}"),
        }
        for (main, sub, option, said) in [
            ("INDEX", "", false, "is an index"),
            ("MUTUAL_FUND", "OEF", false, "as a mutual fund"),
            ("FUTURE", "", false, "as: Future"),
            ("FUTURE_OPTION", "", true, "as: Option on a future"),
            ("FOREX", "", false, "as: Currency"),
            ("OPTION", "", false, "open it from the option chain"),
        ] {
            let n = Named {
                known: true,
                main_type: Some(main.into()),
                sub_type: Some(sub.into()),
                ..Default::default()
            };
            match verdict("X", &n, option) {
                Verdict::Refuse(w) => assert!(w.contains(said), "{main}: {w}"),
                other => panic!("{main}: {other:?}"),
            }
        }
        for (main, sub, option) in [
            ("SOMETHING_NEW", "", false),
            ("ETF", "", false),
            ("BOND", "", false),
            ("EQUITY", "ETF", true),
        ] {
            let n = Named {
                known: true,
                main_type: Some(main.into()),
                sub_type: Some(sub.into()),
                ..Default::default()
            };
            match verdict("X", &n, option) {
                Verdict::Ask(w) => assert!(w.contains(&format!("its word: {main}")), "{w}"),
                other => panic!("{main}: {other:?}"),
            }
        }
        assert!(shape_stop("$SPX").contains("is an index"));
        assert!(shape_stop("/ES").contains("future"));
        assert!(shape_stop("SPY   261218C00600000").contains("option chain"));
    }

    #[test]
    fn a_sale_of_what_is_held_is_never_stopped_by_schwab_s_words_for_it() {
        use crate::market::Named;
        let odd = |main: &str| Named {
            known: true,
            main_type: Some(main.into()),
            ..Default::default()
        };
        let mut sell = ticket();
        sell.side = Side::Sell;
        sell.quantity = Quantity::Whole(2);
        sell.limit = Some("599".into());
        for (got, said) in [
            (
                Ok(Named::default()),
                "Schwab gave no name for SPY right now",
            ),
            (
                Err("Schwab answered 500".to_string()),
                "could not be read right now (Schwab answered 500)",
            ),
            (
                Ok(odd("SOMETHING_NEW")),
                "Schwab lists SPY as \"something new\"",
            ),
            (
                Ok(odd("MUTUAL_FUND")),
                "Schwab lists SPY as \"Mutual fund\"",
            ),
            (Ok(odd("INDEX")), "Schwab lists SPY as \"Index\""),
        ] {
            let mut f = facts();
            f.long = 3.0;
            f.instrument = Some(got.clone());
            for sure in [false, true] {
                let c = check(&sell, &f, sure).unwrap_or_else(|e| panic!("{got:?}: {e:?}"));
                assert!(
                    c.notes.iter().any(|n| n.contains(said)
                        && n.contains("you hold 3 shares: you can still sell them")),
                    "{:?}",
                    c.notes
                );
            }
            f.bid = None;
            f.ask = None;
            assert!(
                matches!(check(&sell, &f, false), Err(Stop::AskSure(w)) if w.contains("cannot check your limit"))
            );
            assert!(check(&sell, &f, true).is_ok());
            f.long = 1.0;
            assert!(
                matches!(check(&sell, &f, true), Err(Stop::Refused(w)) if w.contains("at most 1"))
            );
        }
        let mut f = facts();
        f.instrument = Some(Err("Schwab answered 500".into()));
        assert_eq!(
            check(&ticket(), &f, true).unwrap_err(),
            Stop::Refused("Schwab answered 500".into())
        );
    }

    #[test]
    fn a_buy_with_an_unknown_type_word_is_asked_with_every_other_question_at_once() {
        use crate::market::Named;
        let mut f = facts();
        f.instrument = Some(Ok(Named {
            known: true,
            main_type: Some("ETF".into()),
            ..Default::default()
        }));
        let t = ticket();
        match check(&t, &f, false) {
            Err(Stop::AskSure(w)) => {
                assert!(
                    w.contains("its word: ETF") && w.ends_with("Are you sure?"),
                    "{w}"
                )
            }
            other => panic!("{other:?}"),
        }
        let c = check(&t, &f, true).unwrap();
        assert!(c.notes.iter().any(|n| n.contains("its word: ETF")));
        let mut far = ticket();
        far.limit = Some("700".into());
        f.limits.per_order_cents = 100_000;
        match check(&far, &f, false) {
            Err(Stop::AskSure(w)) => assert!(
                w.contains("its word: ETF") && w.contains("Also: Your buy limit 700.00"),
                "{w}"
            ),
            other => panic!("{other:?}"),
        }
        f.today = f.limits.per_day;
        assert!(
            matches!(check(&t, &f, false), Err(Stop::AskSure(_))),
            "a day's count takes no question away"
        );
    }

    #[test]
    fn a_buy_past_the_limits_page_is_one_note_and_is_never_refused() {
        let buy = |limit: &str, f: &Facts| {
            check(&typed("SPY", "BUY", "1", "LIMIT", Some(limit)), f, true).unwrap()
        };
        let mut f = facts();
        f.today = 9;
        assert_eq!(buy("500", &f).over, None, "at the numbers is not past them");
        f.today = 10;
        let c = buy("590", &f);
        assert_eq!(
            c.over.as_deref(),
            Some(
                "Limits page: about $590.00 is over $500.00 an order; order 11 today, past 10 a day."
            )
        );
        assert_eq!((c.value_cents, c.notes), (Some(59_000), vec![]));
        f.limits.per_order_cents = 500_000;
        f.limits.per_day = 50;
        f.today = 50;
        assert_eq!(
            buy("590", &f).over.as_deref(),
            Some("Limits page: order 51 today, past 50 a day.")
        );
        f.today = NOT_COUNTED;
        assert_eq!(
            buy("590", &f).over.as_deref(),
            Some("Limits page: today's orders could not be counted.")
        );
        // The row changed around the program: still refused.
        f.limits_problem = Some("your limits could not be read".into());
        assert!(matches!(
            check(&typed("SPY", "BUY", "1", "LIMIT", Some("590")), &f, true),
            Err(Stop::Refused(w)) if w == "your limits could not be read"
        ));
    }

    #[test]
    fn schwab_s_own_value_past_the_limits_page_is_a_note_and_can_be_confirmed() {
        let w = world();
        let a = w.account();
        let confs = Confirmations::default();
        // The ticket makes it $390, Schwab $400.
        let mut t = ticket();
        t.limit = Some("390".into());
        for (most, today, over, theirs) in [
            (
                39_500,
                0,
                None,
                Some("Schwab values it at $400.00, over $395.00 an order (Limits page)."),
            ),
            (
                39_500,
                10,
                Some("Limits page: order 11 today, past 10 a day."),
                Some("Schwab values it at $400.00, over $395.00 an order (Limits page)."),
            ),
            // Said once: the ticket's own value was past it already.
            (
                30_000,
                0,
                Some("Limits page: about $390.00 is over $300.00 an order."),
                None,
            ),
            (40_000, 0, None, None),
        ] {
            let mut f = facts();
            f.today = today;
            f.limits.per_order_cents = most;
            let c = check(&t, &f, true).unwrap();
            assert_eq!(c.over.as_deref(), over);
            let p = w
                .door()
                .preview(&a, &c, "S1", Some(most), &confs, Utc::now());
            assert_eq!(p.problem, None);
            assert!(p.confirm.is_some());
            assert_eq!(p.value_note.as_deref(), theirs, "{most} {today}");
        }
    }

    #[test]
    fn preview_then_confirm_sends_exactly_that_body_once_and_reads_it_back() {
        let w = world();
        let a = w.account();
        assert_eq!(a.masked, "…222");
        let confs = Confirmations::default();
        let c = checked(&ticket());
        let p = w
            .door()
            .preview(&a, &c, "S1", Some(50_000), &confs, Utc::now());
        let id = p.confirm.clone().expect("confirmable");
        assert_eq!(p.warns.len(), 1);
        assert_eq!(p.fees, Some(0.02));
        assert_eq!(p.order_value, Some(400.0));
        let live = confs
            .redeem(
                &id,
                "S1",
                &a.key,
                &build(&ticket()).unwrap(),
                Instant::now(),
            )
            .unwrap();
        let placed = w.door().place(live, &[], Utc::now());
        assert_eq!(placed.status, "placed", "{placed:?}");
        assert_eq!(placed.order_id.as_deref(), Some("987654321"));
        assert_eq!(placed.read.as_ref().unwrap().status, "WORKING");
        assert_eq!(w.posts(PREVIEW), 1);
        assert_eq!(w.posts(&format!("/{ORDERS}")), 1);
        let bodies = w.fake.bodies.lock().unwrap().clone();
        assert_eq!(bodies.len(), 2);
        assert_eq!(
            bodies[0].2, bodies[1].2,
            "the send is the preview's body, byte for byte"
        );
        assert_eq!(bodies[1].2, c.built.body);
        assert!(
            confs
                .redeem(&id, "S1", &a.key, &c.built, Instant::now())
                .is_err()
        );
        assert_eq!(w.posts(&format!("/{ORDERS}")), 1);
        let rows = w.mem.rows.lock().unwrap().clone();
        let kinds: Vec<&str> = rows.iter().map(|(s, _)| s.kind).collect();
        assert_eq!(kinds, ["preview", "place", "read"]);
        assert!(rows.iter().all(|(_, a)| a.is_some()));
        let text = format!(
            "{} {placed:?} {} {}",
            w.mem.text(),
            serde_json::to_string(&placed).unwrap(),
            serde_json::to_string(&p).unwrap()
        );
        assert!(!text.contains(HASH) && !text.contains(NUMBER), "{text}");
    }

    #[test]
    fn a_confirmation_is_single_use_60_seconds_and_bound_to_body_account_and_session() {
        let w = world();
        let list = w.door().accounts(Utc::now()).unwrap();
        let (a, other) = (list[0].clone(), list[1].clone());
        let confs = Confirmations::default();
        let c = checked(&ticket());
        let fresh = |confs: &Confirmations| {
            w.door()
                .preview(&a, &c, "S1", None, confs, Utc::now())
                .confirm
                .unwrap()
        };
        let id = fresh(&confs);
        let late = Instant::now() + CONFIRM_FOR;
        assert!(
            confs
                .redeem(&id, "S1", &a.key, &c.built, late)
                .unwrap_err()
                .contains("60 seconds")
        );
        assert!(
            confs
                .redeem(&id, "S1", &a.key, &c.built, Instant::now())
                .is_err()
        );
        let id = fresh(&confs);
        let mut changed = ticket();
        changed.quantity = Quantity::Whole(2);
        let b2 = build(&changed).unwrap();
        assert!(
            confs
                .redeem(&id, "S1", &a.key, &b2, Instant::now())
                .unwrap_err()
                .contains("changed")
        );
        let id = fresh(&confs);
        assert!(
            confs
                .redeem(&id, "S1", &other.key, &c.built, Instant::now())
                .is_err()
        );
        let id = fresh(&confs);
        assert!(
            confs
                .redeem(&id, "S2", &a.key, &c.built, Instant::now())
                .is_err()
        );
        let id = fresh(&confs);
        assert!(
            confs
                .redeem("0000", "S1", &a.key, &c.built, Instant::now())
                .is_err()
        );
        assert!(
            confs
                .redeem(&id, "S1", &a.key, &c.built, Instant::now())
                .is_err(),
            "gone after a wrong id"
        );
        let first = fresh(&confs);
        let _second = fresh(&confs);
        assert!(
            confs
                .redeem(&first, "S1", &a.key, &c.built, Instant::now())
                .is_err()
        );
        assert_eq!(w.posts(&format!("/{ORDERS}")), 0, "nothing was ever sent");
    }

    #[test]
    fn a_rejected_or_unread_preview_cannot_be_confirmed() {
        let w = world();
        let a = w.account();
        let confs = Confirmations::default();
        let c = checked(&ticket());
        w.fake.answer_to(
            "POST",
            &base(&format!("/{PREVIEW}")),
            200,
            r#"{"orderValidationResult":{"rejects":[{"message":"Insufficient buying power"}]}}"#,
            None,
        );
        let p = w.door().preview(&a, &c, "S1", None, &confs, Utc::now());
        assert!(p.confirm.is_none());
        assert_eq!(p.rejects, ["Insufficient buying power"]);
        assert!(confs.live_for(Instant::now()).is_none());
        for (s, body) in [
            (200, "{}"),
            (200, "not json"),
            (400, r#"{"message":"bad","errors":["x"]}"#),
            (500, ""),
        ] {
            w.fake
                .answer_to("POST", &base(&format!("/{PREVIEW}")), s, body, None);
            assert!(
                w.door()
                    .preview(&a, &c, "S1", None, &confs, Utc::now())
                    .confirm
                    .is_none(),
                "{s} {body}"
            );
        }
        w.fake.lose(
            "POST",
            &base(&format!("/{PREVIEW}")),
            "the connection to Schwab broke or timed out",
        );
        assert!(
            w.door()
                .preview(&a, &c, "S1", None, &confs, Utc::now())
                .confirm
                .is_none()
        );
        w.fake
            .answer_to("POST", &base(&format!("/{PREVIEW}")), 200, PREVIEW_OK, None);
    }

    #[test]
    fn nothing_is_sent_when_the_store_cannot_take_the_step() {
        let w = world();
        let a = w.account();
        let confs = Confirmations::default();
        let c = checked(&ticket());
        let id = w
            .door()
            .preview(&a, &c, "S1", None, &confs, Utc::now())
            .confirm
            .unwrap();
        let live = confs
            .redeem(&id, "S1", &a.key, &c.built, Instant::now())
            .unwrap();
        *w.mem.broken.lock().unwrap() = true;
        let n = w.fake.count();
        let p = w.door().place(live, &[], Utc::now());
        assert_eq!(p.status, "not_sent");
        assert_eq!(w.fake.count(), n);
        assert!(
            w.door()
                .preview(&a, &c, "S1", None, &confs, Utc::now())
                .confirm
                .is_none()
        );
        assert_eq!(w.fake.count(), n);
    }

    #[test]
    fn a_confirm_held_by_the_pace_keeps_its_confirmation_and_still_sends_once() {
        let w = world();
        let a = w.account();
        let confs = Confirmations::default();
        let c = checked(&ticket());
        let id = w
            .door()
            .preview(&a, &c, "S1", None, &confs, Utc::now())
            .confirm
            .unwrap();
        let live = confs
            .redeem(&id, "S1", &a.key, &c.built, Instant::now())
            .unwrap();
        let left = confs.give_back(live).unwrap();
        assert!(left <= CONFIRM_FOR.as_secs() && left > 50, "{left}");
        assert!(confs.live_for(Instant::now()).is_some());
        let live = confs
            .redeem(&id, "S1", &a.key, &c.built, Instant::now())
            .unwrap();
        assert!(
            confs
                .redeem(&id, "S1", &a.key, &c.built, Instant::now())
                .is_err()
        );
        let p = w.door().place(live, &[], Utc::now());
        assert_eq!(p.status, "placed", "{}", p.words);
        assert_eq!(w.posts(&format!("/{ORDERS}")), 1);
        let id2 = w
            .door()
            .preview(&a, &c, "S1", None, &confs, Utc::now())
            .confirm
            .unwrap();
        let live2 = confs
            .redeem(&id2, "S1", &a.key, &c.built, Instant::now())
            .unwrap();
        let id3 = w
            .door()
            .preview(&a, &c, "S1", None, &confs, Utc::now())
            .confirm
            .unwrap();
        assert_eq!(confs.give_back(live2), None);
        assert!(
            confs
                .redeem(&id3, "S1", &a.key, &c.built, Instant::now())
                .is_ok()
        );
    }

    #[test]
    fn a_busy_minute_cannot_hold_a_send_its_read_back_or_a_cancel() {
        let w = world();
        let a = w.account();
        let confs = Confirmations::default();
        let c = checked(&ticket());
        let id = w
            .door()
            .preview(&a, &c, "S1", None, &confs, Utc::now())
            .confirm
            .unwrap();
        let lanes = Lanes::default();
        let now = Instant::now();
        for lane in [Lane::Rest, Lane::Chart, Lane::Quote] {
            while lanes.take(lane, now).is_ok() {}
        }
        let own = lanes.all(now);
        assert!(own <= crate::market::OWN_PER_MINUTE);
        let client = Client::with(w.fake.clone());
        let get = || Req {
            method: "GET",
            url: format!("{BASE}{}", crate::QUOTES_PATH),
            authorization: "Bearer x".into(),
            form: None,
            json: None,
            trade: None,
        };
        for _ in 0..own {
            client.send(get()).unwrap();
        }
        let page = Door {
            client: &client,
            lanes: Some(&lanes),
            lane: Lane::Rest,
            ..w.door()
        };
        assert!(page.holdings(&a, Utc::now()).is_err(), "the page waits");
        lanes.cool(Instant::now(), Utc::now());
        let busy = Door {
            client: &client,
            lanes: Some(&lanes),
            ..w.door()
        };
        assert!(busy.room());
        busy.holdings(&a, Utc::now()).unwrap();
        let (_, cut) = busy
            .orders_all(
                &a,
                Utc::now() - chrono::Duration::days(1),
                Utc::now(),
                Utc::now(),
            )
            .unwrap();
        assert!(!cut);
        let p = busy.place(
            confs
                .redeem(&id, "S1", &a.key, &c.built, Instant::now())
                .unwrap(),
            &[],
            Utc::now(),
        );
        assert_eq!(p.status, "placed", "{}", p.words);
        assert_eq!(p.read.unwrap().status, "WORKING");
        let (cid, _) = busy
            .ask_cancel(&a, "987654321", "S1", &confs, Utc::now())
            .unwrap();
        let k = busy.cancel(
            confs
                .redeem_cancel(&cid, "S1", "987654321", Instant::now())
                .unwrap(),
            Utc::now(),
        );
        assert_eq!(k.http, Some(200), "{}", k.words);
        while lanes.take(Lane::Ticket, Instant::now()).is_ok() {}
        assert!(!busy.room(), "a buy keeps the ticket's pace");
        let e = busy.holdings(&a, Utc::now()).unwrap_err();
        assert!(held_by_pace(&e), "{e:?}");
        let client = client.for_exits();
        let exit = Door {
            client: &client,
            lanes: Some(&lanes),
            lane: Lane::Exit,
            ..w.door()
        };
        assert!(exit.room(), "a sale or a cancel is never held");
        exit.holdings(&a, Utc::now()).unwrap();
        let (cid, _) = exit
            .ask_cancel(&a, "987654321", "S1", &confs, Utc::now())
            .unwrap();
        let k = exit.cancel(
            confs
                .redeem_cancel(&cid, "S1", "987654321", Instant::now())
                .unwrap(),
            Utc::now(),
        );
        assert_eq!(k.http, Some(200), "{}", k.words);
    }

    #[test]
    fn a_renewal_during_a_send_never_sends_twice_and_a_401_is_not_clear() {
        let w = world();
        let a = w.account();
        let confs = Confirmations::default();
        let c = checked(&ticket());
        let path = base(&format!("/{ORDERS}"));
        let send = |w: &World| {
            let id = w
                .door()
                .preview(&a, &c, "S1", None, &confs, Utc::now())
                .confirm
                .unwrap();
            w.door().place(
                confs
                    .redeem(&id, "S1", &a.key, &c.built, Instant::now())
                    .unwrap(),
                &[],
                Utc::now(),
            )
        };
        let root = w.root.clone();
        w.fake.meanwhile("POST", &path, move || {
            let mut t = keep::tokens(&root).unwrap();
            t.access_token = "ACCESS-TOKEN-VALUE-0002".into();
            keep::save_tokens(&root, &t).unwrap();
        });
        let p = send(&w);
        assert_eq!(p.status, "placed", "{}", p.words);
        let sent = w.fake.sent.lock().unwrap().clone();
        let posts: Vec<_> = sent
            .iter()
            .filter(|s| s.0 == "POST" && s.1.ends_with(&format!("/{ORDERS}")))
            .collect();
        assert_eq!(posts.len(), 1);
        assert_eq!(posts[0].2, "Bearer ACCESS-TOKEN-VALUE-0001");
        let back = sent
            .iter()
            .rfind(|s| s.0 == "GET" && s.1.ends_with("/987654321"))
            .unwrap();
        assert_eq!(back.2, "Bearer ACCESS-TOKEN-VALUE-0002");
        let w = world();
        w.fake.answer_to(
            "POST",
            &base(&format!("/{ORDERS}")),
            401,
            r#"{"message":"Client not authorized"}"#,
            None,
        );
        let a2 = w.account();
        let id = w
            .door()
            .preview(&a2, &c, "S1", None, &confs, Utc::now())
            .confirm
            .unwrap();
        let p = w.door().place(
            confs
                .redeem(&id, "S1", &a2.key, &c.built, Instant::now())
                .unwrap(),
            &[],
            Utc::now(),
        );
        assert_eq!(p.status, "unclear", "{}", p.words);
        assert!(p.words.starts_with("answer not clear"), "{}", p.words);
        assert_eq!(w.posts(&format!("/{ORDERS}")), 1);
    }

    #[test]
    fn an_answer_the_store_cannot_take_is_said_at_once() {
        let w = world();
        let a = w.account();
        let confs = Confirmations::default();
        let c = checked(&ticket());
        let id = w
            .door()
            .preview(&a, &c, "S1", None, &confs, Utc::now())
            .confirm
            .unwrap();
        *w.mem.deaf.lock().unwrap() = true;
        let p = w.door().place(
            confs
                .redeem(&id, "S1", &a.key, &c.built, Instant::now())
                .unwrap(),
            &[],
            Utc::now(),
        );
        assert_eq!(p.status, "placed");
        assert!(
            p.journal_failed
                .as_deref()
                .unwrap()
                .contains("could not take this send's answer")
        );
        assert_eq!(w.posts(&format!("/{ORDERS}")), 1);
    }

    #[test]
    fn the_60_seconds_are_checked_again_when_the_send_begins_on_both_clocks() {
        let w = world();
        let a = w.account();
        let confs = Confirmations::default();
        let c = checked(&ticket());
        let live = || {
            let id = w
                .door()
                .preview(&a, &c, "S1", None, &confs, Utc::now())
                .confirm
                .unwrap();
            confs
                .redeem(&id, "S1", &a.key, &c.built, Instant::now())
                .unwrap()
        };
        let p = w
            .door()
            .place(live(), &[], Utc::now() + chrono::Duration::seconds(61));
        assert_eq!(p.status, "not_sent");
        assert!(
            p.words.contains("ran out before the send began"),
            "{}",
            p.words
        );
        let ran_out = DateTime::parse_from_rfc3339(p.ran_out_at.as_deref().unwrap()).unwrap();
        assert!((ran_out.with_timezone(&Utc) - Utc::now()).num_seconds() > 50);
        let mut l = live();
        l.made.at = Instant::now().checked_sub(Duration::from_secs(61)).unwrap();
        assert_eq!(w.door().place(l, &[], Utc::now()).status, "not_sent");
        assert_eq!(w.posts(&format!("/{ORDERS}")), 0, "nothing sent");
        let id = w
            .door()
            .preview(&a, &c, "S1", None, &confs, Utc::now())
            .confirm
            .unwrap();
        if let Some(p) = confs.send.lock().unwrap().as_mut() {
            p.made.wall -= chrono::Duration::seconds(61);
        }
        let e = confs
            .redeem(&id, "S1", &a.key, &c.built, Instant::now())
            .unwrap_err();
        assert!(e.contains("more than 60 seconds"), "{e}");
    }

    #[test]
    fn a_second_confirm_of_the_same_order_after_a_send_is_refused_and_says_where_to_look() {
        let w = world();
        let a = w.account();
        let confs = Confirmations::default();
        let c = checked(&ticket());
        w.fake.lose(
            "POST",
            &base(&format!("/{ORDERS}")),
            "the connection to Schwab broke or timed out",
        );
        let send = || {
            let id = w
                .door()
                .preview(&a, &c, "S1", None, &confs, Utc::now())
                .confirm
                .unwrap();
            w.door().place(
                confs
                    .redeem(&id, "S1", &a.key, &c.built, Instant::now())
                    .unwrap(),
                &[],
                Utc::now(),
            )
        };
        assert_eq!(send().status, "unclear");
        let again = send();
        assert_eq!(again.status, "not_sent");
        assert!(
            again.words.contains("Working orders") && again.words.contains("Schwab's own app"),
            "{}",
            again.words
        );
        assert_eq!(w.posts(&format!("/{ORDERS}")), 1, "nothing resent");
        struct NoSay;
        impl Journal for NoSay {
            fn before(&self, _: &Step) -> Result<i64, String> {
                Ok(0)
            }
            fn after(&self, _: i64, _: &After) -> Result<(), String> {
                Ok(())
            }
            fn twin(&self, _: &str, _: &str) -> Result<Option<String>, String> {
                Err("locked".into())
            }
            fn taken(&self, _: &str) -> Vec<String> {
                vec![]
            }
        }
        let d = Door {
            journal: &NoSay,
            ..w.door()
        };
        let id = d
            .preview(&a, &c, "S1", None, &confs, Utc::now())
            .confirm
            .unwrap();
        let p = d.place(
            confs
                .redeem(&id, "S1", &a.key, &c.built, Instant::now())
                .unwrap(),
            &[],
            Utc::now(),
        );
        assert_eq!(p.status, "not_sent");
        assert_eq!(w.posts(&format!("/{ORDERS}")), 1);
    }

    #[test]
    fn an_unclear_send_is_read_back_by_content_never_sent_again() {
        for how in ["lost", "500", "no id", "other account's id"] {
            let w = world();
            let a = w.account();
            let confs = Confirmations::default();
            let c = checked(&ticket());
            let path = base(&format!("/{ORDERS}"));
            match how {
                "lost" => w
                    .fake
                    .lose("POST", &path, "the connection to Schwab broke or timed out"),
                "500" => w
                    .fake
                    .answer_to("POST", &path, 500, r#"{"message":"x"}"#, None),
                "no id" => w.fake.answer_to("POST", &path, 201, "", None),
                _ => w.fake.answer_to(
                    "POST",
                    &path,
                    201,
                    "",
                    Some(&format!("{BASE}{ACCOUNT_PATH}HASHVALUE2/{ORDERS}/5")),
                ),
            }
            let id = w
                .door()
                .preview(&a, &c, "S1", None, &confs, Utc::now())
                .confirm
                .unwrap();
            let live = confs
                .redeem(&id, "S1", &a.key, &c.built, Instant::now())
                .unwrap();
            let known = ["987654321".to_string()];
            let p = w.door().place(live, &known, Utc::now());
            assert_eq!(p.status, "unclear", "{how}");
            assert!(
                p.words
                    .starts_with("answer not clear: check before you try again"),
                "{how} {}",
                p.words
            );
            assert!(p.found.is_empty(), "{how}: {:?}", p.found);
            assert!(p.words.contains("No order like it"), "{}", p.words);
            assert_eq!(w.posts(&format!("/{ORDERS}")), 1, "{how}: one POST only");
            assert_eq!(
                w.fake
                    .count_of("GET", &format!("/{ORDERS}?fromEnteredTime=")),
                1
            );
        }
        let w = world();
        let a = w.account();
        let confs = Confirmations::default();
        let c = checked(&ticket());
        let at = |id: &str, t: DateTime<Utc>| {
            ORDER_WORKING.replace("987654321", id).replace(
                "2026-11-30T15:00:00+0000",
                &t.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string(),
            )
        };
        let now = Utc::now();
        let list = format!(
            "[{},{},{},{}]",
            at("11", now - chrono::Duration::seconds(30)),
            at("12", now + chrono::Duration::seconds(1)),
            at("13", now + chrono::Duration::seconds(1)),
            at("14", now + chrono::Duration::seconds(1)),
        );
        w.fake
            .answer_to("GET", &base(&format!("/{ORDERS}")), 200, &list, None);
        w.fake
            .answer_to("POST", &base(&format!("/{ORDERS}")), 201, "", None);
        w.mem.rows.lock().unwrap().push((
            Step {
                kind: "place",
                account_key: a.key.clone(),
                ..Default::default()
            },
            Some(After {
                status: "ok",
                order_id: Some("14".into()),
                ..Default::default()
            }),
        ));
        let id = w
            .door()
            .preview(&a, &c, "S1", None, &confs, Utc::now())
            .confirm
            .unwrap();
        let live = confs
            .redeem(&id, "S1", &a.key, &c.built, Instant::now())
            .unwrap();
        let p = w.door().place(live, &["13".to_string()], now);
        assert_eq!(
            p.found.iter().map(|o| o.id.as_str()).collect::<Vec<_>>(),
            ["12"]
        );
        assert!(
            p.words.contains("Possibly this one: order 12"),
            "{}",
            p.words
        );
    }

    #[test]
    fn a_4xx_is_schwab_refused_it_only_when_a_read_by_content_finds_nothing() {
        let refused = r#"{"message":"A validation error occurred while processing the request.","errors":["x"]}"#;
        for (how, status) in [
            ("nothing like it", 400),
            ("not read", 400),
            ("one like it after", 429),
            ("one like it after", 408),
            ("one like it on the second look", 408),
        ] {
            let w = world();
            let a = w.account();
            let confs = Confirmations::default();
            let c = checked(&ticket());
            let path = base(&format!("/{ORDERS}"));
            w.fake.answer_to("POST", &path, status, refused, None);
            match how {
                "not read" => w.fake.lose("GET", &path, "no connection to Schwab"),
                "one like it after" | "one like it on the second look" => {
                    let t = (Utc::now() + chrono::Duration::seconds(1))
                        .format("%Y-%m-%dT%H:%M:%S+0000")
                        .to_string();
                    let o = ORDER_WORKING
                        .replace("987654321", "55")
                        .replace("2026-11-30T15:00:00+0000", &t);
                    w.fake.answer_to("GET", &path, 200, &format!("[{o}]"), None);
                    if how == "one like it on the second look" {
                        w.fake.answer_once("GET", &path, 200, "[]");
                    }
                }
                _ => {}
            }
            let id = w
                .door()
                .preview(&a, &c, "S1", None, &confs, Utc::now())
                .confirm
                .unwrap();
            let p = w.door().place(
                confs
                    .redeem(&id, "S1", &a.key, &c.built, Instant::now())
                    .unwrap(),
                &["987654321".to_string()],
                Utc::now(),
            );
            let looks = match how {
                "nothing like it" | "one like it on the second look" => 2,
                _ => 1,
            };
            assert_eq!(
                w.fake
                    .count_of("GET", &format!("/{ORDERS}?fromEnteredTime=")),
                looks,
                "{how}: read by content, again a few seconds on only after an empty look"
            );
            assert_eq!(w.posts(&format!("/{ORDERS}")), 1, "{how}: one POST only");
            assert!(
                p.words.contains("A validation error occurred"),
                "{}",
                p.words
            );
            if how == "nothing like it" {
                assert_eq!(p.status, "refused", "{how}");
                assert!(p.words.starts_with("Schwab refused it"), "{}", p.words);
                assert!(p.words.contains("read twice"), "{}", p.words);
            } else {
                assert_eq!(p.status, "unclear", "{how} {status}");
                assert!(
                    p.words
                        .starts_with("answer not clear: check before you try again"),
                    "{}",
                    p.words
                );
            }
        }
    }

    #[test]
    fn cancel_is_asked_then_confirmed_once_with_one_delete() {
        let w = world();
        let a = w.account();
        let confs = Confirmations::default();
        let (id, o) = w
            .door()
            .ask_cancel(&a, "987654321", "S1", &confs, Utc::now())
            .unwrap();
        assert_eq!(o.status, "WORKING");
        assert!(
            confs.redeem_cancel(&id, "S1", "1", Instant::now()).is_err(),
            "another order"
        );
        let (id, _) = w
            .door()
            .ask_cancel(&a, "987654321", "S1", &confs, Utc::now())
            .unwrap();
        assert!(
            confs
                .redeem_cancel(&id, "S1", "987654321", Instant::now() + CONFIRM_FOR)
                .is_err()
        );
        let (id, _) = w
            .door()
            .ask_cancel(&a, "987654321", "S1", &confs, Utc::now())
            .unwrap();
        let live = confs
            .redeem_cancel(&id, "S1", "987654321", Instant::now())
            .unwrap();
        let c = w.door().cancel(live, Utc::now());
        assert_eq!(c.status, "taken");
        assert!(
            c.words.contains("read back WORKING: not cancelled yet"),
            "{}",
            c.words
        );
        assert!(
            confs
                .redeem_cancel(&id, "S1", "987654321", Instant::now())
                .is_err()
        );
        assert_eq!(w.fake.count_of("DELETE", ORDERS), 1);
        let (id, _) = w
            .door()
            .ask_cancel(&a, "987654321", "S1", &confs, Utc::now())
            .unwrap();
        w.fake.answer_to(
            "GET",
            &base(&format!("/{ORDERS}/987654321")),
            200,
            &ORDER_WORKING
                .replace("WORKING", "CANCELED")
                .replace("\"cancelable\":true", "\"cancelable\":false"),
            None,
        );
        let c = w.door().cancel(
            confs
                .redeem_cancel(&id, "S1", "987654321", Instant::now())
                .unwrap(),
            Utc::now(),
        );
        assert_eq!(c.status, "cancelled");
        assert_eq!(w.fake.count_of("DELETE", ORDERS), 2);
        w.fake.answer_to(
            "GET",
            &base(&format!("/{ORDERS}/987654321")),
            200,
            &ORDER_WORKING
                .replace("WORKING", "FILLED")
                .replace("\"cancelable\":true", "\"cancelable\":false"),
            None,
        );
        assert!(
            w.door()
                .ask_cancel(&a, "987654321", "S1", &confs, Utc::now())
                .is_err()
        );
        assert_eq!(w.fake.count_of("DELETE", ORDERS), 2);
    }

    #[test]
    fn sells_inside_a_bracket_or_a_several_leg_order_count_as_working() {
        let scrub = Scrub::default();
        let bracket = json!({
            "orderId": 1, "status": "FILLED", "quantity": 10.0, "filledQuantity": 10.0,
            "orderStrategyType": "TRIGGER",
            "orderLegCollection": [{"instruction": "BUY", "quantity": 10.0, "instrument": {"symbol": "GLDM"}}],
            "childOrderStrategies": [{
                "orderStrategyType": "OCO", "status": "WORKING",
                "childOrderStrategies": [
                    {"orderId": 2, "status": "WORKING", "quantity": 10.0, "filledQuantity": 0.0, "remainingQuantity": 10.0,
                     "orderLegCollection": [{"instruction": "SELL", "quantity": 10.0, "instrument": {"symbol": "GLDM"}}]},
                    {"orderId": 3, "status": "CANCELED", "quantity": 10.0,
                     "orderLegCollection": [{"instruction": "SELL", "quantity": 10.0, "instrument": {"symbol": "GLDM"}}]}
                ]
            }]
        });
        let o = parse_order(&bracket, &scrub).unwrap();
        assert_eq!(working_sell(&[o], "GLDM"), 10.0);
        let legs = json!({
            "orderId": 4, "status": "WORKING", "quantity": 4.0, "filledQuantity": 2.0,
            "orderLegCollection": [
                {"instruction": "BUY", "quantity": 4.0, "instrument": {"symbol": "SPY"}},
                {"instruction": "SELL_TO_CLOSE", "quantity": 4.0, "instrument": {"symbol": "SPY   261218C00600000"}}
            ]
        });
        let o = parse_order(&legs, &scrub).unwrap();
        assert_eq!(working_sell(&[o], "SPY261218C00600000"), 2.0);
        let mut t = ticket();
        t.symbol = "GLDM".into();
        t.side = Side::Sell;
        t.limit = Some("71".into());
        let mut f = facts();
        f.long = 10.0;
        f.working_sell = working_sell(&[parse_order(&bracket, &scrub).unwrap()], "GLDM");
        assert!(matches!(check(&t, &f, true), Err(Stop::Refused(w)) if w.contains("at most 0")));
    }

    #[test]
    fn more_than_200_orders_are_read_in_pages_and_what_could_not_be_read_is_said() {
        let w = world();
        let a = w.account();
        let many: Vec<String> = (0..200)
            .map(|i| ORDER_WORKING.replace("987654321", &(1000 + i).to_string()))
            .collect();
        w.fake.answer_to(
            "GET",
            &base(&format!("/{ORDERS}")),
            200,
            &format!("[{}]", many.join(",")),
            None,
        );
        let now = Utc::now();
        let (list, cut) = w
            .door()
            .orders_all(&a, now - chrono::Duration::days(185), now, now)
            .unwrap();
        assert!(cut);
        assert_eq!(list.len(), 200, "the same ids once");
        let pages = w
            .fake
            .count_of("GET", &format!("/{ORDERS}?fromEnteredTime="));
        assert!(pages > 1 && pages <= PAGES_MAX, "{pages}");
        let mut t = ticket();
        t.side = Side::Sell;
        let mut f = facts();
        f.long = 10.0;
        f.orders_cut = true;
        let said = |c: &Checked| c.notes.iter().any(|n| n.contains("may not be counted"));
        assert!(said(&check(&t, &f, true).unwrap()));
        assert!(!said(&check(&ticket(), &f, true).unwrap()), "a sale's note");
        w.fake.answer_to(
            "GET",
            &base(&format!("/{ORDERS}")),
            200,
            &format!("[{ORDER_WORKING}]"),
            None,
        );
        let (list, cut) = w
            .door()
            .orders_all(&a, now - chrono::Duration::days(185), now, now)
            .unwrap();
        assert!(!cut && list.len() == 1);
    }

    /// Schwab's list as it answers: the orders entered inside the window asked, one page at most.
    struct Dated {
        fake: Arc<Fake>,
        orders: Mutex<Vec<(DateTime<Utc>, Value)>>,
        asked: Mutex<Vec<DateTime<Utc>>>,
        by_id: Mutex<Vec<String>>,
        alone: Mutex<Option<(u16, Value)>>,
    }

    impl crate::Transport for Dated {
        fn call(&self, req: &Req) -> Result<Resp, String> {
            let (path, q) = req.url.split_once('?').unwrap_or((&req.url, ""));
            let Some((_, tail)) = path.split_once(&format!("/{ORDERS}")) else {
                return self.fake.call(req);
            };
            if req.method != "GET" {
                return self.fake.call(req);
            }
            let list = self.orders.lock().unwrap();
            let body = if let Some(id) = tail.strip_prefix('/') {
                self.by_id.lock().unwrap().push(id.into());
                if let Some((status, body)) = self.alone.lock().unwrap().clone() {
                    return Ok(Resp {
                        status,
                        body: body.to_string(),
                        location: None,
                    });
                }
                match list
                    .iter()
                    .find(|(_, o)| o["orderId"].as_u64() == id.parse().ok())
                {
                    Some((_, o)) => o.to_string(),
                    None => return self.fake.call(req),
                }
            } else {
                let at = |name: &str| {
                    let v = q
                        .split('&')
                        .find_map(|p| p.strip_prefix(&format!("{name}=")));
                    entered_at(v.unwrap()).unwrap()
                };
                let (from, to) = (at("fromEnteredTime"), at("toEnteredTime"));
                self.asked.lock().unwrap().push(from);
                let page: Vec<&Value> = list
                    .iter()
                    .filter(|(t, _)| *t >= from && *t <= to)
                    .map(|(_, o)| o)
                    .take(PAGE)
                    .collect();
                json!(page).to_string()
            };
            Ok(Resp {
                status: 200,
                body,
                location: None,
            })
        }
    }

    fn dated(
        id: u64,
        at: DateTime<Utc>,
        side: &str,
        q: f64,
        status: &str,
    ) -> (DateTime<Utc>, Value) {
        let mut o: Value = serde_json::from_str(ORDER_WORKING).unwrap();
        o["orderId"] = json!(id);
        o["enteredTime"] = json!(at.format("%Y-%m-%dT%H:%M:%S+0000").to_string());
        o["status"] = json!(status);
        o["quantity"] = json!(q);
        o["remainingQuantity"] = json!(q);
        o["orderLegCollection"][0]["quantity"] = json!(q);
        o["orderLegCollection"][0]["instruction"] = json!(side);
        (at, o)
    }

    fn at_schwab(w: &World, orders: Vec<(DateTime<Utc>, Value)>) -> (Arc<Dated>, Client) {
        let t = Arc::new(Dated {
            fake: w.fake.clone(),
            orders: Mutex::new(orders),
            asked: Mutex::default(),
            by_id: Mutex::default(),
            alone: Mutex::default(),
        });
        (t.clone(), Client::with(t))
    }

    #[test]
    fn when_not_every_order_fits_the_newest_are_read_and_a_sale_goes_with_a_note() {
        let w = world();
        let a = w.account();
        let now = Utc::now();
        let day = chrono::Duration::days(1);
        let mut list: Vec<_> = (0..1700)
            .map(|i| {
                let at = now - day * 184 + chrono::Duration::minutes(i * 144);
                dated(1000 + i as u64, at, "BUY", 1.0, "FILLED")
            })
            .collect();
        list.push(dated(
            9,
            now - chrono::Duration::hours(1),
            "SELL",
            4.0,
            "WORKING",
        ));
        let (at, client) = at_schwab(&w, list);
        let door = Door {
            client: &client,
            ..w.door()
        };
        let (read, cut) = door
            .orders_all(&a, now - day * 185, now + day, now)
            .unwrap();
        assert!(cut);
        assert!(at.asked.lock().unwrap().len() <= PAGES_MAX);
        assert_eq!(
            working_sell(&read, "SPY"),
            4.0,
            "the sale working since an hour ago is counted"
        );
        let mut t = ticket();
        t.side = Side::Sell;
        t.limit = Some("600".into());
        let mut f = facts();
        f.long = 10.0;
        f.working_sell = working_sell(&read, "SPY");
        f.orders_cut = cut;
        t.quantity = Quantity::Whole(6);
        let c = check(&t, &f, true).expect("a sale is never refused for the count");
        assert!(
            c.notes.iter().any(|n| n.contains("may not be counted")),
            "{:?}",
            c.notes
        );
        t.quantity = Quantity::Whole(7);
        assert!(
            matches!(check(&t, &f, true), Err(Stop::Refused(w)) if w.contains("at most 6")),
            "what was read is still counted"
        );
    }

    #[test]
    fn what_ended_is_kept_and_the_last_days_and_what_still_works_are_read_again() {
        let w = world();
        let a = w.account();
        let now = Utc::now();
        let day = chrono::Duration::days(1);
        let mut list: Vec<_> = (0..450)
            .map(|i| {
                let at = now - day * 180 + chrono::Duration::hours(i * 9);
                dated(1000 + i as u64, at, "SELL", 1.0, "FILLED")
            })
            .collect();
        list.push(dated(7, now - day * 60, "SELL", 4.0, "WORKING"));
        let mut bracket = dated(8, now - day * 50, "BUY", 1.0, "FILLED");
        bracket.1["childOrderStrategies"] =
            json!([dated(80, now - day * 50, "SELL", 1.0, "WORKING").1]);
        list.push(bracket);
        let (at, client) = at_schwab(&w, list);
        let door = Door {
            client: &client,
            ..w.door()
        };
        let read = |now: DateTime<Utc>, was: Option<&KeptOrders>| {
            at.asked.lock().unwrap().clear();
            at.by_id.lock().unwrap().clear();
            let k = door
                .orders_again(&a, now - day * 185, now + day, now, was.cloned())
                .unwrap();
            assert!(!k.cut());
            let asked = at.asked.lock().unwrap().clone();
            (k, asked, at.by_id.lock().unwrap().clone())
        };
        let ids = |l: &[Order]| {
            let mut v: Vec<String> = l.iter().map(|o| o.id.clone()).collect();
            v.sort();
            v
        };
        let (one, asked, by_id) = read(now, None);
        assert!(asked.len() > 3 && by_id.is_empty(), "{asked:?}");
        assert_eq!(one.orders.len(), 452);
        assert_eq!(working_sell(&one.orders, "SPY"), 5.0);

        let later = now + chrono::Duration::minutes(10);
        at.orders.lock().unwrap().push(dated(
            9,
            later - chrono::Duration::seconds(5),
            "SELL",
            2.0,
            "WORKING",
        ));
        let (two, asked, by_id) = read(later, Some(&one));
        assert_eq!(asked.len(), 1, "one short list");
        assert!(asked[0] >= now - day * 3 - chrono::Duration::seconds(1));
        assert_eq!(by_id, ["7", "8"], "and the two still at work");
        assert_eq!(
            working_sell(&two.orders, "SPY"),
            7.0,
            "a new one is seen at once"
        );
        assert_eq!(two.orders.len(), 453);

        for (_, o) in at.orders.lock().unwrap().iter_mut() {
            if o["orderId"] == 7 {
                o["status"] = json!("CANCELED");
            }
        }
        let (three, _, _) = read(later, Some(&two));
        assert_eq!(
            working_sell(&three.orders, "SPY"),
            3.0,
            "one that ended frees its shares"
        );
        let (four, _, by_id) = read(later, Some(&three));
        assert_eq!(by_id, ["8"], "and is not read again");
        assert_eq!(ids(&four.orders), ids(&read(later, None).0.orders));

        for (_, o) in at.orders.lock().unwrap().iter_mut() {
            if o["orderId"] == 8 {
                o["status"] = json!("REPLACED");
                o["childOrderStrategies"] = json!([]);
            }
        }
        at.orders
            .lock()
            .unwrap()
            .push(dated(10, now - day * 50, "SELL", 3.0, "WORKING"));
        let (five, asked, _) = read(later, Some(&four));
        assert!(asked.len() > 3, "a replaced one: everything is read");
        assert_eq!(working_sell(&five.orders, "SPY"), 5.0);

        let day_old = KeptOrders {
            all_at: now - day,
            ..five
        };
        let (_, asked, by_id) = read(later, Some(&day_old));
        assert!(asked.len() > 3 && by_id.is_empty(), "everything once a day");
    }

    #[test]
    fn an_order_that_cannot_be_read_alone_never_stops_the_reading_or_loses_a_working_sale() {
        let w = world();
        let a = w.account();
        let now = Utc::now();
        let day = chrono::Duration::days(1);
        let mut list: Vec<_> = (0..450)
            .map(|i| {
                let at = now - day * 180 + chrono::Duration::hours(i * 9);
                dated(1000 + i as u64, at, "SELL", 1.0, "FILLED")
            })
            .collect();
        let mut bracket = dated(8, now - day * 50, "BUY", 1.0, "FILLED");
        let childless = bracket.1.clone();
        bracket.1["childOrderStrategies"] =
            json!([dated(80, now - day * 50, "SELL", 1.0, "WORKING").1]);
        list.push(bracket);
        let (at, client) = at_schwab(&w, list);
        let door = Door {
            client: &client,
            ..w.door()
        };
        let read = |was: Option<KeptOrders>| {
            door.orders_again(&a, now - day * 185, now + day, now, was)
                .expect("read")
        };
        let mut k = read(None);
        for (status, body) in [
            (500, json!({"message": "a made-up fault"})),
            (400, json!({"message": "a made-up fault"})),
            (200, json!([])),
            (200, childless),
        ] {
            *at.alone.lock().unwrap() = Some((status, body.clone()));
            at.by_id.lock().unwrap().clear();
            k = read(Some(k));
            assert_eq!(*at.by_id.lock().unwrap(), ["8"]);
            assert_eq!(k.orders.len(), 451);
            assert_eq!(working_sell(&k.orders, "SPY"), 1.0, "{status} {body}");
        }
    }

    #[test]
    fn keeping_orders_never_takes_more_requests_than_reading_them_all() {
        let w = world();
        let a = w.account();
        let now = Utc::now();
        let day = chrono::Duration::days(1);
        let list = vec![
            dated(1, now - day * 40, "BUY", 1.0, "FILLED"),
            dated(2, now - day * 30, "SELL", 1.0, "WORKING"),
        ];
        let (at, client) = at_schwab(&w, list);
        let door = Door {
            client: &client,
            ..w.door()
        };
        let mut k = None;
        for _ in 0..3 {
            k = Some(
                door.orders_again(&a, now - day * 185, now + day, now, k)
                    .unwrap(),
            );
        }
        assert_eq!(at.asked.lock().unwrap().len(), 3);
        assert!(at.by_id.lock().unwrap().is_empty(), "one page is one read");
        assert_eq!(working_sell(&k.unwrap().orders, "SPY"), 1.0);
    }

    #[test]
    fn what_one_read_could_not_reach_is_read_by_the_next_ones() {
        let w = world();
        let a = w.account();
        let now = Utc::now();
        let day = chrono::Duration::days(1);
        let mut list: Vec<_> = (0..1700)
            .map(|i| {
                let at = now - day * 184 + chrono::Duration::minutes(i * 144);
                dated(1000 + i as u64, at, "BUY", 1.0, "FILLED")
            })
            .collect();
        list.push(dated(9, now - day * 183, "SELL", 4.0, "WORKING"));
        let (at, client) = at_schwab(&w, list);
        let door = Door {
            client: &client,
            ..w.door()
        };
        let mut k = None;
        let mut turns = 0;
        while k.as_ref().is_none_or(KeptOrders::cut) {
            turns += 1;
            assert!(turns < 6, "it comes to an end");
            at.asked.lock().unwrap().clear();
            k = Some(
                door.orders_again(&a, now - day * 185, now + day, now, k)
                    .unwrap(),
            );
            assert!(at.asked.lock().unwrap().len() <= PAGES_MAX);
        }
        assert!(turns > 1);
        let k = k.unwrap();
        assert_eq!(k.orders.len(), 1701);
        assert_eq!(working_sell(&k.orders, "SPY"), 4.0);
    }

    #[test]
    fn positions_and_orders_read_and_the_held_count_is_known() {
        let w = world();
        let a = w.account();
        let (pos, _) = w.door().holdings(&a, Utc::now()).unwrap();
        assert_eq!(held(&pos, "GLDM"), (10.0, 0.0));
        let (list, _) = w
            .door()
            .orders_all(
                &a,
                Utc::now() - chrono::Duration::days(1),
                Utc::now(),
                Utc::now(),
            )
            .unwrap();
        assert_eq!(list[0].id, "987654321");
        let mut s = list[0].clone();
        s.parts[0].instruction = "SELL".into();
        assert_eq!(working_sell(&[s.clone()], "SPY"), 1.0);
        s.parts[0].done = true;
        assert_eq!(working_sell(&[s], "SPY"), 0.0);
        assert!(format!("{a:?}").contains("…222") && !format!("{a:?}").contains(HASH));
        assert!(
            list_time(
                DateTime::parse_from_rfc3339("2026-11-30T05:00:00Z")
                    .unwrap()
                    .with_timezone(&Utc)
            ) == "2026-11-30T05:00:00.000Z"
        );
    }

    fn pin_ticket(v: Value) -> Ticket {
        serde_json::from_value(v).unwrap()
    }

    fn pin_said(r: Result<Checked, Stop>) -> String {
        match r {
            Ok(c) => {
                let over = c.over.map(|w| format!(" ! {w}")).unwrap_or_default();
                format!(
                    "ok {:?} {:?} | {}{over}",
                    c.value_cents, c.notes, c.built.what
                )
            }
            Err(Stop::Refused(w)) => format!("refused {w}"),
            Err(Stop::AskSure(w)) => format!("ask {w}"),
        }
    }

    #[test]
    fn pin_whole_quantity_bodies_and_words() {
        let cases = [
            (
                json!({"symbol": "SPY", "side": "BUY", "quantity": 1, "order_type": "LIMIT", "limit": "400", "duration": "DAY"}),
                r#"{"duration":"DAY","orderLegCollection":[{"instruction":"BUY","instrument":{"assetType":"EQUITY","symbol":"SPY"},"quantity":1}],"orderStrategyType":"SINGLE","orderType":"LIMIT","price":"400.00","session":"NORMAL"}"#,
                "BUY 1 share of SPY, LIMIT 400.00, day",
            ),
            (
                json!({"symbol": "GLDM", "side": "SELL", "quantity": 10, "order_type": "MARKET", "duration": "GTC"}),
                r#"{"duration":"GOOD_TILL_CANCEL","orderLegCollection":[{"instruction":"SELL","instrument":{"assetType":"EQUITY","symbol":"GLDM"},"quantity":10}],"orderStrategyType":"SINGLE","orderType":"MARKET","session":"NORMAL"}"#,
                "SELL 10 shares of GLDM, MARKET, good till cancelled",
            ),
            (
                json!({"symbol": "SCHB", "side": "BUY", "quantity": 3, "order_type": "LIMIT", "limit": "0.0525", "duration": "DAY"}),
                r#"{"duration":"DAY","orderLegCollection":[{"instruction":"BUY","instrument":{"assetType":"EQUITY","symbol":"SCHB"},"quantity":3}],"orderStrategyType":"SINGLE","orderType":"LIMIT","price":"0.0525","session":"NORMAL"}"#,
                "BUY 3 shares of SCHB, LIMIT 0.0525, day",
            ),
            (
                json!({"symbol": "SPY", "side": "SELL", "quantity": 100000, "order_type": "LIMIT", "limit": "12.3", "duration": "GTC"}),
                r#"{"duration":"GOOD_TILL_CANCEL","orderLegCollection":[{"instruction":"SELL","instrument":{"assetType":"EQUITY","symbol":"SPY"},"quantity":100000}],"orderStrategyType":"SINGLE","orderType":"LIMIT","price":"12.30","session":"NORMAL"}"#,
                "SELL 100000 shares of SPY, LIMIT 12.30, good till cancelled",
            ),
            (
                json!({"symbol": "SPY261218C00600000", "option": true, "side": "BUY", "quantity": 2, "order_type": "LIMIT", "limit": "6.45", "duration": "DAY"}),
                r#"{"complexOrderStrategyType":"NONE","duration":"DAY","orderLegCollection":[{"instruction":"BUY_TO_OPEN","instrument":{"assetType":"OPTION","symbol":"SPY   261218C00600000"},"quantity":2}],"orderStrategyType":"SINGLE","orderType":"LIMIT","price":"6.45","session":"NORMAL"}"#,
                "BUY TO OPEN 2 contracts of SPY 2026-12-18 600 CALL (1 contract = 100 shares), LIMIT 6.45, day",
            ),
            (
                json!({"symbol": "SPY   261218P00012500", "option": true, "side": "SELL", "quantity": 1, "order_type": "LIMIT", "limit": "5", "duration": "GTC"}),
                r#"{"complexOrderStrategyType":"NONE","duration":"GOOD_TILL_CANCEL","orderLegCollection":[{"instruction":"SELL_TO_CLOSE","instrument":{"assetType":"OPTION","symbol":"SPY   261218P00012500"},"quantity":1}],"orderStrategyType":"SINGLE","orderType":"LIMIT","price":"5.00","session":"NORMAL"}"#,
                "SELL TO CLOSE 1 contract of SPY 2026-12-18 12.5 PUT (1 contract = 100 shares), LIMIT 5.00, good till cancelled",
            ),
        ];
        for (t, body, what) in cases {
            let b = build(&pin_ticket(t.clone())).unwrap();
            assert_eq!(b.body, body, "{t}");
            assert_eq!(b.what, what, "{t}");
            assert_eq!(ticket_of_body(&b.body).as_ref(), Some(&b), "{t}");
        }
    }

    #[test]
    fn pin_whole_quantity_refusals_at_build_and_at_reading() {
        let t = |q: Value, option: bool, kind: &str, limit: Option<&str>, symbol: &str| {
            let mut v = json!({"symbol": symbol, "option": option, "side": "BUY", "quantity": q, "order_type": kind, "duration": "DAY"});
            if let Some(l) = limit {
                v["limit"] = json!(l);
            }
            build(&pin_ticket(v)).unwrap_err()
        };
        let osym = "SPY   261218C00600000";
        let cases = [
            (
                t(json!(0), false, "LIMIT", Some("1"), "SPY"),
                "the quantity is a whole number from 1 to 100,000",
            ),
            (
                t(json!(100_001), false, "LIMIT", Some("1"), "SPY"),
                "the quantity is a whole number from 1 to 100,000",
            ),
            (
                t(json!(0), true, "LIMIT", Some("1"), osym),
                "the quantity is a whole number from 1 to 100,000",
            ),
            (
                t(json!(1), true, "MARKET", None, osym),
                "an option is limit only on this ticket",
            ),
            (
                t(json!(1), false, "LIMIT", None, "SPY"),
                "a limit order needs a limit price",
            ),
            (
                t(json!(1), false, "MARKET", Some("1"), "SPY"),
                "a market order has no limit price",
            ),
            (
                t(json!(1), false, "LIMIT", Some("1"), "spy"),
                "a stock or fund symbol: capital letters, digits, . or -",
            ),
            (
                t(json!(1), true, "LIMIT", Some("1"), "SPY"),
                "not an option symbol this ticket can read",
            ),
            (
                t(json!(1), false, "LIMIT", Some("1.234"), "SPY"),
                "the price 1.234 has more than two decimals: at $1 or more Schwab takes cents only",
            ),
        ];
        for (got, want) in cases {
            assert_eq!(got, want);
        }
        let read = |q: Value| {
            serde_json::from_value::<Ticket>(json!({"symbol": "SPY", "side": "BUY", "quantity": q, "order_type": "MARKET", "duration": "DAY"}))
                .unwrap_err()
                .to_string()
        };
        assert_eq!(
            read(json!(1.5)),
            "invalid type: floating point `1.5`, expected u32"
        );
        assert_eq!(read(json!(-1)), "invalid value: integer `-1`, expected u32");
        assert_eq!(
            read(json!(5_000_000_000u64)),
            "invalid value: integer `5000000000`, expected u32"
        );
    }

    #[test]
    fn pin_whole_quantity_checks_word_for_word() {
        let spy = |side: &str, q: u32, kind: &str, limit: Option<&str>| {
            let mut v = json!({"symbol": "SPY", "side": side, "quantity": q, "order_type": kind, "duration": "DAY"});
            if let Some(l) = limit {
                v["limit"] = json!(l);
            }
            pin_ticket(v)
        };
        let with = |g: &dyn Fn(&mut Facts)| {
            let mut f = facts();
            g(&mut f);
            f
        };
        let opt = |side: &str, limit: &str| {
            pin_ticket(
                json!({"symbol": "SPY   261218C00600000", "option": true, "side": side, "quantity": 1, "order_type": "LIMIT", "limit": limit, "duration": "DAY"}),
            )
        };
        let cases: Vec<(Result<Checked, Stop>, &str)> = vec![
            (
                check(&spy("BUY", 1, "LIMIT", Some("400")), &facts(), false),
                "ok Some(40000) [] | BUY 1 share of SPY, LIMIT 400.00, day",
            ),
            (
                check(&spy("BUY", 1, "LIMIT", Some("590")), &facts(), false),
                "ok Some(59000) [] | BUY 1 share of SPY, LIMIT 590.00, day ! Limits page: about $590.00 is over $500.00 an order.",
            ),
            (
                check(&spy("BUY", 1, "LIMIT", Some("700")), &facts(), false),
                "ask Your buy limit 700.00 is 16.6% above what sellers ask at Schwab (600.10, the ask): it would buy at the market, up to your limit. Are you sure?",
            ),
            (
                check(
                    &spy("SELL", 5, "LIMIT", Some("600")),
                    &with(&|f| {
                        f.long = 6.0;
                        f.working_sell = 2.0;
                    }),
                    true,
                ),
                "refused Schwab shows 6 shares held and 2 already working to sell: at most 4 can be sold. Selling more than is held is not built (a short sale).",
            ),
            (
                check(
                    &spy("BUY", 1, "LIMIT", Some("400")),
                    &with(&|f| f.short = 3.0),
                    true,
                ),
                "refused Schwab shows a short position of 3 shares here: covering it is not built on this ticket",
            ),
            (
                check(
                    &spy("BUY", 1, "MARKET", None),
                    &with(&|f| f.regular = false),
                    true,
                ),
                "refused a market order only while New York's regular session is open (9:30 am to the close): outside it, the prices buyers and sellers show at Schwab are not what it would meet. Use a limit.",
            ),
            (
                check(
                    &spy("BUY", 1, "MARKET", None),
                    &with(&|f| f.ask = None),
                    true,
                ),
                "refused Schwab is showing no sellers' price (ask) for SPY right now, so a market order cannot be previewed. Use a limit.",
            ),
            (
                check(
                    &spy("BUY", 1, "MARKET", None),
                    &with(&|f| {
                        f.quote_age = Some(7);
                        f.limits.per_order_cents = 100_000;
                    }),
                    true,
                ),
                "ok Some(60010) [\"A market order meets the market: buyers at 600.00 (bid), sellers at 600.10 (ask) at Schwab, prices that are 7 seconds old: the market may be elsewhere now.\"] | BUY 1 share of SPY, MARKET, day",
            ),
            (
                check(
                    &spy("BUY", 1, "MARKET", None),
                    &with(&|f| f.ask = Some(400.0)),
                    false,
                ),
                "ok Some(40000) [\"A market order meets the market: buyers at 600.00 (bid), sellers at 400.00 (ask) at Schwab now.\"] | BUY 1 share of SPY, MARKET, day",
            ),
            (
                check(
                    &spy("SELL", 10, "LIMIT", Some("590")),
                    &with(&|f| {
                        f.long = 10.0;
                        f.today = 50;
                    }),
                    true,
                ),
                "ok Some(590000) [] | SELL 10 shares of SPY, LIMIT 590.00, day",
            ),
            (
                check(
                    &spy("SELL", 10, "LIMIT", Some("500")),
                    &with(&|f| f.long = 10.0),
                    false,
                ),
                "ask Your sell limit 500.00 is 16.7% below what buyers bid at Schwab (600.00, the bid): it would sell at the market, down to your limit. Are you sure?",
            ),
            (
                check(
                    &spy("BUY", 1, "LIMIT", Some("400")),
                    &with(&|f| f.today = 10),
                    true,
                ),
                "ok Some(40000) [] | BUY 1 share of SPY, LIMIT 400.00, day ! Limits page: order 11 today, past 10 a day.",
            ),
            (
                check(
                    &spy("BUY", 1, "LIMIT", Some("400")),
                    &with(&|f| f.limits_problem = Some("your limits could not be read".into())),
                    true,
                ),
                "refused your limits could not be read",
            ),
            (
                check(
                    &spy("BUY", 1, "LIMIT", Some("400")),
                    &with(&|f| f.ask = None),
                    false,
                ),
                "ask Schwab is showing no sellers' price (ask) for SPY right now (a closed market or a halt), so the ticket cannot check your limit of $400.00 against the market. Are you sure?",
            ),
            (
                check(
                    &pin_ticket(
                        json!({"symbol": "SCHB", "side": "BUY", "quantity": 3, "order_type": "LIMIT", "limit": "0.0525", "duration": "DAY"}),
                    ),
                    &with(&|f| {
                        f.bid = Some(0.05);
                        f.ask = Some(0.06);
                    }),
                    true,
                ),
                "ok Some(16) [] | BUY 3 shares of SCHB, LIMIT 0.0525, day",
            ),
            (
                check(&spy("BUY", 1, "LIMIT", Some("0.005")), &facts(), true),
                "ok Some(1) [] | BUY 1 share of SPY, LIMIT 0.0050, day",
            ),
            (
                check(
                    &opt("BUY", "5.01"),
                    &with(&|f| {
                        f.ask = Some(5.0);
                        f.bid = Some(4.9);
                    }),
                    true,
                ),
                "ok Some(50100) [] | BUY TO OPEN 1 contract of SPY 2026-12-18 600 CALL (1 contract = 100 shares), LIMIT 5.01, day ! Limits page: about $501.00 is over $500.00 an order.",
            ),
            (
                check(&opt("SELL", "1"), &facts(), true),
                "refused Schwab shows 0 contracts held and 0 already working to sell: at most 0 can be sold. Selling more than is held is not built (a short sale, or writing an option).",
            ),
        ];
        for (i, (got, want)) in cases.into_iter().enumerate() {
            assert_eq!(pin_said(got), want, "case {i}");
        }
    }

    #[test]
    fn pin_whole_quantity_preview_and_send_at_schwab() {
        let w = world();
        let a = w.account();
        let confs = Confirmations::default();
        let t = pin_ticket(
            json!({"symbol": "SPY", "side": "BUY", "quantity": 1, "order_type": "LIMIT", "limit": "400", "duration": "DAY"}),
        );
        let c = checked(&t);
        let p = w
            .door()
            .preview(&a, &c, "S1", Some(50_000), &confs, Utc::now());
        let id = p.confirm.clone().unwrap();
        let mut shown = serde_json::to_value(&p).unwrap();
        shown["confirm"] = json!("C");
        assert_eq!(
            shown.to_string(),
            r#"{"accepts":[],"account":"…222","alerts":[],"commission":0.0,"confirm":"C","fees":0.02,"http":200,"order_value":400.0,"problem":null,"projected_available_fund":9600.0,"projected_buying_power":9600.0,"rejects":[],"reviews":[],"terminal_value":400.0,"value_note":null,"warns":["a regular-session order (9:30 am-4:00 pm): queued for the 9:30 open, it does not trade before then"],"what":"BUY 1 share of SPY, LIMIT 400.00, day"}"#
        );
        let live = confs
            .redeem(&id, "S1", &a.key, &c.built, Instant::now())
            .unwrap();
        let placed = w.door().place(live, &[], Utc::now());
        let mut shown = serde_json::to_value(&placed).unwrap();
        assert_eq!(shown["status"], "placed", "{shown}");
        shown["read"] = json!("R");
        assert_eq!(
            shown.to_string(),
            r#"{"account":"…222","found":[],"http":201,"journal_failed":null,"order_id":"987654321","ran_out_at":null,"read":"R","status":"placed","what":"BUY 1 share of SPY, LIMIT 400.00, day","words":"Schwab took the order"}"#
        );
        let bodies = w.fake.bodies.lock().unwrap().clone();
        let sent: Vec<&str> = bodies
            .iter()
            .filter(|b| b.0 == "POST" && b.1.contains(HASH))
            .map(|b| b.2.as_str())
            .collect();
        let body = r#"{"duration":"DAY","orderLegCollection":[{"instruction":"BUY","instrument":{"assetType":"EQUITY","symbol":"SPY"},"quantity":1}],"orderStrategyType":"SINGLE","orderType":"LIMIT","price":"400.00","session":"NORMAL"}"#;
        assert_eq!(sent, vec![body, body]);
        let rows = w.mem.rows.lock().unwrap();
        let kinds: Vec<(&str, &str, &str)> = rows
            .iter()
            .map(|(s, a)| (s.kind, s.what.as_str(), a.as_ref().map_or("", |a| a.status)))
            .collect();
        assert_eq!(
            kinds,
            vec![
                ("preview", "BUY 1 share of SPY, LIMIT 400.00, day", "ok"),
                ("place", "BUY 1 share of SPY, LIMIT 400.00, day", "ok"),
                ("read", "BUY 1 share of SPY, LIMIT 400.00, day", "ok"),
            ]
        );
        assert_eq!(rows[0].0.body, body);
        assert_eq!(rows[1].0.body, body);
    }

    fn typed(symbol: &str, side: &str, q: &str, kind: &str, limit: Option<&str>) -> Ticket {
        let mut v = json!({"symbol": symbol, "side": side, "quantity": q, "order_type": kind, "duration": "DAY"});
        if let Some(l) = limit {
            v["limit"] = json!(l);
        }
        pin_ticket(v)
    }

    #[test]
    fn a_stock_s_fraction_goes_as_the_json_number_typed_and_is_said_in_shares() {
        let body = |q: &str, side: &str| {
            format!(
                r#"{{"duration":"DAY","orderLegCollection":[{{"instruction":"{side}","instrument":{{"assetType":"EQUITY","symbol":"SNOW"}},"quantity":{q}}}],"orderStrategyType":"SINGLE","orderType":"LIMIT","price":"120.00","session":"NORMAL"}}"#
            )
        };
        for (typed_q, sent, what) in [
            ("0.5", "0.5", "BUY 0.5 share of SNOW, LIMIT 120.00, day"),
            ("0.50", "0.5", "BUY 0.5 share of SNOW, LIMIT 120.00, day"),
            (".5", "0.5", "BUY 0.5 share of SNOW, LIMIT 120.00, day"),
            ("1.25", "1.25", "BUY 1.25 shares of SNOW, LIMIT 120.00, day"),
            (
                "0.0771",
                "0.0771",
                "BUY 0.0771 share of SNOW, LIMIT 120.00, day",
            ),
            (
                "0.0001",
                "0.0001",
                "BUY 0.0001 share of SNOW, LIMIT 120.00, day",
            ),
            (
                "99999.9999",
                "99999.9999",
                "BUY 99999.9999 shares of SNOW, LIMIT 120.00, day",
            ),
            ("1.0", "1", "BUY 1 share of SNOW, LIMIT 120.00, day"),
            ("2", "2", "BUY 2 shares of SNOW, LIMIT 120.00, day"),
        ] {
            let b = build(&typed("SNOW", "BUY", typed_q, "LIMIT", Some("120"))).unwrap();
            assert_eq!(b.body, body(sent, "BUY"), "{typed_q}");
            assert_eq!(b.what, what, "{typed_q}");
            assert_eq!(b.quantity.text(), sent);
            assert_eq!(b.quantity.is_whole(), !sent.contains('.'));
            if b.quantity.is_whole() {
                let n: u32 = sent.parse().unwrap();
                let w = build(&pin_ticket(json!({"symbol": "SNOW", "side": "BUY", "quantity": n, "order_type": "LIMIT", "limit": "120", "duration": "DAY"}))).unwrap();
                assert_eq!(b.body, w.body);
            } else {
                assert_eq!(ticket_of_body(&b.body), None, "never read back as a send");
            }
        }
        let s = build(&typed("SNOW", "SELL", "0.5", "LIMIT", Some("120"))).unwrap();
        assert_eq!(s.body, body("0.5", "SELL"));
        assert_eq!(s.what, "SELL 0.5 share of SNOW, LIMIT 120.00, day");
        let m = build(&typed("SNOW", "BUY", "0.5", "MARKET", None)).unwrap();
        assert_eq!(
            m.body,
            r#"{"duration":"DAY","orderLegCollection":[{"instruction":"BUY","instrument":{"assetType":"EQUITY","symbol":"SNOW"},"quantity":0.5}],"orderStrategyType":"SINGLE","orderType":"MARKET","session":"NORMAL"}"#
        );
        let t = typed("SNOW", "BUY", "0.5", "MARKET", None);
        assert_eq!(t.quantity, Quantity::Typed("0.5".into()));
        assert!(
            serde_json::to_string(&t)
                .unwrap()
                .contains(r#""quantity":"0.5""#)
        );
        assert!(
            serde_json::to_string(&ticket())
                .unwrap()
                .contains(r#""quantity":1,"#)
        );
    }

    #[test]
    fn a_fraction_outside_the_ticket_s_rules_is_refused_in_words() {
        let osym = "SPY   261218C00600000";
        let opt = |q: &str| {
            build(&pin_ticket(
                json!({"symbol": osym, "option": true, "side": "BUY", "quantity": q, "order_type": "LIMIT", "limit": "1", "duration": "DAY"}),
            ))
        };
        assert_eq!(
            opt("1.5").unwrap_err(),
            "an option's quantity is a whole number of contracts"
        );
        assert_eq!(
            opt("0.5").unwrap_err(),
            "an option's quantity is a whole number of contracts"
        );
        assert_eq!(opt("2.0").unwrap().quantity.as_whole(), Some(2));
        let stock = |q: &str| build(&typed("SPY", "BUY", q, "MARKET", None));
        for (q, words) in [
            (
                "0.12345",
                "the quantity 0.12345 has more than 4 decimals: the ticket takes down to 0.0001",
            ),
            (
                "100000.5",
                "a quantity from 0.0001 to 100,000 shares, up to 4 decimals",
            ),
            ("0", "the quantity is a whole number from 1 to 100,000"),
            ("0.0000", "the quantity is a whole number from 1 to 100,000"),
            ("100001", "the quantity is a whole number from 1 to 100,000"),
            (
                "abc",
                "the quantity \"abc\" is not a quantity: digits, one point, up to 4 decimals",
            ),
            (
                "",
                "the quantity \"\" is not a quantity: digits, one point, up to 4 decimals",
            ),
            (
                "1e3",
                "the quantity \"1e3\" is not a quantity: digits, one point, up to 4 decimals",
            ),
            (
                "-0.5",
                "the quantity \"-0.5\" is not a quantity: digits, one point, up to 4 decimals",
            ),
            (
                "1.2.3",
                "the quantity \"1.2.3\" is not a quantity: digits, one point, up to 4 decimals",
            ),
            (
                "1000000",
                "the quantity \"1000000\" is not a quantity: digits, one point, up to 4 decimals",
            ),
        ] {
            assert_eq!(stock(q).unwrap_err(), words, "{q}");
        }
        assert_eq!(stock("100000").unwrap().quantity.as_whole(), Some(100_000));
        assert_eq!(quantity_units("0.0771").unwrap(), 771);
        assert_eq!(quantity_units("12.5").unwrap(), 125_000);
    }

    #[test]
    fn a_fraction_s_checks_are_exact_and_never_looser_than_whole_shares() {
        let mut f = facts();
        f.ask = Some(1000.1);
        f.bid = Some(1000.0);
        let half = check(
            &typed("SPY", "BUY", "0.5", "LIMIT", Some("1000.02")),
            &f,
            true,
        );
        let mut g = facts();
        g.ask = Some(500.1);
        g.bid = Some(500.0);
        let one = check(&typed("SPY", "BUY", "1", "LIMIT", Some("500.01")), &g, true);
        let past = Some("Limits page: about $500.01 is over $500.00 an order.");
        assert_eq!(half.unwrap().over.as_deref(), past);
        assert_eq!(one.unwrap().over.as_deref(), past);
        let half = check(&typed("SPY", "BUY", "0.5", "LIMIT", Some("1000")), &f, true).unwrap();
        let one = check(&typed("SPY", "BUY", "1", "LIMIT", Some("500")), &g, true).unwrap();
        assert_eq!(
            (half.value_cents, one.value_cents),
            (Some(50_000), Some(50_000))
        );
        f.ask = Some(1000.02);
        let c = check(&typed("SPY", "BUY", "0.5", "MARKET", None), &f, true).unwrap();
        assert_eq!(c.over.as_deref(), past);
        let c = check(
            &typed("SNOW", "BUY", "0.0771", "LIMIT", Some("120")),
            &facts(),
            true,
        )
        .unwrap();
        assert_eq!(c.value_cents, Some(925));
        assert_eq!(fraction_cents(Qty(3333), 525), 2);
        assert_eq!(fraction_cents(Qty(5000), 10_000_100), 50_001);
        assert_eq!(fraction_cents(Qty(1), 50), 0);
        assert_eq!(fraction_cents(Qty(1), 500_000), 1, "half a cent rounds up");
        assert_eq!(fraction_cents(Qty(1), 499_999), 0);
        let mut f = facts();
        f.long = 0.5;
        let sell = |q: &str| typed("SPY", "SELL", q, "LIMIT", Some("600"));
        assert!(check(&sell("0.5"), &f, true).is_ok());
        assert_eq!(
            pin_said(check(&sell("0.5001"), &f, true)),
            "refused Schwab shows 0.5 shares held and 0 already working to sell: at most 0.5 can be sold. Selling more than is held is not built (a short sale)."
        );
        f.long = 10.0;
        f.working_sell = 9.75;
        assert!(check(&sell("0.25"), &f, true).is_ok());
        assert!(check(&sell("0.2501"), &f, true).is_err());
        f.long = 0.49999999;
        f.working_sell = 0.0;
        assert!(
            check(&sell("0.5"), &f, true).is_err(),
            "never more than shown"
        );
        let mut f = facts();
        f.today = 10;
        let c = check(&typed("SPY", "BUY", "0.5", "LIMIT", Some("400")), &f, true).unwrap();
        assert_eq!(
            c.over.as_deref(),
            Some("Limits page: order 11 today, past 10 a day.")
        );
        let mut f = facts();
        f.short = 0.5;
        assert!(check(&typed("SPY", "BUY", "0.5", "LIMIT", Some("400")), &f, true).is_err());
    }

    #[test]
    fn a_fraction_is_previewed_at_schwab_and_can_never_be_sent() {
        let w = world();
        let a = w.account();
        let confs = Confirmations::default();
        let c = check(
            &typed("SPY", "BUY", "0.5", "LIMIT", Some("400")),
            &facts(),
            false,
        )
        .unwrap();
        let whole = checked(&ticket());
        let earlier = w
            .door()
            .preview(&a, &whole, "S1", Some(50_000), &confs, Utc::now())
            .confirm
            .unwrap();
        let p = w
            .door()
            .preview(&a, &c, "S1", Some(50_000), &confs, Utc::now());
        assert!(p.confirm.is_none() && p.problem.is_none(), "{p:?}");
        assert_eq!(p.preview_only, Some(FRACTION_SEND));
        assert_eq!(p.fill_note, Some(FILL_NOTE));
        assert_eq!(p.what, "BUY 0.5 share of SPY, LIMIT 400.00, day");
        assert_eq!(p.terminal_value, Some(200.0));
        assert_eq!(p.warns, vec![QUEUED_WORDS]);
        assert!(confs.live_for(Instant::now()).is_none());
        assert!(
            confs
                .redeem(&earlier, "S1", &a.key, &whole.built, Instant::now())
                .is_err()
        );
        let body = r#"{"duration":"DAY","orderLegCollection":[{"instruction":"BUY","instrument":{"assetType":"EQUITY","symbol":"SPY"},"quantity":0.5}],"orderStrategyType":"SINGLE","orderType":"LIMIT","price":"400.00","session":"NORMAL"}"#;
        let sent = w.fake.bodies.lock().unwrap().last().unwrap().clone();
        assert!(sent.1.ends_with(PREVIEW), "{sent:?}");
        assert_eq!(sent.2, body);
        {
            let rows = w.mem.rows.lock().unwrap();
            let (s, after) = rows.last().unwrap();
            assert_eq!(
                (s.kind, s.body.as_str(), s.what.as_str()),
                ("preview", body, p.what.as_str())
            );
            assert_eq!(after.as_ref().unwrap().status, "ok");
        }
        let v = serde_json::to_value(w.door().preview(
            &a,
            &whole,
            "S1",
            Some(50_000),
            &confs,
            Utc::now(),
        ))
        .unwrap();
        assert!(v.get("preview_only").is_none() && v.get("fill_note").is_none());
        let id = confs.mint("S1", &a, &c.built);
        let live = confs
            .redeem(&id, "S1", &a.key, &c.built, Instant::now())
            .unwrap();
        let placed = w.door().place(live, &[], Utc::now());
        assert_eq!(placed.status, "not_sent");
        assert_eq!(placed.words, FRACTION_SEND);
        assert_eq!(w.posts(&format!("/{ORDERS}")), 0);
        assert!(
            w.mem
                .rows
                .lock()
                .unwrap()
                .iter()
                .all(|(s, _)| s.kind != "place")
        );
    }

    #[test]
    fn a_sale_that_took_the_place_of_one_tied_to_a_filled_buy_is_counted() {
        let w = world();
        let a = w.account();
        let now = Utc::now();
        let day = chrono::Duration::days(1);
        let mut list: Vec<_> = (0..450)
            .map(|i| {
                let at = now - day * 180 + chrono::Duration::hours(i * 9);
                dated(1000 + i as u64, at, "SELL", 1.0, "FILLED")
            })
            .collect();
        let mut bracket = dated(8, now - day * 50, "BUY", 3.0, "FILLED");
        bracket.1["childOrderStrategies"] =
            json!([80, 82].map(|id| dated(id, now - day * 50, "SELL", 3.0, "WORKING").1));
        list.push(bracket);
        let (at, client) = at_schwab(&w, list);
        let door = Door {
            client: &client,
            ..w.door()
        };
        let read = |was: Option<KeptOrders>| {
            door.orders_again(&a, now - day * 185, now + day, now, was)
                .expect("read")
        };
        let one = read(None);
        assert_eq!(working_sell(&one.orders, "SPY"), 6.0);
        for (_, o) in at.orders.lock().unwrap().iter_mut() {
            if o["orderId"] == 8 {
                o["childOrderStrategies"][0]["status"] = json!("REPLACED");
                o["childOrderStrategies"][0]["remainingQuantity"] = json!(0.0);
            }
        }
        at.orders
            .lock()
            .unwrap()
            .push(dated(81, now - day * 50, "SELL", 3.0, "WORKING"));
        let two = read(Some(one));
        assert_eq!(
            working_sell(&two.orders, "SPY"),
            6.0,
            "the sale that took its place is not counted"
        );
        // Once known, it does not have the whole list read again.
        at.orders
            .lock()
            .unwrap()
            .retain(|(_, o)| o["orderId"] != 1001);
        let three = read(Some(two));
        assert_eq!(working_sell(&three.orders, "SPY"), 6.0);
        assert!(three.orders.iter().any(|o| o.id == "1001"));
    }
}
