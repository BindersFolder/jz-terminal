use serde_json::{Value, json};
use store::{KalshiEventCap, KalshiLimits};

use super::market::Market;
use super::state::{Position, Resting};
use super::{Site, cents_word, dollars};

pub const NO_STOP_ON_LIVE: &str = "On Live a stop can be set on YES only: Kalshi's cap on a reduce-only sale is not yet shown for NO. Buy without the stop, or buy YES.";

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Buy,
    Sell,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Yes,
    No,
}

impl Side {
    pub fn yes(self) -> bool {
        self == Side::Yes
    }
    pub fn word(self) -> &'static str {
        match self {
            Side::Yes => "YES",
            Side::No => "NO",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Ticket {
    pub ticker: String,
    pub action: Action,
    pub side: Side,
    pub count: u32,
    pub limit_cents: u32,
    #[serde(default)]
    pub slippage_cents: Option<u32>,
    #[serde(default)]
    pub stop_cents: Option<u32>,
    #[serde(default)]
    pub stop_kind: Option<StopKind>,
    #[serde(default)]
    pub stop_floor_cents: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StopKind {
    Market,
    Price,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopSale {
    Market,
    NoLower(u32),
}

impl StopSale {
    pub fn kept(self) -> f64 {
        match self {
            StopSale::Market => 0.0,
            StopSale::NoLower(c) => c as f64,
        }
    }

    pub fn of_kept(kept: f64) -> StopSale {
        if kept >= 1.0 {
            StopSale::NoLower(kept.round().min(99.0) as u32)
        } else {
            StopSale::Market
        }
    }

    /// The limit of every try's sale. Kalshi has no market order: at market
    /// is a sale at the lowest whole-cent price, which takes any bid.
    pub fn worst_cents(self) -> u32 {
        match self {
            StopSale::Market => 1,
            StopSale::NoLower(c) => c.clamp(1, 99),
        }
    }

    pub fn words(self) -> String {
        match self {
            StopSale::Market => "at market".into(),
            StopSale::NoLower(c) => format!("no lower than {}", cents_word(c as f64)),
        }
    }

    pub fn said(self) -> String {
        match self {
            StopSale::Market => self.words(),
            StopSale::NoLower(_) => format!("{} ({NO_LOWER_RISK})", self.words()),
        }
    }
}

pub const NO_LOWER_RISK: &str = "may not sell in a fast fall";

pub const MOST_CONTRACTS: u32 = 10_000;

impl Ticket {
    pub fn problem(&self) -> Option<String> {
        if !super::market::ticker_ok(&self.ticker) {
            return Some("pick a market first".into());
        }
        if self.count == 0 || self.count > MOST_CONTRACTS {
            return Some(format!("count: 1 to {MOST_CONTRACTS} contracts"));
        }
        if !(1..=99).contains(&self.limit_cents) {
            return Some("limit: 1¢ to 99¢".into());
        }
        if self.slippage_cents.is_some_and(|s| s > 98) {
            return Some("slippage: 0¢ to 98¢".into());
        }
        match self.stop_cents {
            Some(s) => {
                if self.action == Action::Sell {
                    return Some("a stop goes on a buy; a sale closes now".into());
                }
                if s == 0 || s >= self.limit_cents {
                    return Some("stop: below the limit, at least 1¢".into());
                }
                match (self.stop_kind, self.stop_floor_cents) {
                    (None, _) => return Some("stop: pick at market or at my price".into()),
                    (Some(StopKind::Market), Some(_)) => {
                        return Some("a stop at market takes no lowest price".into());
                    }
                    (Some(StopKind::Price), f) if !f.is_some_and(|f| (1..=s).contains(&f)) => {
                        return Some("sell no lower than: 1¢ up to the stop".into());
                    }
                    _ => {}
                }
            }
            None if self.stop_kind.is_some() || self.stop_floor_cents.is_some() => {
                return Some("type the stop's price first".into());
            }
            None => {}
        }
        None
    }

    pub fn stop(&self) -> Option<(u32, StopSale)> {
        let sale = match self.stop_kind? {
            StopKind::Market => StopSale::Market,
            StopKind::Price => StopSale::NoLower(self.stop_floor_cents?),
        };
        Some((self.stop_cents?, sale))
    }

    pub fn stop_words(&self) -> Option<String> {
        self.stop()
            .map(|(s, sale)| format!("stop {}, {}", cents_word(s as f64), sale.said()))
    }

    pub fn take_now(&self) -> bool {
        self.slippage_cents.is_some()
    }

    pub fn worst_cents(&self) -> u32 {
        let s = self.slippage_cents.unwrap_or(0);
        match self.action {
            Action::Buy => (self.limit_cents + s).min(99),
            Action::Sell => self.limit_cents.saturating_sub(s).max(1),
        }
    }

    pub fn body(&self, coid: &str) -> Value {
        let p = self.worst_cents();
        let bid = matches!(
            (self.action, self.side),
            (Action::Buy, Side::Yes) | (Action::Sell, Side::No)
        );
        let yes_price = if self.side.yes() { p } else { 100 - p };
        let mut b = json!({
            "ticker": self.ticker,
            "client_order_id": coid,
            "side": if bid { "bid" } else { "ask" },
            "count": format!("{}.00", self.count),
            "price": format!("{:.4}", yes_price as f64 / 100.0),
            "time_in_force": if self.take_now() { "immediate_or_cancel" } else { "good_till_canceled" },
            "self_trade_prevention_type": "taker_at_cross",
        });
        if self.action == Action::Sell && self.take_now() {
            b["reduce_only"] = json!(true);
        }
        b
    }

    pub fn words(&self) -> String {
        let verb = match self.action {
            Action::Buy => "BUY",
            Action::Sell => "SELL",
        };
        let how = match (self.slippage_cents, self.action) {
            (Some(_), Action::Sell) => {
                format!("now at {} or better", cents_word(self.worst_cents() as f64))
            }
            (Some(_), Action::Buy) => {
                format!("now at up to {}", cents_word(self.worst_cents() as f64))
            }
            (None, _) => format!("resting at {}", cents_word(self.limit_cents as f64)),
        };
        format!(
            "{verb} {} {} {} {how}",
            self.count,
            self.side.word(),
            self.ticker
        )
    }
}

/// Kalshi's trading fee for a taker: 0.07 × contracts × P × (1 − P),
/// rounded up to the cent, P in dollars (Kalshi's fee schedule; an
/// estimate here: a resting order may pay less, some series more).
pub fn fee_cents(count: u32, price_cents: u32) -> i64 {
    let p = price_cents.min(100) as i64;
    let raw = 7 * count as i64 * p * (100 - p);
    (raw + 9_999) / 10_000
}

pub fn resting_risk(o: &Resting, held: Option<&Position>) -> f64 {
    let (price, held_other) = if o.is_bid() {
        (
            o.yes_price_cents,
            held.map(|p| p.held(false)).unwrap_or(0.0),
        )
    } else {
        (
            100.0 - o.yes_price_cents,
            held.map(|p| p.held(true)).unwrap_or(0.0),
        )
    };
    let opening = (o.remaining - held_other).max(0.0);
    opening * price + fee_cents(opening.ceil() as u32, price.round() as u32) as f64
}

pub fn at_risk(positions: &[Position], resting: &[Resting], unclear_cents: i64) -> i64 {
    let mut total: f64 = positions.iter().map(|p| p.exposure_cents.max(0.0)).sum();
    for o in resting {
        total += resting_risk(o, positions.iter().find(|p| p.ticker == o.ticker));
    }
    total.ceil() as i64 + unclear_cents
}

pub struct Room<'a> {
    pub site: Site,
    pub market: &'a Market,
    pub positions: &'a [Position],
    pub resting: &'a [Resting],
    pub unclear_cents: i64,
    pub realised_today: Result<f64, String>,
    pub limits: KalshiLimits,
    pub event_cap: KalshiEventCap,
    pub event_risk: Result<i64, String>,
    pub live_on: bool,
    pub cash_here: Option<i64>,
    pub just_filled_cents: i64,
    pub just_filled_here: bool,
    pub unlisted_sales_cents: i64,
    pub sold_here: bool,
}

#[derive(Clone, Debug)]
pub struct Checked {
    ticket: Ticket,
    opening: bool,
    at_risk_cents: i64,
    held: Option<f64>,
    shown: Option<f64>,
}

impl Checked {
    /// For a buy, the YES contracts Kalshi's positions showed there when it was checked.
    pub fn shown(&self) -> Option<f64> {
        self.shown
    }
    pub fn held(&self) -> Option<f64> {
        self.held
    }
    pub fn ticket(&self) -> &Ticket {
        &self.ticket
    }
    pub fn opening(&self) -> bool {
        self.opening
    }
    pub fn at_risk_cents(&self) -> i64 {
        self.at_risk_cents
    }
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct Preview {
    pub words: String,
    pub opening: bool,
    pub cost_cents: i64,
    pub fee_cents: i64,
    pub most_loss_cents: i64,
    pub pays_cents: i64,
    pub at_risk_now_cents: i64,
    pub per_order_left_cents: i64,
    pub total_left_cents: i64,
    pub daily_left_cents: Option<i64>,
    pub unlisted_sales_cents: i64,
    pub realised_today_cents: Option<i64>,
    pub event_cap_status: Option<String>,
    pub limits: KalshiLimits,
    pub best_cents: Option<f64>,
    pub cash_here_cents: Option<i64>,
}

fn money(t: &Ticket) -> (i64, i64, i64, i64) {
    let p = t.worst_cents();
    let fee = fee_cents(t.count, p);
    match t.action {
        Action::Buy => {
            let cost = (t.count * p) as i64;
            (cost, fee, cost + fee, (t.count * 100) as i64)
        }
        Action::Sell => ((t.count * p) as i64, fee, fee, 0),
    }
}

pub fn check(t: &Ticket, r: &Room<'_>) -> Result<(Checked, Preview), String> {
    if let Some(p) = t.problem() {
        return Err(p);
    }
    if r.market.ticker != t.ticker {
        return Err("the market read is not the ticket's".into());
    }
    if r.site == Site::Live && t.side == Side::No && t.stop().is_some() {
        return Err(NO_STOP_ON_LIVE.into());
    }
    if !r.market.open() {
        return Err(format!(
            "{} is not open for trading (Kalshi says {})",
            t.ticker,
            if r.market.status.is_empty() {
                "nothing"
            } else {
                &r.market.status
            }
        ));
    }
    let held = r
        .positions
        .iter()
        .find(|p| p.ticker == t.ticker)
        .map(|p| p.held(t.side.yes()))
        .unwrap_or(0.0);
    let (cost, fee, most, pays) = money(t);
    let now = at_risk(r.positions, r.resting, r.unclear_cents) + r.just_filled_cents;
    let l = r.limits;
    let realised = r.realised_today.clone().ok();
    let opening = t.action == Action::Buy;
    let best = if opening {
        r.market.ask(t.side.yes())
    } else {
        r.market.bid(t.side.yes())
    };
    let event_cap_status = if opening && r.event_cap.on {
        Some(match &r.event_risk {
            Ok(already) => format!(
                "event cap: {} already in {}, this adds {}, cap {}",
                dollars(*already),
                r.market.event_ticker,
                dollars(most),
                dollars(r.event_cap.max_cents)
            ),
            Err(_) => "event cap: unchecked".into(),
        })
    } else {
        None
    };
    let preview = Preview {
        words: match t.stop_words() {
            Some(stop) => format!("{}; {stop}", t.words()),
            None => t.words(),
        },
        opening,
        cost_cents: cost,
        fee_cents: fee,
        most_loss_cents: most,
        pays_cents: pays,
        at_risk_now_cents: now,
        per_order_left_cents: l.per_order_cents - if opening { most } else { 0 },
        total_left_cents: l.total_cents - now - if opening { most } else { 0 },
        daily_left_cents: realised.map(|x| l.daily_loss_cents + x.min(0.0).round() as i64),
        unlisted_sales_cents: r.unlisted_sales_cents,
        realised_today_cents: realised.map(|x| x.round() as i64),
        event_cap_status,
        limits: l,
        best_cents: best,
        cash_here_cents: r.cash_here,
    };
    if !opening {
        let selling = r
            .resting
            .iter()
            .filter(|o| o.seen && o.ticker == t.ticker && o.is_bid() != t.side.yes())
            .map(|o| o.remaining)
            .sum::<f64>();
        let free = (held - selling).max(0.0);
        if (t.count as f64) > free + 1e-9 {
            return Err(if held == 0.0 && r.sold_here {
                format!("{}: {}", t.ticker, super::door::BEHIND)
            } else if held == 0.0 && r.just_filled_here {
                format!(
                    "Kalshi's positions show no {} on {} yet: your fill there is {}. Try again in a moment",
                    t.side.word(),
                    t.ticker,
                    super::NOT_SEEN
                )
            } else if held == 0.0 {
                format!(
                    "you hold no {} on {}; Sell only closes what you hold",
                    t.side.word(),
                    t.ticker
                )
            } else {
                format!(
                    "you hold {held} {} on {} ({selling} already offered for sale); Sell closes at most {free}",
                    t.side.word(),
                    t.ticker
                )
            });
        }
        return Ok((
            Checked {
                ticket: t.clone(),
                opening: false,
                at_risk_cents: 0,
                held: Some(held),
                shown: None,
            },
            preview,
        ));
    }
    if r.site == Site::Live && !r.live_on {
        return Err(
            "Live trading is off: turn it on at the Kalshi page with your screen password (selling what you hold still goes)"
                .into(),
        );
    }
    if r.cash_here.is_some_and(|c| c <= 0) {
        return Err(super::NO_CASH.into());
    }
    match &r.realised_today {
        Err(e) => {
            return Err(format!(
                "today's realised loss could not be read from Kalshi ({e}); new orders wait, sales still go"
            ));
        }
        Ok(x) if -x >= l.daily_loss_cents as f64 => {
            return Err(format!(
                "today's realised loss is {}{}, at or past your {} daily loss; new orders open again tomorrow (New York day), sales still go",
                dollars((-x).round() as i64),
                if r.unlisted_sales_cents > 0 {
                    format!(
                        " (with {} for sales of the last two minutes that Kalshi's fills do not list yet, counted at the most they could have lost)",
                        dollars(r.unlisted_sales_cents)
                    )
                } else {
                    String::new()
                },
                dollars(l.daily_loss_cents)
            ));
        }
        Ok(_) => {}
    }
    if most > l.per_order_cents {
        return Err(format!(
            "this order could lose {}, more than your {} per order",
            dollars(most),
            dollars(l.per_order_cents)
        ));
    }
    if r.event_cap.on
        && let Ok(already) = &r.event_risk
        && already.saturating_add(most) > r.event_cap.max_cents
    {
        return Err(format!(
            "Event cap: {} already in {}, this adds {}, cap {}",
            dollars(*already),
            r.market.event_ticker,
            dollars(most),
            dollars(r.event_cap.max_cents)
        ));
    }
    if now + most > l.total_cents {
        return Err(format!(
            "{} is at risk now{}; this order's {} would make {}, past your {} in total",
            dollars(now),
            if r.just_filled_cents > 0 {
                format!(
                    " (with {} filled in the last two minutes, counted again until Kalshi's positions must show it)",
                    dollars(r.just_filled_cents)
                )
            } else {
                String::new()
            },
            dollars(most),
            dollars(now + most),
            dollars(l.total_cents)
        ));
    }
    Ok((
        Checked {
            ticket: t.clone(),
            opening: true,
            at_risk_cents: most,
            held: None,
            shown: Some(
                r.positions
                    .iter()
                    .find(|p| p.ticker == t.ticker)
                    .map_or(0.0, |p| p.yes),
            ),
        },
        preview,
    ))
}

pub fn is_daily_loss(refusal: &str) -> bool {
    refusal.starts_with("today's realised loss is")
}

pub fn closing(
    market: &Market,
    position: &Position,
    count: f64,
    slippage_cents: u32,
) -> Result<Checked, String> {
    let yes = position.yes > 0.0;
    let held = position.held(yes);
    let n = count.min(held).floor();
    if n < 1.0 {
        return Err(format!("nothing held on {} to close", market.ticker));
    }
    let bid = market.bid(yes).ok_or_else(|| {
        format!(
            "no one is bidding for {} {} now, so it cannot be sold",
            market.ticker,
            if yes { "YES" } else { "NO" }
        )
    })?;
    let t = Ticket {
        ticker: market.ticker.clone(),
        action: Action::Sell,
        side: if yes { Side::Yes } else { Side::No },
        count: n as u32,
        limit_cents: (bid.floor() as u32).clamp(1, 99),
        slippage_cents: Some(slippage_cents.min(98)),
        stop_cents: None,
        stop_kind: None,
        stop_floor_cents: None,
    };
    if let Some(p) = t.problem() {
        return Err(p);
    }
    Ok(Checked {
        ticket: t,
        opening: false,
        at_risk_cents: 0,
        held: Some(position.held(yes)),
        shown: None,
    })
}

pub fn closing_at(position: &Position, count: f64, worst_cents: u32) -> Result<Checked, String> {
    let yes = position.yes > 0.0;
    let n = count.min(position.held(yes)).floor();
    if n < 1.0 {
        return Err(format!("nothing held on {} to close", position.ticker));
    }
    let t = Ticket {
        ticker: position.ticker.clone(),
        action: Action::Sell,
        side: if yes { Side::Yes } else { Side::No },
        count: n as u32,
        limit_cents: worst_cents,
        slippage_cents: Some(0),
        stop_cents: None,
        stop_kind: None,
        stop_floor_cents: None,
    };
    if let Some(p) = t.problem() {
        return Err(p);
    }
    Ok(Checked {
        ticket: t,
        opening: false,
        at_risk_cents: 0,
        held: Some(position.held(yes)),
        shown: None,
    })
}

pub(crate) fn closing_past_held(
    position: &Position,
    count: u32,
    worst_cents: u32,
) -> Result<Checked, String> {
    let yes = position.yes > 0.0;
    let t = Ticket {
        ticker: position.ticker.clone(),
        action: Action::Sell,
        side: if yes { Side::Yes } else { Side::No },
        count,
        limit_cents: worst_cents,
        slippage_cents: Some(0),
        stop_cents: None,
        stop_kind: None,
        stop_floor_cents: None,
    };
    if let Some(p) = t.problem() {
        return Err(p);
    }
    Ok(Checked {
        ticket: t,
        opening: false,
        at_risk_cents: 0,
        held: Some(position.held(yes)),
        shown: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn market(bid: f64, ask: f64) -> Market {
        Market {
            ticker: "KXFED".into(),
            event_ticker: String::new(),
            title: "Fed".into(),
            sub_title: String::new(),
            status: "active".into(),
            yes_bid: Some(bid),
            yes_ask: Some(ask),
            last: None,
            volume: 0.0,
            volume_24h: 0.0,
            close_time: String::new(),
            exchange_index: Some(0),
        }
    }

    fn buy(count: u32, limit: u32) -> Ticket {
        Ticket {
            ticker: "KXFED".into(),
            action: Action::Buy,
            side: Side::Yes,
            count,
            limit_cents: limit,
            slippage_cents: None,
            stop_cents: None,
            stop_kind: None,
            stop_floor_cents: None,
        }
    }

    fn room<'a>(
        m: &'a Market,
        positions: &'a [Position],
        resting: &'a [Resting],
        realised: Result<f64, String>,
    ) -> Room<'a> {
        Room {
            site: Site::Demo,
            market: m,
            positions,
            resting,
            unclear_cents: 0,
            realised_today: realised,
            limits: KalshiLimits::default(),
            event_cap: KalshiEventCap::default(),
            event_risk: Ok(0),
            live_on: false,
            cash_here: None,
            just_filled_cents: 0,
            just_filled_here: false,
            unlisted_sales_cents: 0,
            sold_here: false,
        }
    }

    fn pos(ticker: &str, yes: f64, exposure: f64) -> Position {
        Position {
            ticker: ticker.into(),
            yes,
            exposure_cents: exposure,
            realized_cents: 0.0,
            fees_cents: 0.0,
        }
    }

    #[test]
    fn on_live_a_stop_on_no_is_refused_in_one_line_and_on_demo_it_is_allowed() {
        let m = market(40.0, 42.0);
        let no_stop = Ticket {
            side: Side::No,
            stop_cents: Some(40),
            stop_kind: Some(StopKind::Market),
            ..buy(1, 60)
        };
        let live = Room {
            site: Site::Live,
            live_on: true,
            ..room(&m, &[], &[], Ok(0.0))
        };
        assert_eq!(
            check(&no_stop, &live).err().as_deref(),
            Some(NO_STOP_ON_LIVE)
        );
        assert!(check(&no_stop, &room(&m, &[], &[], Ok(0.0))).is_ok());
        let yes_stop = Ticket {
            stop_cents: Some(40),
            stop_kind: Some(StopKind::Market),
            ..buy(1, 42)
        };
        assert!(check(&yes_stop, &live).is_ok());
        let no_plain = Ticket {
            side: Side::No,
            ..buy(1, 60)
        };
        assert!(check(&no_plain, &live).is_ok());
    }

    #[test]
    fn the_fee_is_seven_percent_of_p_times_one_less_p_rounded_up() {
        assert_eq!(fee_cents(10, 63), 17);
        assert_eq!(fee_cents(1, 50), 2);
        assert_eq!(fee_cents(100, 50), 175);
        assert_eq!(fee_cents(1, 1), 1);
    }

    #[test]
    fn the_body_is_kalshis_v2_order_from_the_yes_side() {
        let b = buy(10, 63).body("jzk-d-1");
        assert_eq!(
            b,
            json!({"ticker": "KXFED", "client_order_id": "jzk-d-1", "side": "bid", "count": "10.00",
                "price": "0.6300", "time_in_force": "good_till_canceled", "self_trade_prevention_type": "taker_at_cross"})
        );
        let no = Ticket {
            side: Side::No,
            slippage_cents: Some(2),
            ..buy(3, 37)
        };
        let b = no.body("c");
        assert_eq!(
            (
                b["side"].as_str(),
                b["price"].as_str(),
                b["time_in_force"].as_str()
            ),
            (Some("ask"), Some("0.6100"), Some("immediate_or_cancel"))
        );
        assert!(b.get("reduce_only").is_none());
        let sell = Ticket {
            action: Action::Sell,
            slippage_cents: Some(1),
            ..buy(2, 50)
        };
        let b = sell.body("c");
        assert_eq!(
            (
                b["side"].as_str(),
                b["price"].as_str(),
                b["reduce_only"].as_bool()
            ),
            (Some("ask"), Some("0.4900"), Some(true))
        );
    }

    #[test]
    fn each_limit_refuses_an_opening_order_with_the_number_that_stopped_it() {
        let m = market(61.0, 63.0);
        let e = check(&buy(20, 63), &room(&m, &[], &[], Ok(0.0)))
            .err()
            .unwrap();
        assert!(e.contains("$10.00 per order") && e.contains("$12.9"), "{e}");
        let held = [pos("OTHER", 100.0, 4500.0)];
        let e = check(&buy(10, 63), &room(&m, &held, &[], Ok(0.0)))
            .err()
            .unwrap();
        assert!(
            e.contains("$45.00 is at risk now") && e.contains("$50.00 in total"),
            "{e}"
        );
        let e = check(&buy(1, 63), &room(&m, &[], &[], Ok(-2000.0)))
            .err()
            .unwrap();
        assert!(is_daily_loss(&e) && e.contains("$20.00"), "{e}");
        let e = check(&buy(1, 63), &room(&m, &[], &[], Err("x".into())))
            .err()
            .unwrap();
        assert!(e.contains("could not be read"), "{e}");
        let mut r = room(&m, &[], &[], Ok(0.0));
        r.cash_here = Some(0);
        assert_eq!(check(&buy(1, 63), &r).err().unwrap(), crate::NO_CASH);
        r.cash_here = Some(1);
        assert!(check(&buy(1, 63), &r).is_ok());
        let (c, p) = check(&buy(10, 63), &room(&m, &[], &[], Ok(-500.0))).unwrap();
        assert!(c.opening());
        assert_eq!(
            (p.cost_cents, p.fee_cents, p.most_loss_cents, p.pays_cents),
            (630, 17, 647, 1000)
        );
        assert_eq!(
            (
                p.per_order_left_cents,
                p.total_left_cents,
                p.daily_left_cents
            ),
            (353, 4353, Some(1500))
        );
    }

    #[test]
    fn the_event_cap_blocks_only_a_checked_opening_buy() {
        let mut m = market(61.0, 63.0);
        m.event_ticker = "FED-2026".into();
        let mut r = room(&m, &[], &[], Ok(0.0));
        r.event_cap = KalshiEventCap {
            on: true,
            max_cents: 5_000,
        };
        r.event_risk = Ok(4_500);
        let e = check(&buy(10, 63), &r).err().unwrap();
        assert_eq!(
            e,
            "Event cap: $45.00 already in FED-2026, this adds $6.47, cap $50.00"
        );
        r.event_risk = Err("positions unavailable".into());
        let (_, p) = check(&buy(10, 63), &r).unwrap();
        assert_eq!(p.event_cap_status.as_deref(), Some("event cap: unchecked"));
        let held = [pos("KXFED", 50.0, 9_000.0)];
        r.positions = &held;
        r.event_risk = Ok(9_000);
        let sell = Ticket {
            action: Action::Sell,
            ..buy(1, 61)
        };
        let (c, p) = check(&sell, &r).unwrap();
        assert!(!c.opening());
        assert_eq!(p.event_cap_status, None);
        r.positions = &[];
        r.event_cap.on = false;
        assert!(check(&buy(10, 63), &r).is_ok());
    }

    #[test]
    fn a_sale_of_what_is_held_is_never_stopped_by_a_limit_or_live_being_off() {
        let m = market(61.0, 63.0);
        let held = [pos("KXFED", 50.0, 9_000.0)];
        let sell = Ticket {
            action: Action::Sell,
            ..buy(50, 61)
        };
        let mut r = room(&m, &held, &[], Err("cannot read".into()));
        r.site = Site::Live;
        r.limits = KalshiLimits {
            per_order_cents: 0,
            total_cents: 0,
            daily_loss_cents: 0,
        };
        let (c, _) = check(&sell, &r).unwrap();
        assert!(!c.opening());
        let e = check(
            &Ticket {
                count: 51,
                ..sell.clone()
            },
            &r,
        )
        .err()
        .unwrap();
        assert!(e.contains("closes at most 50"), "{e}");
        r.realised_today = Ok(0.0);
        r.limits = KalshiLimits::default();
        let e = check(&buy(1, 63), &r).err().unwrap();
        assert!(e.starts_with("Live trading is off"), "{e}");
        r.live_on = true;
        r.positions = &[];
        assert!(check(&buy(1, 63), &r).is_ok());
    }

    #[test]
    fn resting_orders_count_at_what_they_could_lose_and_sales_of_holdings_not_at_all() {
        let held = [pos("A", 10.0, 400.0)];
        let rest = [
            Resting {
                order_id: "1".into(),
                client_order_id: String::new(),
                ticker: "A".into(),
                book_side: "ask".into(),
                yes_price_cents: 60.0,
                remaining: 10.0,
                filled: 0.0,
                created: String::new(),
                seen: true,
            },
            Resting {
                order_id: "2".into(),
                client_order_id: String::new(),
                ticker: "B".into(),
                book_side: "bid".into(),
                yes_price_cents: 30.0,
                remaining: 10.0,
                filled: 0.0,
                created: String::new(),
                seen: true,
            },
        ];
        assert_eq!(at_risk(&held, &rest, 0), 715);
        assert_eq!(at_risk(&held, &rest, 100), 815);
    }

    #[test]
    fn a_close_sells_what_is_held_within_the_slippage_of_the_bid() {
        let m = market(61.0, 63.0);
        let c = closing(&m, &pos("KXFED", -4.0, 150.0), 10.0, 2).unwrap();
        let t = c.ticket();
        assert_eq!(
            (t.side, t.count, t.limit_cents, t.worst_cents()),
            (Side::No, 4, 37, 35)
        );
        assert_eq!(t.body("c")["side"], "bid");
        assert_eq!(t.body("c")["price"], "0.6500");
        assert!(closing(&m, &pos("KXFED", 0.0, 0.0), 1.0, 0).is_err());
        assert_eq!(t.words(), "SELL 4 NO KXFED now at 35¢ or better");
        let c = closing_at(&pos("KXFED", 6.0, 300.0), 6.0, 48).unwrap();
        let t = c.ticket();
        assert_eq!((t.count, t.worst_cents()), (6, 48));
        assert_eq!(t.body("c")["price"], "0.4800");
        assert_eq!(t.body("c")["reduce_only"], true);
        assert_eq!(t.words(), "SELL 6 YES KXFED now at 48¢ or better");
    }

    #[test]
    fn a_ticket_that_makes_no_sense_is_said() {
        assert!(buy(0, 50).problem().is_some());
        assert!(buy(1, 100).problem().is_some());
        let stop = Ticket {
            stop_cents: Some(70),
            ..buy(1, 63)
        };
        assert!(stop.problem().unwrap().contains("below the limit"));
    }

    #[test]
    fn a_stops_kept_number_reads_as_its_kind_and_a_row_from_before_the_kinds_as_a_lowest_price() {
        assert_eq!(StopSale::of_kept(0.0), StopSale::Market);
        assert_eq!(StopSale::of_kept(36.0), StopSale::NoLower(36));
        for sale in [
            StopSale::Market,
            StopSale::NoLower(1),
            StopSale::NoLower(36),
        ] {
            assert_eq!(StopSale::of_kept(sale.kept()), sale);
        }
        assert_eq!(StopSale::Market.worst_cents(), 1);
        assert_eq!(StopSale::NoLower(36).worst_cents(), 36);
        assert_eq!(StopSale::of_kept(2.0), StopSale::NoLower(2));
        assert_eq!(StopSale::of_kept(2.0).words(), "no lower than 2¢");
    }
}
