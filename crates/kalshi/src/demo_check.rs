use std::path::Path;

use store::Store;

use super::door::{Door, new_coid};
use super::limits::{self, Action, Side, StopSale, Ticket};
use super::market::Market;
use super::state::Resting;
use super::{Balance, NOT_SEEN, Seen, Site, dollars};

fn usable(m: &Market, cash: Option<&Balance>) -> bool {
    m.open() && !m.no_cash(cash)
}

fn rests(m: &Market) -> bool {
    m.yes_ask.is_none_or(|a| a > 1.0)
}

fn tight(m: &Market) -> bool {
    match (m.yes_bid, m.yes_ask) {
        (Some(b), Some(a)) => b >= 10.0 && a <= 90.0 && a - b <= 3.0,
        _ => false,
    }
}

fn busiest(all: &[Market], cash: Option<&Balance>, pass: fn(&Market) -> bool) -> Option<Market> {
    all.iter()
        .filter(|m| usable(m, cash) && pass(m))
        .max_by(|a, b| a.volume_24h.total_cmp(&b.volume_24h))
        .cloned()
}

pub fn resting(all: &[Market], cash: Option<&Balance>) -> Option<Market> {
    busiest(all, cash, rests)
}

pub fn liquid(all: &[Market], cash: Option<&Balance>) -> Option<Market> {
    busiest(all, cash, tight)
}

const TIGHT: &str = "both sides quoted between 10¢ and 90¢ and a spread of 3¢ or less";
const SKIPPED: &str = "fill: ";

fn where_said(
    all: &[Market],
    cash: Option<&Balance>,
    pass: fn(&Market) -> bool,
    what: &str,
) -> String {
    let held = match cash.and_then(|b| b.by_index.as_ref()) {
        Some(by) => {
            let on: Vec<String> = by
                .iter()
                .filter(|x| x.1 > 0)
                .map(|(i, c)| format!("exchange {i} {}", dollars(*c)))
                .collect();
            if on.is_empty() {
                "none on any exchange".into()
            } else {
                on.join(", ")
            }
        }
        None => "not read per exchange".into(),
    };
    let mut by: std::collections::BTreeMap<Option<i64>, usize> = Default::default();
    for m in all.iter().filter(|m| m.open() && pass(m)) {
        *by.entry(m.exchange_index).or_default() += 1;
    }
    let pass: Vec<String> = by
        .iter()
        .map(|(i, n)| match i {
            Some(i) => format!("exchange {i}: {n}"),
            None => format!("no exchange given: {n}"),
        })
        .collect();
    format!(
        "cash: {held}; {what}: {}",
        if pass.is_empty() {
            "none".into()
        } else {
            pass.join(", ")
        }
    )
}

pub struct Proof {
    pub ok: bool,
    pub lines: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Leg {
    Plain,
    Fill,
    Stop,
    No,
    Watch,
    Reduce,
    ReduceNo,
}

pub fn run(
    root: &Path,
    st: &Store,
    leg: Leg,
    ticker: Option<&str>,
    start: chrono::DateTime<chrono::Utc>,
    day: &str,
) -> Proof {
    let site = super::site_in_use(st);
    if site != Site::Demo {
        return Proof {
            ok: false,
            lines: vec![format!(
                "refused: the site in use is {}; this check runs only on Demo (choose Demo on Setup)",
                site.word()
            )],
        };
    }
    let door = match Door::open(root, st, site) {
        Ok(d) => d,
        Err(e) => {
            return Proof {
                ok: false,
                lines: vec![format!("not run: {e}")],
            };
        }
    };
    let markets = match ticker {
        Some(t) => door.client().market(t).map(|m| vec![m]),
        None => super::market::open_markets_all(door.client()),
    };
    let markets = match markets {
        Ok(m) => m,
        Err(e) => {
            return Proof {
                ok: false,
                lines: vec![format!("markets: {e}")],
            };
        }
    };
    match leg {
        Leg::Stop => stop_with(&door, st, &markets, start, day),
        Leg::Reduce => reduce_with(&door, &markets, start, day, Side::Yes),
        Leg::ReduceNo => reduce_with(&door, &markets, start, day, Side::No),
        Leg::No => no_with(&door, st, &markets, start, day),
        Leg::Watch => watch_with(&door, st, &markets, start, day, &mut || {
            std::thread::sleep(std::time::Duration::from_secs(1))
        }),
        Leg::Plain | Leg::Fill => run_with(&door, st, leg == Leg::Fill, &markets, start, day),
    }
}

#[derive(Debug, PartialEq)]
pub struct Asked {
    pub fill: Leg,
    pub perps: bool,
    pub ticker: Option<String>,
}

pub fn asked(words: &[String]) -> Asked {
    let has = |w: &str| words.iter().any(|a| a == w);
    Asked {
        fill: if has("--stop") {
            Leg::Stop
        } else if has("--reduce-no") {
            Leg::ReduceNo
        } else if has("--reduce") {
            Leg::Reduce
        } else if has("--watch") {
            Leg::Watch
        } else if has("--no") {
            Leg::No
        } else if has("--fill") {
            Leg::Fill
        } else {
            Leg::Plain
        },
        perps: has("--perps"),
        ticker: words
            .iter()
            .find(|a| !a.starts_with("--"))
            .map(|t| t.to_ascii_uppercase()),
    }
}

pub fn perps(root: &Path, st: &Store) -> Proof {
    let site = super::site_in_use(st);
    if site != Site::Demo {
        return Proof {
            ok: false,
            lines: vec![format!(
                "refused: the site in use is {}; this check runs only on Demo (choose Demo on Setup)",
                site.word()
            )],
        };
    }
    match super::Client::open(root, site) {
        Ok(c) => perps_with(&c),
        Err(e) => Proof {
            ok: false,
            lines: vec![format!("not run: {e}")],
        },
    }
}

pub(crate) fn perps_with(c: &super::Client) -> Proof {
    let mut lines =
        vec!["perps on Demo: this leg only reads; nothing is sent to Kalshi".to_string()];
    let mut ok = true;
    let mut step = |good: bool, what: String| {
        ok &= good;
        lines.push(format!("{} {what}", if good { "ok  " } else { "FAIL" }));
    };
    let price = |v: &serde_json::Value| match v.as_f64() {
        Some(p) => format!("${p}"),
        None => "none".to_string(),
    };
    match c.perp_markets() {
        Ok(m) => {
            step(!m.is_empty(), format!("markets: {} active", m.len()));
            for x in m.iter().take(3) {
                step(
                    true,
                    format!(
                        "market {}: price {}, bid {}, ask {}, leverage about {}, {}",
                        x["ticker"].as_str().unwrap_or("?"),
                        price(&x["price"]),
                        price(&x["bid"]),
                        price(&x["ask"]),
                        x["leverage"]
                            .as_f64()
                            .map_or("not given".to_string(), |l| format!("{l}x")),
                        if x["open"] == true { "open" } else { "closed" }
                    ),
                );
            }
        }
        Err(e) => step(false, format!("markets: {e}")),
    }
    match c.perp_balances() {
        Ok(Some(b)) => {
            let subs = b["subaccounts"].as_array().cloned().unwrap_or_default();
            step(
                true,
                format!(
                    "margin balances: settled funds {}, {} subaccount(s){}",
                    price(&b["settled_funds"]),
                    subs.len(),
                    subs.iter()
                        .take(3)
                        .map(|s| format!(
                            "; subaccount {} ({}) equity {}, available {}",
                            s["subaccount"],
                            s["kind"].as_str().unwrap_or("?"),
                            price(&s["equity"]),
                            price(&s["available"])
                        ))
                        .collect::<String>()
                ),
            );
        }
        Ok(None) => step(true, super::perps::not_on(c.site())),
        Err(e) => step(false, format!("margin balances: {e}")),
    }
    match c.perp_positions() {
        Ok(Some(p)) => step(
            true,
            format!(
                "positions: {}{}",
                p.len(),
                p.iter()
                    .take(3)
                    .map(|x| format!(
                        "; {} {} at {}, liquidation {}",
                        x["ticker"].as_str().unwrap_or("?"),
                        x["position"],
                        price(&x["entry"]),
                        price(&x["liquidation"])
                    ))
                    .collect::<String>()
            ),
        ),
        Ok(None) => step(
            true,
            format!("positions: {}", super::perps::not_on(c.site())),
        ),
        Err(e) => step(false, format!("positions: {e}")),
    }
    Proof { ok, lines }
}

/// Writes one line of a proof and keeps whether all went well. A bad line that begins with `skip`
/// is marked as skipped.
fn mark(lines: &mut Vec<String>, ok: &mut bool, skip: &str, good: bool, what: String) -> bool {
    *ok &= good;
    let mark = match good {
        true => "ok  ",
        false if what.starts_with(skip) => "skip",
        false => "FAIL",
    };
    lines.push(format!("{mark} {what}"));
    good
}

fn store_row(st: &Store, coid: &str) -> String {
    st.kalshi_order(coid)
        .ok()
        .flatten()
        .map(|r| format!("store row {}: {} {}", r.id, r.kind, r.status))
        .unwrap_or_else(|| "no store row".into())
}

fn checked_place(
    door: &Door<'_>,
    t: &Ticket,
    start: chrono::DateTime<chrono::Utc>,
    day: &str,
) -> super::Result<super::door::Sent> {
    let fresh = door.fresh(&t.ticker, start, day)?;
    let (c, _) = limits::check(t, &fresh.room(door.site()))?;
    Ok(door.place(&c, &new_coid(door.site()), "demo_check"))
}

pub(crate) fn run_with(
    door: &Door<'_>,
    st: &Store,
    fill: bool,
    markets: &[Market],
    start: chrono::DateTime<chrono::Utc>,
    day: &str,
) -> Proof {
    let mut lines = vec![];
    let mut ok = true;
    let mut step = |good, what| mark(&mut lines, &mut ok, SKIPPED, good, what);
    let l = door.limits();
    step(
        true,
        format!(
            "site Demo, account {}; limits {} per order, {} in total, {} daily loss",
            door.account(),
            dollars(l.per_order_cents),
            dollars(l.total_cents),
            dollars(l.daily_loss_cents)
        ),
    );
    let cash = door.client().balance().ok();
    step(
        cash.is_some(),
        match cash.as_ref().map(|b| (b.cents, &b.by_index)) {
            Some((total, Some(by))) => format!(
                "cash {}: {}",
                dollars(total),
                by.iter()
                    .map(|(i, c)| format!("exchange {i} {}", dollars(*c)))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Some((total, None)) => {
                format!(
                    "cash {}; Kalshi gave no cash per exchange index",
                    dollars(total)
                )
            }
            None => "the balance could not be read".into(),
        },
    );
    let Some(m) = resting(markets, cash.as_ref()) else {
        step(
            false,
            match markets {
                [one] if !one.open() => format!("{} is not open", one.ticker),
                [one] if one.no_cash(cash.as_ref()) => {
                    format!("{}: {}", one.ticker, super::NO_CASH)
                }
                [one] => format!(
                    "{}: a 1¢ YES bid would not rest there (the best ask is 1¢)",
                    one.ticker
                ),
                _ => format!(
                    "no open market on an exchange that holds cash where a 1¢ YES bid would rest ({})",
                    where_said(markets, cash.as_ref(), rests, "markets where it would")
                ),
            },
        );
        return Proof { ok, lines };
    };
    let quote = |m: &Market| {
        format!(
            "market {} (yes {} / {}{})",
            m.ticker,
            m.yes_bid.map_or("no bid".into(), super::cents_word),
            m.yes_ask.map_or("no ask".into(), super::cents_word),
            m.exchange_index
                .map(|i| format!(", exchange {i}"))
                .unwrap_or_default()
        )
    };
    step(true, quote(&m));
    let send = |t: &Ticket| checked_place(door, t, start, day);
    let rest = Ticket {
        ticker: m.ticker.clone(),
        action: Action::Buy,
        side: Side::Yes,
        count: 1,
        limit_cents: 1,
        slippage_cents: None,
        stop_cents: None,
        stop_kind: None,
        stop_floor_cents: None,
    };
    let placed = match send(&rest) {
        Ok(s) => s,
        Err(e) => {
            step(false, format!("resting buy refused: {e}"));
            return Proof { ok, lines };
        }
    };
    let row = |coid: &str| store_row(st, coid);
    if !step(
        placed.status == "resting",
        format!(
            "buy 1 YES at 1¢: {} ({})",
            placed.words,
            row(&placed.client_order_id)
        ),
    ) {
        return Proof { ok, lines };
    }
    let id = placed.order_id.clone().unwrap_or_default();
    let c = door.client();
    let read_back = |want: &str| {
        let said = |o: &serde_json::Value| {
            format!(
                "{} {}",
                o["status"].as_str().unwrap_or("?"),
                o["client_order_id"].as_str().unwrap_or("")
            )
        };
        match c.confirm(|| c.order(&id), |o| o["status"] == want) {
            Seen::Yes(o) => (true, said(&o)),
            Seen::NotYet(Ok(o)) => (
                false,
                format!(
                    "{NOT_SEEN} as {want}: Kalshi's read still says {}",
                    said(&o)
                ),
            ),
            Seen::NotYet(Err(e)) => (false, format!("{NOT_SEEN} ({e})")),
        }
    };
    let (good, how) = read_back("resting");
    step(good, format!("read back: {how}"));
    let mine = Resting {
        order_id: id.clone(),
        client_order_id: placed.client_order_id.clone(),
        ticker: m.ticker.clone(),
        book_side: "bid".into(),
        yes_price_cents: 1.0,
        remaining: 1.0,
        filled: 0.0,
        created: String::new(),
        seen: true,
    };
    let x = door.cancel(&mine, "demo_check");
    step(
        x.ok,
        format!("cancel: {} ({})", x.words, row(&x.client_order_id)),
    );
    let (good, how) = read_back("canceled");
    step(good, format!("read back: {how}"));
    let tight_one = fill.then(|| liquid(markets, cash.as_ref())).flatten();
    if fill && tight_one.is_none() {
        step(
            false,
            format!(
                "{SKIPPED}{} ({})",
                match markets {
                    [one] => format!(
                        "{} is not open on an exchange that holds cash with {TIGHT}",
                        one.ticker
                    ),
                    _ => format!("no open market on an exchange that holds cash with {TIGHT}"),
                },
                where_said(markets, cash.as_ref(), tight, "tight markets")
            ),
        );
    }
    if let Some(m) = tight_one {
        step(true, format!("fill on {}", quote(&m)));
        let ask = m.yes_ask.unwrap_or(99.0).round() as u32;
        let buy = Ticket {
            ticker: m.ticker.clone(),
            limit_cents: ask.clamp(1, 99),
            slippage_cents: Some(0),
            ..rest.clone()
        };
        match send(&buy) {
            Ok(s) => {
                step(
                    s.ok && s.filled >= 1.0,
                    format!(
                        "buy 1 YES at the ask: {} ({})",
                        s.words,
                        row(&s.client_order_id)
                    ),
                );
                if s.filled >= 1.0 {
                    let held = match c.confirm(
                        || c.open_positions(),
                        |ps| ps.iter().any(|p| p.ticker == m.ticker && p.yes >= 1.0),
                    ) {
                        Seen::Yes(ps) => ps.into_iter().find(|p| p.ticker == m.ticker),
                        Seen::NotYet(_) => None,
                    };
                    match held
                        .ok_or_else(|| {
                            format!("the position is {NOT_SEEN} among Kalshi's positions; one YES is held and not sold")
                        })
                        .and_then(|p| limits::closing(&c.market(&m.ticker)?, &p, 1.0, 0))
                    {
                        Ok(c) => {
                            let s2 = door.place(&c, &new_coid(door.site()), "demo_check");
                            step(
                                s2.ok && s2.filled >= 1.0,
                                format!(
                                    "sell 1 YES at the bid: {} ({})",
                                    s2.words,
                                    row(&s2.client_order_id)
                                ),
                            );
                        }
                        Err(e) => {
                            step(false, format!("sell at the bid: {e}"));
                        }
                    }
                }
            }
            Err(e) => {
                step(false, format!("buy at the ask refused: {e}"));
            }
        }
    }
    let n = st
        .kalshi_orders("demo", door.account(), &[], 20)
        .map(|r| r.len())
        .unwrap_or(0);
    lines.push(format!(
        "store: {n} rows in kalshi_orders for this account (newest 20 at most)"
    ));
    Proof { ok, lines }
}

const SKIPPED_STOP: &str = "stop: ";

pub(crate) fn stop_with(
    door: &Door<'_>,
    st: &Store,
    markets: &[Market],
    start: chrono::DateTime<chrono::Utc>,
    day: &str,
) -> Proof {
    let mut lines = vec![];
    let mut ok = true;
    let mut step = |good, what| mark(&mut lines, &mut ok, SKIPPED_STOP, good, what);
    let c = door.client();
    let cash = c.balance().ok();
    let (held, resting) = match (c.open_positions(), door.resting_known()) {
        (Ok(p), Ok(r)) => (p, r),
        (Err(e), _) | (_, Err(e)) => {
            step(
                false,
                format!("what is held and resting could not be read ({e})"),
            );
            return Proof { ok, lines };
        }
    };
    let free = |m: &Market| {
        !held.iter().any(|p| p.ticker == m.ticker) && !resting.iter().any(|o| o.ticker == m.ticker)
    };
    let clean: Vec<Market> = markets.iter().filter(|m| free(m)).cloned().collect();
    let Some(m) = liquid(&clean, cash.as_ref()) else {
        step(
            false,
            format!(
                "{SKIPPED_STOP}{} ({})",
                match markets {
                    [one] if !free(one) => format!(
                        "something is held or resting on {} already; name a market with nothing on it",
                        one.ticker
                    ),
                    [one] => format!(
                        "{} is not open on an exchange that holds cash with {TIGHT}",
                        one.ticker
                    ),
                    _ => format!(
                        "no open market on an exchange that holds cash with {TIGHT} and nothing held or resting there"
                    ),
                },
                where_said(markets, cash.as_ref(), tight, "tight markets")
            ),
        );
        return Proof { ok, lines };
    };
    step(
        true,
        format!(
            "stop on market {} (yes {} / {}): 1 YES bought at the ask, then sold as an at-market stop sells; no stop is armed",
            m.ticker,
            m.yes_bid.map_or("no bid".into(), super::cents_word),
            m.yes_ask.map_or("no ask".into(), super::cents_word)
        ),
    );
    let row = |coid: &str| store_row(st, coid);
    let buy = Ticket {
        ticker: m.ticker.clone(),
        action: Action::Buy,
        side: Side::Yes,
        count: 1,
        limit_cents: (m.yes_ask.unwrap_or(99.0).round() as u32).clamp(1, 99),
        slippage_cents: Some(0),
        stop_cents: None,
        stop_kind: None,
        stop_floor_cents: None,
    };
    let bought = match checked_place(door, &buy, start, day) {
        Ok(s) => s,
        Err(e) => {
            step(false, format!("buy at the ask refused: {e}"));
            return Proof { ok, lines };
        }
    };
    if !step(
        bought.ok && bought.filled >= 1.0,
        format!(
            "buy 1 YES at the ask: {} ({})",
            bought.words,
            row(&bought.client_order_id)
        ),
    ) {
        if bought.filled < 1.0 && bought.ok {
            lines.push("nothing was bought, so nothing is held and nothing is sold".into());
        }
        return Proof { ok, lines };
    }
    let seen = c.confirm(
        || c.open_positions(),
        |ps| ps.iter().any(|p| p.ticker == m.ticker && p.yes >= 1.0),
    );
    let Some(pos) = (match seen {
        Seen::Yes(ps) => ps.into_iter().find(|p| p.ticker == m.ticker),
        Seen::NotYet(_) => None,
    }) else {
        step(
            false,
            format!(
                "the position is {NOT_SEEN} among Kalshi's positions; 1 YES on {} is held and not sold",
                m.ticker
            ),
        );
        return Proof { ok, lines };
    };
    let held_left = |n: f64| {
        format!(
            "{n} YES on {} is still held; nothing more is sold",
            m.ticker
        )
    };
    let bid = match c.market(&m.ticker).map(|now| now.bid(true)) {
        Ok(Some(b)) => b,
        Ok(None) => {
            step(false, format!("no one is bidding now; {}", held_left(1.0)));
            return Proof { ok, lines };
        }
        Err(e) => {
            step(
                false,
                format!("the market could not be read ({e}); {}", held_left(1.0)),
            );
            return Proof { ok, lines };
        }
    };
    step(
        true,
        format!("bid seen before the sale: {}", super::cents_word(bid)),
    );
    let sale = match super::stops::sale_order(&pos, 1.0, StopSale::Market) {
        Ok(checked) => door.place(&checked, &new_coid(door.site()), "demo_check"),
        Err(e) => {
            step(false, format!("the sale: {e}; {}", held_left(1.0)));
            return Proof { ok, lines };
        }
    };
    if !step(
        sale.ok && sale.filled >= 1.0,
        format!(
            "the sale an at-market stop sends: {} ({})",
            sale.words,
            row(&sale.client_order_id)
        ),
    ) {
        lines.push(held_left((1.0 - sale.filled).max(0.0)));
        return Proof { ok, lines };
    }
    let id = sale.order_id.clone().unwrap_or_default();
    let price_of = |fills: &[super::state::Fill]| fill_price(fills, &id);
    let read = c.confirm(
        || c.fills_of(std::slice::from_ref(&m.ticker)),
        |fills| price_of(fills).is_some(),
    );
    let Some(price) = (match read {
        Seen::Yes(fills) => price_of(&fills),
        Seen::NotYet(_) => None,
    }) else {
        step(
            false,
            format!(
                "the sale filled; its price is {NOT_SEEN} among Kalshi's fills, so there is no verdict"
            ),
        );
        return Proof { ok, lines };
    };
    step(
        true,
        format!("the sale filled at {}", super::cents_word(price)),
    );
    if price + 1e-9 >= bid {
        lines.push("ok: filled at the bid".into());
    } else {
        ok = false;
        lines.push(format!(
            "FAIL: filled at {} with the bid at {}",
            super::cents_word(price),
            super::cents_word(bid)
        ));
    }
    Proof { ok, lines }
}

const SKIPPED_REDUCE: &str = "reduce: ";

fn bid_depth(c: &super::Client, ticker: &str, yes: bool) -> super::Result<f64> {
    let v = c.book(ticker)?;
    Ok(v["book"][if yes { "yes" } else { "no" }]
        .as_array()
        .map(|a| a.iter().filter_map(|l| l["size"].as_f64()).sum())
        .unwrap_or(0.0))
}

const CAP_BIDS: f64 = 2.0;
const BOOKS_READ: usize = 5;

pub(crate) fn reduce_with(
    door: &Door<'_>,
    markets: &[Market],
    start: chrono::DateTime<chrono::Utc>,
    day: &str,
    side: Side,
) -> Proof {
    let yes = side.yes();
    let word = if yes { "YES" } else { "NO" };
    let other = if yes { "NO" } else { "YES" };
    let mut lines = vec![];
    let mut ok = true;
    let mut step = |good, what| mark(&mut lines, &mut ok, SKIPPED_REDUCE, good, what);
    let c = door.client();
    let cash = c.balance().ok();
    let (held, resting) = match (c.open_positions(), door.resting_known()) {
        (Ok(p), Ok(r)) => (p, r),
        (Err(e), _) | (_, Err(e)) => {
            step(
                false,
                format!("what is held and resting could not be read ({e}); nothing was sent"),
            );
            return Proof { ok, lines };
        }
    };
    let free = |m: &Market| {
        !held.iter().any(|p| p.ticker == m.ticker) && !resting.iter().any(|o| o.ticker == m.ticker)
    };
    let mut clean: Vec<Market> = markets
        .iter()
        .filter(|m| free(m) && usable(m, cash.as_ref()) && tight(m))
        .cloned()
        .collect();
    clean.sort_by(|a, b| b.volume_24h.total_cmp(&a.volume_24h));
    let mut read = vec![];
    let picked = clean.iter().take(BOOKS_READ).find(|m| {
        let n = bid_depth(c, &m.ticker, yes);
        read.push(match &n {
            Ok(n) => format!("{} {n} bid", m.ticker),
            Err(e) => format!("{} not read ({e})", m.ticker),
        });
        n.is_ok_and(|n| n >= CAP_BIDS)
    });
    let Some(m) = picked.cloned() else {
        step(
            false,
            format!(
                "{SKIPPED_REDUCE}no open market on an exchange that holds cash with {TIGHT}, nothing held or resting there and at least 2 bid for {word} in its book ({}{}); nothing was sent",
                where_said(markets, cash.as_ref(), tight, "tight markets"),
                if read.is_empty() {
                    String::new()
                } else {
                    format!("; books read: {}", read.join(", "))
                }
            ),
        );
        return Proof { ok, lines };
    };
    step(
        true,
        format!(
            "reduce on market {} (yes {} / {}): 1 {word} bought at the ask, then a reduce-only sale of 2",
            m.ticker,
            m.yes_bid.map_or("no bid".into(), super::cents_word),
            m.yes_ask.map_or("no ask".into(), super::cents_word)
        ),
    );
    let buy = Ticket {
        ticker: m.ticker.clone(),
        action: Action::Buy,
        side,
        count: 1,
        limit_cents: (m.ask(yes).unwrap_or(99.0).round() as u32).clamp(1, 99),
        slippage_cents: Some(0),
        stop_cents: None,
        stop_kind: None,
        stop_floor_cents: None,
    };
    let bought = match checked_place(door, &buy, start, day) {
        Ok(s) => s,
        Err(e) => {
            step(
                false,
                format!("buy at the ask refused: {e}; nothing was sent"),
            );
            return Proof { ok, lines };
        }
    };
    let what_is_held = || {
        c.open_positions()
            .map(|ps| ps.into_iter().find(|p| p.ticker == m.ticker))
    };
    let mut bid_then = 0.0;
    if step(
        bought.ok && bought.filled >= 1.0,
        format!("buy 1 {word} at the ask: {}", bought.words),
    ) {
        let seen = c.confirm(
            || c.open_positions(),
            |ps| {
                ps.iter()
                    .any(|p| p.ticker == m.ticker && p.held(yes) >= 1.0)
            },
        );
        let bids = match bid_depth(c, &m.ticker, yes) {
            Ok(n) if n >= CAP_BIDS => Ok(n),
            Ok(n) => Err(format!(
                "{n} bid for {word} in the book just before the sale, fewer than the 2 asked"
            )),
            Err(e) => Err(format!(
                "the book could not be read just before the sale ({e})"
            )),
        };
        match (seen, bids) {
            (Seen::Yes(_), Err(why)) => {
                step(
                    false,
                    format!("the cap was not shown: {why}; the sale of 2 was not sent"),
                );
            }
            (Seen::Yes(ps), Ok(n)) => {
                bid_then = n;
                let pos = ps.into_iter().find(|p| p.ticker == m.ticker);
                let sale = pos
                    .as_ref()
                    .ok_or_else(|| "nothing held".to_string())
                    .and_then(|p| limits::closing_past_held(p, 2, 1))
                    .map(|checked| door.place(&checked, &new_coid(door.site()), "demo_check"));
                match sale {
                    Ok(s) => {
                        let after = c.confirm(what_is_held, |p| {
                            p.as_ref()
                                .is_none_or(|p| p.held(!yes) <= 0.0 && p.held(yes) < 1.0)
                        });
                        let after = match after {
                            Seen::Yes(p) | Seen::NotYet(Ok(p)) => p,
                            Seen::NotYet(Err(_)) => None,
                        };
                        let here = after.as_ref().map_or(0.0, |p| p.held(yes));
                        let opened = after.as_ref().map_or(0.0, |p| p.held(!yes));
                        step(
                            s.ok,
                            format!(
                                "reduce-only SELL 2 {word} at 1¢ or better with 1 held and {n} bid: {}",
                                s.words
                            ),
                        );
                        if opened > 0.0 {
                            step(
                                false,
                                format!(
                                    "Kalshi sold more than was held: {opened} {other} is held on {} now; sell it on the Kalshi page (Positions, Close)",
                                    m.ticker
                                ),
                            );
                        } else if s.ok && s.filled == 1.0 && here == 0.0 {
                            step(
                                true,
                                format!(
                                    "Kalshi sold 1 of the 2 asked and holds nothing on {} now",
                                    m.ticker
                                ),
                            );
                        } else if s.ok && s.filled == 0.0 {
                            step(
                                false,
                                format!(
                                    "Kalshi sold none of it (it did not cap the sale at the 1 held as its documents say); {here} {word} held"
                                ),
                            );
                        } else if !s.ok {
                            step(
                                false,
                                "Kalshi refused it, where its documents say it is capped at the position; nothing more than was held was sold".to_string(),
                            );
                        } else {
                            step(
                                false,
                                format!(
                                    "{} filled, {here} {word} held on {} now",
                                    s.filled, m.ticker
                                ),
                            );
                        }
                    }
                    Err(e) => {
                        step(false, format!("the sale of 2: {e}"));
                    }
                }
            }
            (Seen::NotYet(_), _) => {
                step(
                    false,
                    format!(
                        "the 1 {word} is {NOT_SEEN} among Kalshi's positions; no sale was sent"
                    ),
                );
            }
        }
    }
    let room = |p: &super::state::Position| door.sale_room(p, chrono::Utc::now());
    let left = match what_is_held().map(|p| p.map(|p| (room(&p), p))) {
        Ok(Some((Err(e), shown))) if shown.held(shown.yes > 0.0) >= 1.0 => format!(
            "{} on {}, not sold: {e}; sell it on the Kalshi page (Positions, Close)",
            shown.held(shown.yes > 0.0),
            m.ticker
        ),
        Ok(Some((Ok(p), shown)))
            if shown.held(shown.yes > 0.0) >= 1.0 && p.held(shown.yes > 0.0) < 1.0 =>
        {
            format!(
                "Kalshi's positions still show {} on {}, and this program's own sale of the last two minutes covers it: nothing more was sold; look at Positions on the Kalshi page in a minute",
                shown.held(shown.yes > 0.0),
                m.ticker
            )
        }
        Ok(Some((Ok(p), shown))) if shown.held(shown.yes > 0.0) >= 1.0 => {
            let n = p.held(p.yes > 0.0);
            let side = if p.yes > 0.0 { "YES" } else { "NO" };
            match super::stops::sale_order(&p, n, StopSale::Market)
                .map(|checked| door.place(&checked, &new_coid(door.site()), "demo_check"))
            {
                Ok(s) if s.ok && s.filled >= n => {
                    lines.push(format!("{n} {side} still held there was sold: {}", s.words));
                    "nothing".to_string()
                }
                Ok(s) => format!(
                    "{} {side} on {} (its sale: {}); sell it on the Kalshi page (Positions, Close)",
                    n - s.filled,
                    m.ticker,
                    s.words
                ),
                Err(e) => format!(
                    "{n} {side} on {} ({e}); sell it on the Kalshi page (Positions, Close)",
                    m.ticker
                ),
            }
        }
        Ok(_) => "nothing".to_string(),
        Err(e) => format!(
            "not known: Kalshi's positions could not be read ({e}); look at Positions on the Kalshi page for {}",
            m.ticker
        ),
    };
    if left != "nothing" {
        ok = false;
    }
    lines.push(format!("left on Demo: {left}"));
    lines.push(if ok {
        format!(
            "ok: Kalshi's cap was shown: a reduce-only sale of 2 {word} with 1 held and {bid_then} bid sold only the 1 held"
        )
    } else {
        "FAIL: see the lines above".into()
    });
    Proof { ok, lines }
}

const SKIPPED_WATCH: &str = "watch: ";
const WATCH_TICKS: u32 = 90;

pub(crate) fn watch_with(
    door: &Door<'_>,
    st: &Store,
    markets: &[Market],
    start: chrono::DateTime<chrono::Utc>,
    day: &str,
    tick: &mut dyn FnMut(),
) -> Proof {
    let mut lines = vec![];
    let mut ok = true;
    let mut step = |good, what| mark(&mut lines, &mut ok, SKIPPED_WATCH, good, what);
    let c = door.client();
    let cash = c.balance().ok();
    let (held, resting) = match (c.open_positions(), door.resting_known()) {
        (Ok(p), Ok(r)) => (p, r),
        (Err(e), _) | (_, Err(e)) => {
            step(
                false,
                format!("what is held and resting could not be read ({e}); nothing was sent"),
            );
            return Proof { ok, lines };
        }
    };
    let free = |m: &Market| {
        !held.iter().any(|p| p.ticker == m.ticker) && !resting.iter().any(|o| o.ticker == m.ticker)
    };
    let clean: Vec<Market> = markets.iter().filter(|m| free(m)).cloned().collect();
    let Some(m) = liquid(&clean, cash.as_ref()) else {
        step(
            false,
            format!(
                "{SKIPPED_WATCH}no open market on an exchange that holds cash with {TIGHT} and nothing held or resting there ({}); nothing was sent",
                where_said(markets, cash.as_ref(), tight, "tight markets")
            ),
        );
        return Proof { ok, lines };
    };
    let ask = (m.yes_ask.unwrap_or(99.0).round() as u32).clamp(2, 99);
    step(
        true,
        format!(
            "watch on market {} (yes {} / {}): a 1¢ buy rests, then 1 YES at the ask with an at-market stop at {}; the service's watcher fires it",
            m.ticker,
            m.yes_bid.map_or("no bid".into(), super::cents_word),
            m.yes_ask.map_or("no ask".into(), super::cents_word),
            super::cents_word((ask - 1) as f64)
        ),
    );
    let row = |coid: &str| store_row(st, coid);
    let send = |t: &Ticket| checked_place(door, t, start, day);
    let mut buy = Ticket {
        ticker: m.ticker.clone(),
        action: Action::Buy,
        side: Side::Yes,
        count: 1,
        limit_cents: 1,
        slippage_cents: None,
        stop_cents: None,
        stop_kind: None,
        stop_floor_cents: None,
    };
    let mine_coid: String;
    let mut bought_coid: Option<String> = None;
    let mut sold_said: Option<String> = None;
    'run: {
        let mine = match send(&buy) {
            Ok(s) => s,
            Err(e) => {
                step(
                    false,
                    format!("BUY 1 YES at 1¢ refused before it was sent: {e}"),
                );
                return Proof { ok, lines };
            }
        };
        mine_coid = mine.client_order_id.clone();
        let mine_id = mine
            .order_id
            .clone()
            .or_else(|| row_id(st, &mine.client_order_id))
            .unwrap_or_default();
        if !step(
            mine.status == "resting" && !mine_id.is_empty(),
            format!(
                "BUY 1 YES at 1¢, to rest: {} ({})",
                mine.words,
                row(&mine.client_order_id)
            ),
        ) {
            break 'run;
        }
        buy.limit_cents = ask;
        buy.slippage_cents = Some(0);
        buy.stop_cents = Some(ask - 1);
        buy.stop_kind = Some(limits::StopKind::Market);
        let bought = send(&buy);
        if let Ok(s) = &bought {
            bought_coid = Some(s.client_order_id.clone());
        }
        let bought = match bought {
            Ok(s) if s.ok && s.filled >= 1.0 && !s.stop_failed => s,
            other => {
                step(
                    false,
                    match other {
                        Ok(s) => format!("buy 1 YES at the ask with its stop: {}", s.words),
                        Err(e) => format!("buy 1 YES at the ask with its stop refused: {e}"),
                    },
                );
                break 'run;
            }
        };
        step(
            true,
            format!(
                "buy 1 YES at the ask with its stop: {} ({})",
                bought.words,
                row(&bought.client_order_id)
            ),
        );
        let stop_of = || {
            st.kalshi_stops(&[])
                .unwrap_or_default()
                .into_iter()
                .find(|s| s.from_order == bought.client_order_id)
        };
        let Some(armed) = stop_of() else {
            step(false, "its stop is not in the store".into());
            break 'run;
        };
        let mut seen = armed;
        for _ in 0..WATCH_TICKS {
            if !matches!(seen.status.as_str(), "armed" | "firing") {
                break;
            }
            tick();
            seen = stop_of().unwrap_or(seen);
        }
        if matches!(seen.status.as_str(), "armed" | "firing") {
            step(
                false,
                format!(
                    "the watcher did not fire the stop in {WATCH_TICKS} seconds (is the service running this build?)"
                ),
            );
            break 'run;
        }
        step(
            seen.status == "fired",
            format!("the watcher's stop: {} ({})", seen.status, seen.detail),
        );
        for _ in 0..WATCH_TICKS {
            let price = super::stops::sold_kept(st, seen.id)
                .is_some_and(|s| !s.contains(super::stops::NOT_READ));
            if super::stops::cancels_kept(st, seen.id).is_some() && price {
                break;
            }
            tick();
        }
        let first_row = st
            .kalshi_order(&mine.client_order_id)
            .ok()
            .flatten()
            .map_or(0, |r| r.id);
        let rows: Vec<store::KalshiOrderRow> = st
            .kalshi_orders(door.site().dir(), door.account(), &[], 200)
            .unwrap_or_default()
            .into_iter()
            .filter(|r| r.ticker == m.ticker && r.via == "stop" && r.id > first_row)
            .collect();
        let cancel = rows
            .iter()
            .filter(|r| r.kind == "cancel")
            .map(|r| r.id)
            .min();
        let sale = rows
            .iter()
            .filter(|r| r.kind == "place")
            .map(|r| r.id)
            .min();
        step(
            matches!((cancel, sale), (Some(a), Some(b)) if a < b),
            format!(
                "the stop cancelled your 1¢ buy before its sale: cancel row {}, sale row {}",
                cancel.map_or("none".into(), |x| x.to_string()),
                sale.map_or("none".into(), |x| x.to_string())
            ),
        );
        let gone = c.confirm(
            || c.order(&mine_id),
            |o| matches!(super::state::status_of(o), Some("canceled" | "executed")),
        );
        step(
            matches!(gone, Seen::Yes(_)),
            format!(
                "the 1¢ buy at Kalshi: {}",
                match &gone {
                    Seen::Yes(o) | Seen::NotYet(Ok(o)) =>
                        o["status"].as_str().unwrap_or("?").to_string(),
                    Seen::NotYet(Err(e)) => format!("{NOT_SEEN} ({e})"),
                }
            ),
        );
        let told = super::stops::cancels_kept(st, seen.id);
        step(
            told.is_some(),
            format!(
                "said with the stop: {}",
                told.as_deref().unwrap_or("nothing")
            ),
        );
        let left = c.confirm(
            || c.open_positions(),
            |ps| !ps.iter().any(|p| p.ticker == m.ticker),
        );
        step(
            matches!(left, Seen::Yes(_)),
            format!(
                "nothing held on {} now{}",
                m.ticker,
                if matches!(left, Seen::Yes(_)) {
                    String::new()
                } else {
                    format!(" ({NOT_SEEN}: 1 YES may still be held)")
                }
            ),
        );
        sold_said = Some(
            super::stops::sold_kept(st, seen.id).unwrap_or_else(|| "price not read yet".into()),
        );
    }
    let left = leave_nothing(
        door,
        st,
        &m.ticker,
        Some(mine_coid.as_str()),
        bought_coid.as_deref(),
        tick,
        &mut lines,
    );
    if !left.is_empty() {
        ok = false;
    }
    lines.push(format!(
        "left on Demo: {}",
        if left.is_empty() {
            "nothing".to_string()
        } else {
            left.join("; ")
        }
    ));
    let sold = sold_said.unwrap_or_else(|| "nothing".into());
    if ok {
        lines.push(format!(
            "ok: the watcher fired the stop, cancelled your resting 1¢ buy first, and sold: {sold}"
        ));
    } else {
        lines.push(format!(
            "FAIL: see the lines above; the stop's sale: {sold}"
        ));
    }
    Proof { ok, lines }
}

fn leave_nothing(
    door: &Door<'_>,
    st: &Store,
    ticker: &str,
    mine: Option<&str>,
    bought: Option<&str>,
    tick: &mut dyn FnMut(),
    lines: &mut Vec<String>,
) -> Vec<String> {
    let c = door.client();
    let mut left = vec![];
    if let Some(from) = bought {
        let stop_of = || {
            st.kalshi_stops(&[])
                .unwrap_or_default()
                .into_iter()
                .find(|s| s.from_order == from)
        };
        for _ in 0..WATCH_TICKS / 3 {
            if stop_of().is_none_or(|s| s.status != "firing") {
                break;
            }
            tick();
        }
        if let Some(s) = stop_of() {
            match s.status.as_str() {
                "armed" => {
                    if st
                        .kalshi_stop_move(s.id, "armed", "cancelled", None, "taken away by the proof")
                        .unwrap_or(false)
                    {
                        lines.push("cleanup: its stop was taken away".into());
                    } else {
                        left.push(format!(
                            "an armed stop on {ticker} (take it away on the Kalshi page: Stops, Cancel)"
                        ));
                    }
                }
                "firing" => left.push(format!(
                    "a stop on {ticker} still at its sale (the Kalshi page's Stops show how it ends)"
                )),
                _ => {}
            }
        }
    }
    if let Some(coid) = mine {
        if st
            .kalshi_order(coid)
            .ok()
            .flatten()
            .is_some_and(|r| matches!(r.status.as_str(), "unknown" | "sending"))
        {
            let _ = door.settle(coid);
        }
        let row = st.kalshi_order(coid).ok().flatten();
        match row.as_ref().and_then(|r| r.kalshi_order_id.clone()) {
            Some(id) => {
                let rests = |o: &serde_json::Value| super::state::status_of(o) == Some("resting");
                if c.order(&id).is_ok_and(|o| rests(&o)) {
                    let x = door.cancel(
                        &Resting {
                            order_id: id.clone(),
                            client_order_id: coid.to_string(),
                            ticker: ticker.to_string(),
                            book_side: "bid".into(),
                            yes_price_cents: 1.0,
                            remaining: 1.0,
                            filled: 0.0,
                            created: String::new(),
                            seen: true,
                        },
                        "demo_check",
                    );
                    lines.push(format!("cleanup: cancel of the 1¢ buy: {}", x.words));
                }
                let gone = c.confirm(
                    || c.order(&id),
                    |o| matches!(super::state::status_of(o), Some("canceled" | "executed")),
                );
                if !matches!(gone, Seen::Yes(_)) {
                    left.push(format!(
                        "the 1¢ YES buy may still rest on {ticker} (cancel it on the Kalshi page: Working orders, Cancel)"
                    ));
                }
            }
            None if row.as_ref().is_some_and(|r| {
                matches!(r.status.as_str(), "unknown" | "sending" | "resting")
            }) =>
            {
                left.push(format!(
                    "the 1¢ YES buy may rest on {ticker}: its answer was not clear and Kalshi's lists do not show it yet (cancel it on the Kalshi page if it shows)"
                ));
            }
            None => {}
        }
    }
    let held = c.confirm(
        || c.open_positions(),
        |ps| !ps.iter().any(|p| p.ticker == ticker),
    );
    match held {
        Seen::Yes(_) => {}
        Seen::NotYet(Ok(ps)) => {
            if let Some(shown) = ps.into_iter().find(|p| p.ticker == ticker) {
                let p = match door.sale_room(&shown, chrono::Utc::now()) {
                    Ok(p) => p,
                    Err(e) => {
                        left.push(format!(
                            "{} on {ticker}, not sold: {e}; sell it on the Kalshi page (Positions, Close)",
                            shown.held(shown.yes > 0.0)
                        ));
                        return left;
                    }
                };
                let n = p.held(p.yes > 0.0);
                if n < 1.0 {
                    left.push(format!(
                        "Kalshi's positions still show {} on {ticker}, and this program's own sale of the last two minutes covers it: nothing more was sold; look at Positions on the Kalshi page in a minute",
                        shown.held(shown.yes > 0.0)
                    ));
                    return left;
                }
                match super::stops::sale_order(&p, n, StopSale::Market)
                    .map(|checked| door.place(&checked, &new_coid(door.site()), "demo_check"))
                {
                    Ok(s) if s.ok && s.filled >= n => {
                        lines.push(format!("cleanup: what was held there was sold: {}", s.words))
                    }
                    Ok(s) => left.push(format!(
                        "{} held on {ticker} (its sale: {}; sell it on the Kalshi page: Positions, Close)",
                        n - s.filled,
                        s.words
                    )),
                    Err(e) => left.push(format!(
                        "{n} held on {ticker} ({e}; sell it on the Kalshi page: Positions, Close)"
                    )),
                }
            }
        }
        Seen::NotYet(Err(e)) => left.push(format!(
            "not known: Kalshi's positions could not be read ({e}); look at Positions for {ticker}"
        )),
    }
    left
}

fn row_id(st: &Store, coid: &str) -> Option<String> {
    st.kalshi_order(coid)
        .ok()
        .flatten()
        .and_then(|r| r.kalshi_order_id)
}

const SKIPPED_NO: &str = "no: ";

fn held_said(o: &serde_json::Value) -> String {
    let Some(m) = o.as_object() else {
        return "no order in Kalshi's answer".into();
    };
    let mut out: Vec<String> = m
        .iter()
        .filter(|(k, _)| {
            ["side", "action", "price", "count", "status", "type"]
                .iter()
                .any(|w| k.contains(w))
                && !k.contains("cost")
                && !k.contains("fee")
        })
        .map(|(k, v)| format!("{k} {}", v.as_str().map_or(v.to_string(), str::to_string)))
        .collect();
    out.sort();
    out.join(", ")
}

fn holds_no_buy(o: &serde_json::Value) -> bool {
    let word = |k: &str| o[k].as_str().unwrap_or("");
    let says_no = word("book_side") == "ask" || word("outcome_side") == "no";
    let says_yes = word("book_side") == "bid" || word("outcome_side") == "yes";
    let no_price = super::cents(&o["no_price_dollars"])
        .or_else(|| super::cents(&o["yes_price_dollars"]).map(|y| 100.0 - y));
    let one = |k: &str| (super::count(&o[k]) - 1.0).abs() < 1e-9;
    let read = Resting::from_json(o).map(|r| r.words());
    says_no
        && !says_yes
        && no_price.is_some_and(|p| (p - 1.0).abs() < 1e-9)
        && (one("initial_count_fp") || one("remaining_count_fp"))
        && word("status") == "resting"
        && read.as_deref() == Some("BUY NO 1 @ 1¢")
}

pub(crate) fn no_with(
    door: &Door<'_>,
    st: &Store,
    markets: &[Market],
    start: chrono::DateTime<chrono::Utc>,
    day: &str,
) -> Proof {
    let mut lines = vec![];
    let mut ok = true;
    let mut step = |good, what| mark(&mut lines, &mut ok, SKIPPED_NO, good, what);
    let c = door.client();
    let cash = c.balance().ok();
    let Some(m) = resting(markets, cash.as_ref()) else {
        step(
            false,
            format!(
                "no open market on an exchange that holds cash where a 1¢ bid would rest ({})",
                where_said(markets, cash.as_ref(), rests, "markets where it would")
            ),
        );
        return Proof { ok, lines };
    };
    let no_ask = m.yes_bid.map(|b| 100.0 - b);
    step(
        true,
        format!(
            "no on market {} (yes {} / {}; NO ask {})",
            m.ticker,
            m.yes_bid.map_or("no bid".into(), super::cents_word),
            m.yes_ask.map_or("no ask".into(), super::cents_word),
            no_ask.map_or("none".into(), super::cents_word)
        ),
    );
    if no_ask.is_some_and(|a| a <= 1.0) {
        step(
            false,
            format!(
                "{SKIPPED_NO}the NO ask on {} is 1¢, so a 1¢ NO buy would fill there; nothing was sent",
                m.ticker
            ),
        );
        return Proof { ok, lines };
    }
    let (held, resting_now) = match (c.open_positions(), door.resting_known()) {
        (Ok(p), Ok(r)) => (p, r),
        (Err(e), _) | (_, Err(e)) => {
            step(
                false,
                format!("what is held and resting could not be read ({e}); nothing was sent"),
            );
            return Proof { ok, lines };
        }
    };
    if held.iter().any(|p| p.ticker == m.ticker) || resting_now.iter().any(|o| o.ticker == m.ticker)
    {
        step(
            false,
            format!(
                "{SKIPPED_NO}something is held or resting on {} already; name a market with nothing on it; nothing was sent",
                m.ticker
            ),
        );
        return Proof { ok, lines };
    }
    let row = |coid: &str| store_row(st, coid);
    let buy = Ticket {
        ticker: m.ticker.clone(),
        action: Action::Buy,
        side: Side::No,
        count: 1,
        limit_cents: 1,
        slippage_cents: None,
        stop_cents: None,
        stop_kind: None,
        stop_floor_cents: None,
    };
    let placed = match checked_place(door, &buy, start, day) {
        Ok(s) => s,
        Err(e) => {
            step(
                false,
                format!("BUY 1 NO at 1¢ refused before it was sent: {e}"),
            );
            return Proof { ok, lines };
        }
    };
    let id = placed
        .order_id
        .clone()
        .or_else(|| {
            st.kalshi_order(&placed.client_order_id)
                .ok()
                .flatten()
                .and_then(|r| r.kalshi_order_id)
        })
        .unwrap_or_default();
    if !step(
        placed.status == "resting" && !id.is_empty(),
        format!(
            "BUY 1 NO at 1¢: {} ({})",
            placed.words,
            row(&placed.client_order_id)
        ),
    ) {
        if matches!(placed.status.as_str(), "unknown" | "sending" | "resting") {
            lines.push(format!(
                "it may rest on {} as a NO bid at 1¢: it is read back with the Kalshi page, never sent again; cancel it there (Working orders, Cancel) if it shows",
                m.ticker
            ));
        }
        return Proof { ok, lines };
    }
    let held_as = match c.confirm(|| c.order(&id), |o| o["status"] == "resting") {
        Seen::Yes(o) | Seen::NotYet(Ok(o)) => Some(o),
        Seen::NotYet(Err(e)) => {
            step(false, format!("read back: {NOT_SEEN} ({e})"));
            None
        }
    };
    if let Some(o) = &held_as {
        step(true, format!("Kalshi holds: {}", held_said(o)));
    }
    let mine = Resting {
        order_id: id.clone(),
        client_order_id: placed.client_order_id.clone(),
        ticker: m.ticker.clone(),
        book_side: "ask".into(),
        yes_price_cents: 99.0,
        remaining: 1.0,
        filled: 0.0,
        created: String::new(),
        seen: true,
    };
    let x = door.cancel(&mine, "demo_check");
    step(
        x.ok,
        format!("cancel: {} ({})", x.words, row(&x.client_order_id)),
    );
    let gone = match c.confirm(|| c.order(&id), |o| o["status"] == "canceled") {
        Seen::Yes(o) => (
            true,
            format!(
                "{} {}",
                o["status"].as_str().unwrap_or("?"),
                o["client_order_id"].as_str().unwrap_or("")
            ),
        ),
        Seen::NotYet(Ok(o)) => (
            false,
            format!(
                "{NOT_SEEN} as canceled: Kalshi's read still says {}; it may still rest at 1¢ NO on {}",
                o["status"].as_str().unwrap_or("?"),
                m.ticker
            ),
        ),
        Seen::NotYet(Err(e)) => (
            false,
            format!(
                "{NOT_SEEN} ({e}); it may still rest at 1¢ NO on {}",
                m.ticker
            ),
        ),
    };
    step(gone.0, format!("read back: {}", gone.1));
    match &held_as {
        Some(o) if holds_no_buy(o) && ok => {
            lines.push("ok: Kalshi holds it as a buy of 1 NO at 1¢".into());
        }
        Some(o) if holds_no_buy(o) => {
            lines.push(format!(
                "FAIL: Kalshi held it as a buy of 1 NO at 1¢, but its cancel is not shown done: it may still rest at 1¢ NO on {}; cancel it on the Kalshi page (Working orders, Cancel)",
                m.ticker
            ));
        }
        Some(o) => {
            ok = false;
            lines.push(format!(
                "FAIL: Kalshi holds it as {}; this program reads it as {}",
                held_said(o),
                Resting::from_json(o).map_or("nothing it knows".into(), |r| r.words())
            ));
        }
        None => {
            ok = false;
            lines.push(format!(
                "FAIL: Kalshi's read did not show the order ({NOT_SEEN}), so there is no verdict"
            ));
        }
    }
    Proof { ok, lines }
}

fn fill_price(fills: &[super::state::Fill], id: &str) -> Option<f64> {
    fills
        .iter()
        .filter(|f| !id.is_empty() && f.order_id == id)
        .filter(|f| f.yes_price_cents > 0.0 && f.yes_price_cents < 100.0)
        .map(|f| f.yes_price_cents)
        .min_by(f64::total_cmp)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::Fake;
    use crate::{Client, save_key};

    fn ed_pem() -> String {
        use ed25519_dalek::pkcs8::EncodePrivateKey as _;
        ed25519_dalek::SigningKey::from_bytes(&[7; 32])
            .to_pkcs8_pem(Default::default())
            .unwrap()
            .to_string()
    }

    #[test]
    fn the_proof_rests_reads_cancels_reads_and_with_fill_buys_and_sells() {
        let d = tempfile::tempdir().unwrap();
        save_key(
            d.path(),
            Site::Demo,
            "0b5d3c1e-1111-4222-8333-444455556666",
            &ed_pem(),
        )
        .unwrap();
        let st = Store::open(&d.path().join("s.db")).unwrap();
        let fake = Fake::start();
        fake.market("KXWIDE", 20.0, 40.0);
        fake.market("KXGOOD", 50.0, 52.0);
        fake.market_on("KXTENNIS", 50.0, 52.0, 3, 9000.0);
        fake.state.lock().unwrap().cash = Some(vec![(0, 100_000), (1, 0), (2, 0), (3, 0)]);
        let door = Door::with(Client::fake(d.path(), Site::Demo, &fake.base), &st, "key:t");
        let markets = door
            .client()
            .markets(&["KXWIDE".into(), "KXGOOD".into(), "KXTENNIS".into()])
            .unwrap();
        let only: Vec<Market> = markets
            .iter()
            .filter(|m| m.ticker == "KXTENNIS")
            .cloned()
            .collect();
        let p = run_with(&door, &st, false, &only, chrono::Utc::now(), "2026-11-30");
        assert!(
            !p.ok && p.lines.join("\n").contains(crate::NO_CASH),
            "{:#?}",
            p.lines
        );
        assert!(fake.posts().is_empty());
        let start = chrono::Utc::now() - chrono::Duration::hours(1);
        let p = run_with(&door, &st, true, &markets, start, "2026-11-30");
        assert!(p.ok, "{:#?}", p.lines);
        assert!(p.lines.iter().any(|l| l.contains("market KXGOOD")));
        let posts = fake.posts();
        assert_eq!(posts.len(), 3, "{posts:?}");
        assert_eq!(posts[0]["price"], "0.0100");
        assert_eq!(posts[0]["time_in_force"], "good_till_canceled");
        assert_eq!(posts[1]["price"], "0.5200");
        assert_eq!(posts[1]["ticker"], "KXGOOD");
        assert_eq!(posts[2]["reduce_only"], true);
        assert!(!p.lines.join("\n").contains("0b5d3c1e"));
    }

    #[test]
    fn the_proof_picks_the_busiest_two_sided_funded_market_or_takes_the_one_named() {
        let d = tempfile::tempdir().unwrap();
        save_key(
            d.path(),
            Site::Demo,
            "0b5d3c1e-1111-4222-8333-444455556666",
            &ed_pem(),
        )
        .unwrap();
        let st = Store::open(&d.path().join("s.db")).unwrap();
        let fake = Fake::start();
        fake.market_on("KXQUIET", 50.0, 52.0, 0, 10.0);
        fake.market_on("KXBUSY", 40.0, 43.0, 0, 500.0);
        fake.market_on("KXWIDE", 40.0, 44.0, 0, 9000.0);
        fake.market_on("KXNOBID", 0.0, 50.0, 0, 9000.0);
        fake.market_on("KXLOW", 5.0, 7.0, 0, 9000.0);
        fake.market_on("KXSHUT", 50.0, 52.0, 0, 9000.0);
        fake.state
            .lock()
            .unwrap()
            .markets
            .get_mut("KXSHUT")
            .unwrap()["status"] = serde_json::json!("closed");
        let door = Door::with(Client::fake(d.path(), Site::Demo, &fake.base), &st, "key:t");
        let all = door
            .client()
            .markets(
                &["KXQUIET", "KXBUSY", "KXWIDE", "KXNOBID", "KXLOW", "KXSHUT"].map(String::from),
            )
            .unwrap();
        assert_eq!(all.len(), 6);
        let cash = door.client().balance().ok();
        assert_eq!(liquid(&all, cash.as_ref()).unwrap().ticker, "KXBUSY");
        let one = vec![door.client().market("KXQUIET").unwrap()];
        let start = chrono::Utc::now() - chrono::Duration::hours(1);
        let p = run_with(&door, &st, false, &one, start, "2026-11-30");
        assert!(p.ok, "{:#?}", p.lines);
        assert!(p.lines.iter().any(|l| l.contains("market KXQUIET")));
        assert_eq!(fake.posts()[0]["ticker"], "KXQUIET");
        let wide = vec![door.client().market("KXWIDE").unwrap()];
        let p = run_with(&door, &st, false, &wide, start, "2026-11-30");
        assert!(p.ok, "{:#?}", p.lines);
        assert_eq!(fake.posts().len(), 2);
        let p = run_with(&door, &st, true, &wide, start, "2026-11-30");
        let text = p.lines.join("\n");
        assert!(!p.ok, "{text}");
        assert_eq!(text.matches("skip fill: KXWIDE is not open").count(), 1);
        assert!(!text.contains("FAIL"), "{text}");
        let posts = fake.posts();
        assert_eq!(posts.len(), 3, "{posts:?}");
        assert!(
            posts
                .iter()
                .all(|p| p["price"] == "0.0100" && p["time_in_force"] == "good_till_canceled")
        );
        fake.market_on("KXPENNY", 0.0, 1.0, 0, 9000.0);
        let penny = vec![door.client().market("KXPENNY").unwrap()];
        let p = run_with(&door, &st, true, &penny, start, "2026-11-30");
        assert!(!p.ok && p.lines.join(" ").contains("would not rest there"));
        assert_eq!(fake.posts().len(), 3);
    }

    #[test]
    fn the_plain_leg_needs_no_tight_market_and_a_fill_with_none_is_skipped_in_one_line() {
        let d = tempfile::tempdir().unwrap();
        save_key(
            d.path(),
            Site::Demo,
            "0b5d3c1e-1111-4222-8333-444455556666",
            &ed_pem(),
        )
        .unwrap();
        let st = Store::open(&d.path().join("s.db")).unwrap();
        let fake = Fake::start();
        fake.market_on("KXWIDE", 20.0, 45.0, 0, 30.0);
        fake.market_on("KXNOASK", 3.0, 0.0, 0, 900.0);
        fake.market_on("KXPENNY", 0.0, 1.0, 0, 9000.0);
        for i in 0..7 {
            fake.market_on(&format!("KXTENNIS{i}"), 50.0, 52.0, 3, 9000.0);
        }
        fake.state.lock().unwrap().cash = Some(vec![(0, 10_000), (1, 0), (2, 0), (3, 0)]);
        let door = Door::with(Client::fake(d.path(), Site::Demo, &fake.base), &st, "key:t");
        let names: Vec<String> = fake.state.lock().unwrap().markets.keys().cloned().collect();
        let markets = door.client().markets(&names).unwrap();
        assert_eq!(markets.len(), 10);
        let start = chrono::Utc::now() - chrono::Duration::hours(1);
        let p = run_with(&door, &st, false, &markets, start, "2026-11-30");
        let text = p.lines.join("\n");
        assert!(p.ok, "{text}");
        assert!(text.contains("market KXNOASK (yes 3¢ / no ask, exchange 0)"));
        assert_eq!(text.matches("ok   read back:").count(), 2, "{text}");
        assert_eq!(fake.posts().len(), 1);
        let p = run_with(&door, &st, true, &markets, start, "2026-11-30");
        let text = p.lines.join("\n");
        assert!(!p.ok, "{text}");
        assert_eq!(text.matches("ok   read back:").count(), 2, "{text}");
        assert!(
            text.contains(
                "skip fill: no open market on an exchange that holds cash with both sides quoted between 10¢ and 90¢ and a spread of 3¢ or less (cash: exchange 0 $100.00; tight markets: exchange 3: 7)"
            ),
            "{text}"
        );
        assert!(!text.contains("FAIL"), "{text}");
        let posts = fake.posts();
        assert_eq!(posts.len(), 2, "{posts:?}");
        assert!(posts.iter().all(|p| p["ticker"] == "KXNOASK"));
        assert!(door.client().resting().unwrap().is_empty());
        fake.state.lock().unwrap().cash = Some(vec![(0, 0), (1, 10_000), (2, 0), (3, 0)]);
        let p = run_with(&door, &st, true, &markets, start, "2026-11-30");
        let text = p.lines.join("\n");
        assert!(!p.ok, "{text}");
        assert!(
            text.contains(
                "FAIL no open market on an exchange that holds cash where a 1¢ YES bid would rest (cash: exchange 1 $100.00; markets where it would: exchange 0: 2, exchange 3: 7)"
            ),
            "{text}"
        );
        assert_eq!(fake.posts().len(), 2);
    }

    #[test]
    fn the_command_reads_fill_stop_perps_and_a_ticker_in_any_order() {
        let w = |s: &str| s.split_whitespace().map(String::from).collect::<Vec<_>>();
        assert_eq!(
            asked(&w("")),
            Asked {
                fill: Leg::Plain,
                perps: false,
                ticker: None
            }
        );
        for words in ["--fill kxfed-26", "kxfed-26 --fill"] {
            assert_eq!(
                asked(&w(words)),
                Asked {
                    fill: Leg::Fill,
                    perps: false,
                    ticker: Some("KXFED-26".into())
                }
            );
        }
        assert!(asked(&w("--perps")).perps && asked(&w("--perps")).fill == Leg::Plain);
        assert_eq!(
            asked(&w("--stop")),
            Asked {
                fill: Leg::Stop,
                perps: false,
                ticker: None
            }
        );
        for words in [
            "--stop kxfed-26",
            "kxfed-26 --stop",
            "--fill --stop kxfed-26",
        ] {
            assert_eq!(
                asked(&w(words)),
                Asked {
                    fill: Leg::Stop,
                    perps: false,
                    ticker: Some("KXFED-26".into())
                }
            );
        }
    }

    fn stop_world() -> (tempfile::TempDir, Store, Fake) {
        let d = tempfile::tempdir().unwrap();
        save_key(
            d.path(),
            Site::Demo,
            "0b5d3c1e-1111-4222-8333-444455556666",
            &ed_pem(),
        )
        .unwrap();
        let st = Store::open(&d.path().join("s.db")).unwrap();
        let fake = Fake::start();
        fake.market("KXGOOD", 50.0, 52.0);
        (d, st, fake)
    }

    fn stop_leg(d: &tempfile::TempDir, st: &Store, fake: &Fake) -> Proof {
        let door = Door::with(Client::fake(d.path(), Site::Demo, &fake.base), st, "key:t");
        let markets = door.client().markets(&["KXGOOD".into()]).unwrap();
        let start = chrono::Utc::now() - chrono::Duration::hours(1);
        stop_with(&door, st, &markets, start, "2026-11-30")
    }

    fn reduce_leg(d: &tempfile::TempDir, st: &Store, fake: &Fake) -> Proof {
        reduce_side(d, st, fake, Side::Yes)
    }

    fn reduce_side(d: &tempfile::TempDir, st: &Store, fake: &Fake, side: Side) -> Proof {
        let door = Door::with(Client::fake(d.path(), Site::Demo, &fake.base), st, "key:t");
        let markets = door.client().markets(&["KXGOOD".into()]).unwrap();
        let start = chrono::Utc::now() - chrono::Duration::hours(1);
        reduce_with(&door, &markets, start, "2026-11-30", side)
    }

    fn book_of(yes: f64, no: f64) -> serde_json::Value {
        serde_json::json!({"orderbook_fp": {
            "yes_dollars": [["0.5000", format!("{yes:.2}")]],
            "no_dollars": [["0.4800", format!("{no:.2}")]]}})
    }

    fn with_book(fake: &Fake, yes: f64, no: f64) {
        fake.state
            .lock()
            .unwrap()
            .books
            .insert("KXGOOD".into(), book_of(yes, no));
    }

    #[test]
    fn the_reduce_leg_passes_when_kalshi_caps_a_reduce_only_sale_at_what_is_held() {
        let (d, st, fake) = stop_world();
        with_book(&fake, 5.0, 5.0);
        let p = reduce_leg(&d, &st, &fake);
        let text = p.lines.join("\n");
        assert!(p.ok, "{text}");
        let posts = fake.posts();
        assert_eq!(posts.len(), 2, "{posts:?}");
        assert_eq!(
            (
                posts[1]["count"].as_str(),
                posts[1]["price"].as_str(),
                posts[1]["time_in_force"].as_str(),
                posts[1]["reduce_only"].as_bool()
            ),
            (
                Some("2.00"),
                Some("0.0100"),
                Some("immediate_or_cancel"),
                Some(true)
            )
        );
        assert!(
            text.contains("Kalshi sold 1 of the 2 asked and holds nothing on KXGOOD now"),
            "{text}"
        );
        assert!(text.contains("left on Demo: nothing"), "{text}");
        assert_eq!(
            p.lines.last().unwrap(),
            "ok: Kalshi's cap was shown: a reduce-only sale of 2 YES with 1 held and 5 bid sold only the 1 held"
        );
        assert_eq!(asked(&["--reduce".into()]).fill, Leg::Reduce);
    }

    #[test]
    fn the_reduce_leg_never_passes_on_a_market_where_fewer_than_2_are_bid() {
        let (d, st, fake) = stop_world();
        with_book(&fake, 1.0, 5.0);
        let p = reduce_leg(&d, &st, &fake);
        let text = p.lines.join("\n");
        assert!(!p.ok, "{text}");
        assert!(
            text.contains("skip reduce: no open market")
                && text.contains("at least 2 bid for YES")
                && text.contains("books read: KXGOOD 1 bid"),
            "{text}"
        );
        assert!(fake.posts().is_empty(), "nothing is sent");
        let (d, st, fake) = stop_world();
        let p = reduce_leg(&d, &st, &fake);
        assert!(!p.ok && fake.posts().is_empty(), "{:?}", p.lines);
    }

    #[test]
    fn the_reduce_leg_fails_when_fewer_than_2_are_bid_just_before_its_sale_and_sends_no_sale_of_2()
    {
        let (d, st, fake) = stop_world();
        with_book(&fake, 1.0, 5.0);
        fake.state.lock().unwrap().books_next = vec![book_of(5.0, 5.0)];
        let p = reduce_leg(&d, &st, &fake);
        let text = p.lines.join("\n");
        assert!(!p.ok, "{text}");
        assert!(
            text.contains(
                "FAIL the cap was not shown: 1 bid for YES in the book just before the sale, fewer than the 2 asked; the sale of 2 was not sent"
            ),
            "{text}"
        );
        let posts = fake.posts();
        assert_eq!(posts.len(), 2, "{posts:?}");
        assert_eq!(posts[1]["count"].as_str(), Some("1.00"));
        assert!(text.contains("left on Demo: nothing"), "{text}");
        assert_eq!(p.lines.last().unwrap(), "FAIL: see the lines above");
    }

    #[test]
    fn the_reduce_no_leg_asks_the_same_of_a_no_position_where_2_or_more_no_are_bid() {
        assert_eq!(asked(&["--reduce-no".into()]).fill, Leg::ReduceNo);
        let (d, st, fake) = stop_world();
        with_book(&fake, 5.0, 4.0);
        let p = reduce_side(&d, &st, &fake, Side::No);
        let text = p.lines.join("\n");
        assert!(p.ok, "{text}");
        let posts = fake.posts();
        assert_eq!(posts.len(), 2, "{posts:?}");
        assert_eq!(
            (posts[0]["side"].as_str(), posts[0]["price"].as_str()),
            (Some("ask"), Some("0.5000"))
        );
        assert_eq!(
            (
                posts[1]["side"].as_str(),
                posts[1]["count"].as_str(),
                posts[1]["price"].as_str(),
                posts[1]["reduce_only"].as_bool()
            ),
            (Some("bid"), Some("2.00"), Some("0.9900"), Some(true))
        );
        assert_eq!(
            p.lines.last().unwrap(),
            "ok: Kalshi's cap was shown: a reduce-only sale of 2 NO with 1 held and 4 bid sold only the 1 held"
        );
        let (d, st, fake) = stop_world();
        with_book(&fake, 5.0, 1.0);
        let p = reduce_side(&d, &st, &fake, Side::No);
        assert!(!p.ok && fake.posts().is_empty(), "{:?}", p.lines);
        let (d, st, fake) = stop_world();
        with_book(&fake, 5.0, 4.0);
        fake.state.lock().unwrap().reduce_not_capped = true;
        let p = reduce_side(&d, &st, &fake, Side::No);
        let text = p.lines.join("\n");
        assert!(!p.ok, "{text}");
        assert!(
            text.contains("FAIL Kalshi sold more than was held: 1 YES is held on KXGOOD now"),
            "{text}"
        );
    }

    #[test]
    fn the_reduce_leg_fails_loudly_when_kalshi_sells_more_than_is_held_and_sells_nothing_more() {
        let (d, st, fake) = stop_world();
        with_book(&fake, 5.0, 5.0);
        fake.state.lock().unwrap().reduce_not_capped = true;
        let p = reduce_leg(&d, &st, &fake);
        let text = p.lines.join("\n");
        assert!(!p.ok, "{text}");
        assert!(
            text.contains("FAIL Kalshi sold more than was held: 1 NO is held on KXGOOD now"),
            "{text}"
        );
        assert!(
            text.contains("left on Demo: Kalshi's positions still show 1"),
            "{text}"
        );
        assert_eq!(fake.posts().len(), 2);
        assert_eq!(p.lines.last().unwrap(), "FAIL: see the lines above");
    }

    #[test]
    fn the_stop_leg_buys_one_and_sells_it_exactly_as_an_at_market_stop_does_and_passes_at_the_bid()
    {
        let (d, st, fake) = stop_world();
        let p = stop_leg(&d, &st, &fake);
        let text = p.lines.join("\n");
        assert!(p.ok, "{text}");
        assert!(
            text.contains("ok   bid seen before the sale: 50¢"),
            "{text}"
        );
        assert!(text.contains("ok   the sale filled at 50¢"), "{text}");
        assert_eq!(p.lines.last().unwrap(), "ok: filled at the bid", "{text}");
        let posts = fake.posts();
        assert_eq!(posts.len(), 2, "{posts:?}");
        assert_eq!(
            (
                posts[0]["side"].as_str(),
                posts[0]["price"].as_str(),
                posts[0]["count"].as_str(),
                posts[0]["time_in_force"].as_str(),
                posts[0]["reduce_only"].as_bool()
            ),
            (
                Some("bid"),
                Some("0.5200"),
                Some("1.00"),
                Some("immediate_or_cancel"),
                None
            )
        );
        assert_eq!(
            (
                posts[1]["side"].as_str(),
                posts[1]["price"].as_str(),
                posts[1]["count"].as_str(),
                posts[1]["time_in_force"].as_str(),
                posts[1]["reduce_only"].as_bool()
            ),
            (
                Some("ask"),
                Some("0.0100"),
                Some("1.00"),
                Some("immediate_or_cancel"),
                Some(true)
            )
        );
        let door = Door::with(Client::fake(d.path(), Site::Demo, &fake.base), &st, "key:t");
        assert!(st.kalshi_stops(&[]).unwrap().is_empty());
        assert!(door.client().resting().unwrap().is_empty());
        assert!(door.client().open_positions().unwrap().is_empty());
        let sale = posts[1].clone();
        let (d, st, fake) = stop_world();
        let door = Door::with(Client::fake(d.path(), Site::Demo, &fake.base), &st, "key:t");
        fake.hold("KXGOOD", 1.0);
        st.kalshi_add_stop(&store::KalshiStop {
            id: 0,
            site: "demo".into(),
            account: "key:t".into(),
            product: "prediction".into(),
            ticker: "KXGOOD".into(),
            side: "yes".into(),
            count: 1.0,
            stop_cents: 60.0,
            slippage_cents: StopSale::Market.kept(),
            from_order: String::new(),
            status: String::new(),
            order_coid: None,
            detail: String::new(),
            created_at: String::new(),
            updated_at: String::new(),
        })
        .unwrap();
        let mut readings = crate::stops::Readings::default();
        let mut out = crate::stops::Looked::default();
        let t0 = chrono::Utc::now();
        for secs in [0, 10] {
            let all = st.kalshi_stops(&["armed"]).unwrap();
            let at = t0 + chrono::Duration::seconds(secs);
            crate::stops::look_with(&door, &st, &all, &mut readings, at, &mut out);
        }
        let posts = fake.posts();
        assert_eq!(posts.len(), 1, "{out:?}");
        let body = |mut b: serde_json::Value| {
            b.as_object_mut().unwrap().remove("client_order_id");
            b
        };
        assert_eq!(body(sale), body(posts[0].clone()));
    }

    #[test]
    fn the_stop_leg_fails_when_the_sale_fills_under_the_bid_it_saw() {
        let (d, st, fake) = stop_world();
        fake.state.lock().unwrap().fills_at_own_price = true;
        let p = stop_leg(&d, &st, &fake);
        let text = p.lines.join("\n");
        assert!(!p.ok, "{text}");
        assert!(text.contains("ok   the sale filled at 1¢"), "{text}");
        assert_eq!(
            p.lines.last().unwrap(),
            "FAIL: filled at 1¢ with the bid at 50¢",
            "{text}"
        );
        assert_eq!(fake.posts().len(), 2);
    }

    #[test]
    fn a_fill_that_names_no_order_is_never_read_as_the_sales_price() {
        let fill = |order: &str, price: f64| crate::state::Fill {
            fill_id: "f".into(),
            order_id: order.into(),
            ticker: "KXGOOD".into(),
            yes_count: -1.0,
            yes_price_cents: price,
            fee_cents: 0.0,
            at: chrono::Utc::now(),
        };
        let fills = [fill("", 12.0), fill("o-1", 50.0), fill("o-1", 0.0)];
        assert_eq!(fill_price(&fills, "o-1"), Some(50.0));
        assert_eq!(fill_price(&fills, ""), None);
        assert_eq!(fill_price(&fills, "o-2"), None);
    }

    #[test]
    fn the_stop_leg_says_what_is_left_and_sells_nothing_more_when_it_cannot_finish() {
        let (d, st, fake) = stop_world();
        fake.state.lock().unwrap().asks_fill_at_most = Some(0.0);
        let p = stop_leg(&d, &st, &fake);
        let text = p.lines.join("\n");
        assert!(!p.ok, "{text}");
        assert!(
            text.contains("FAIL the sale an at-market stop sends:"),
            "{text}"
        );
        assert_eq!(
            p.lines.last().unwrap(),
            "1 YES on KXGOOD is still held; nothing more is sold",
            "{text}"
        );
        assert!(!text.contains("filled at the bid"), "{text}");
        assert_eq!(fake.posts().len(), 2);
        let (d, st, fake) = stop_world();
        fake.state.lock().unwrap().positions_lag = true;
        let p = stop_leg(&d, &st, &fake);
        let text = p.lines.join("\n");
        assert!(!p.ok, "{text}");
        assert!(
            text.contains(
                "not seen yet among Kalshi's positions; 1 YES on KXGOOD is held and not sold"
            ),
            "{text}"
        );
        assert_eq!(fake.posts().len(), 1);
        let (d, st, fake) = stop_world();
        fake.state.lock().unwrap().reads_lag = true;
        let p = stop_leg(&d, &st, &fake);
        let text = p.lines.join("\n");
        assert!(!p.ok, "{text}");
        assert!(
            text.contains("its price is not seen yet among Kalshi's fills, so there is no verdict"),
            "{text}"
        );
        assert!(
            !text.contains("filled at the bid") && !text.contains("FAIL: filled"),
            "{text}"
        );
        assert_eq!(fake.posts().len(), 2);
    }

    #[test]
    fn the_stop_leg_is_skipped_in_one_line_without_a_tight_market_with_nothing_on_it() {
        let (d, st, fake) = stop_world();
        fake.market("KXGOOD", 40.0, 44.0);
        let p = stop_leg(&d, &st, &fake);
        assert!(!p.ok, "{:#?}", p.lines);
        assert_eq!(p.lines.len(), 1, "{:#?}", p.lines);
        assert!(
            p.lines[0].starts_with(
                "skip stop: KXGOOD is not open on an exchange that holds cash with both sides quoted between 10¢ and 90¢ and a spread of 3¢ or less"
            ),
            "{:#?}",
            p.lines
        );
        assert!(fake.posts().is_empty());
        let (d, st, fake) = stop_world();
        fake.hold("KXGOOD", 3.0);
        let p = stop_leg(&d, &st, &fake);
        assert!(!p.ok, "{:#?}", p.lines);
        assert_eq!(p.lines.len(), 1, "{:#?}", p.lines);
        assert!(
            p.lines[0].starts_with("skip stop: something is held or resting on KXGOOD already"),
            "{:#?}",
            p.lines
        );
        assert!(fake.posts().is_empty());
    }

    fn no_leg(d: &tempfile::TempDir, st: &Store, fake: &Fake) -> Proof {
        let door = Door::with(Client::fake(d.path(), Site::Demo, &fake.base), st, "key:t");
        let markets = door.client().markets(&["KXGOOD".into()]).unwrap();
        let start = chrono::Utc::now() - chrono::Duration::hours(1);
        no_with(&door, st, &markets, start, "2026-11-30")
    }

    #[test]
    fn the_no_leg_sends_what_the_ticket_sends_for_buy_1_no_at_1c_reads_it_back_and_cancels_it() {
        let (d, st, fake) = stop_world();
        let p = no_leg(&d, &st, &fake);
        let text = p.lines.join("\n");
        assert!(p.ok, "{text}");
        let posts = fake.posts();
        assert_eq!(posts.len(), 1, "{posts:?}");
        let o = &posts[0];
        assert_eq!(
            (&o["side"], &o["price"], &o["count"], &o["time_in_force"]),
            (
                &serde_json::json!("ask"),
                &serde_json::json!("0.9900"),
                &serde_json::json!("1.00"),
                &serde_json::json!("good_till_canceled")
            ),
            "{o}"
        );
        assert!(o["action"].is_null() && o["reduce_only"].is_null(), "{o}");
        let t = Ticket {
            ticker: "KXGOOD".into(),
            action: Action::Buy,
            side: Side::No,
            count: 1,
            limit_cents: 1,
            slippage_cents: None,
            stop_cents: None,
            stop_kind: None,
            stop_floor_cents: None,
        };
        let mut want = t.body("x");
        want["client_order_id"] = o["client_order_id"].clone();
        assert_eq!(o, &want);
        assert!(text.contains("ok   Kalshi holds: "), "{text}");
        for f in [
            "book_side ask",
            "outcome_side no",
            "no_price_dollars 0.0100",
            "yes_price_dollars 0.9900",
            "initial_count_fp 1.00",
            "status resting",
        ] {
            assert!(text.contains(f), "{f}: {text}");
        }
        assert!(text.contains("ok   cancel:"), "{text}");
        assert!(text.contains("ok   read back: canceled"), "{text}");
        assert_eq!(
            p.lines.last().unwrap(),
            "ok: Kalshi holds it as a buy of 1 NO at 1¢"
        );
        let log = fake.state.lock().unwrap().log.clone();
        assert_eq!(log.iter().filter(|l| l.0 == "DELETE").count(), 1);
        assert!(
            log.iter()
                .all(|l| ["GET", "POST", "DELETE"].contains(&l.0.as_str()))
        );
        let door = Door::with(Client::fake(d.path(), Site::Demo, &fake.base), &st, "key:t");
        assert!(door.client().resting().unwrap().is_empty());
        assert!(st.kalshi_stops(&[]).unwrap().is_empty());
    }

    #[test]
    fn the_no_leg_never_ends_ok_over_a_cancel_not_shown_done() {
        let (d, st, fake) = stop_world();
        fake.state.lock().unwrap().cancels_500 = true;
        let p = no_leg(&d, &st, &fake);
        let text = p.lines.join("\n");
        assert!(!p.ok, "{text}");
        assert!(text.contains("FAIL cancel:"), "{text}");
        let last = p.lines.last().unwrap();
        assert!(
            last.starts_with("FAIL: Kalshi held it as a buy of 1 NO at 1¢, but its cancel is not shown done: it may still rest at 1¢ NO on KXGOOD; cancel it on the Kalshi page"),
            "{text}"
        );
    }

    #[test]
    fn the_no_leg_cancels_an_order_whose_unclear_answer_reads_back_as_resting() {
        let (d, st, fake) = stop_world();
        fake.state.lock().unwrap().create_then_500 = true;
        let p = no_leg(&d, &st, &fake);
        let text = p.lines.join("\n");
        assert!(p.ok, "{text}");
        let log = fake.state.lock().unwrap().log.clone();
        assert_eq!(log.iter().filter(|l| l.0 == "POST").count(), 1);
        assert_eq!(log.iter().filter(|l| l.0 == "DELETE").count(), 1);
        assert_eq!(
            p.lines.last().unwrap(),
            "ok: Kalshi holds it as a buy of 1 NO at 1¢"
        );
        let door = Door::with(Client::fake(d.path(), Site::Demo, &fake.base), &st, "key:t");
        assert!(door.client().resting().unwrap().is_empty());
    }

    #[test]
    fn the_no_leg_fails_when_kalshi_holds_the_order_another_way_and_still_cancels_it() {
        let (d, st, fake) = stop_world();
        fake.state.lock().unwrap().orders_held_as =
            Some(serde_json::json!({"action": "buy", "side": "yes"}));
        let p = no_leg(&d, &st, &fake);
        let text = p.lines.join("\n");
        assert!(!p.ok, "{text}");
        let last = p.lines.last().unwrap();
        assert!(last.starts_with("FAIL: Kalshi holds it as "), "{text}");
        assert!(
            last.contains("action buy") && last.contains("side yes"),
            "{text}"
        );
        assert!(
            last.ends_with("this program reads it as BUY YES 1 @ 99¢"),
            "{text}"
        );
        assert!(text.contains("ok   cancel:"), "{text}");
        assert_eq!(fake.posts().len(), 1);
    }

    #[test]
    fn the_no_leg_is_skipped_in_one_line_where_a_1c_no_would_fill_or_something_is_there() {
        let (d, st, fake) = stop_world();
        fake.market("KXGOOD", 99.0, 100.0);
        let p = no_leg(&d, &st, &fake);
        assert!(!p.ok);
        assert!(
            p.lines
                .iter()
                .any(|l| l.starts_with("skip no: the NO ask on KXGOOD is 1¢")),
            "{:#?}",
            p.lines
        );
        fake.market("KXGOOD", 50.0, 52.0);
        fake.hold("KXGOOD", 1.0);
        let p = no_leg(&d, &st, &fake);
        assert!(
            p.lines
                .iter()
                .any(|l| l.starts_with("skip no: something is held or resting on KXGOOD")),
            "{:#?}",
            p.lines
        );
        assert!(fake.posts().is_empty());
    }

    #[test]
    fn the_no_leg_is_refused_on_live_before_anything_is_read() {
        let (d, st, fake) = stop_world();
        crate::fake::point(d.path(), &fake.base);
        crate::choose_site(&st, Site::Live).unwrap();
        let p = run(
            d.path(),
            &st,
            Leg::No,
            None,
            chrono::Utc::now(),
            "2026-11-30",
        );
        assert!(!p.ok);
        assert_eq!(p.lines.len(), 1);
        assert!(p.lines[0].starts_with("refused: the site in use is Live"));
        assert!(fake.state.lock().unwrap().log.is_empty());
        let w = |s: &str| s.split_whitespace().map(String::from).collect::<Vec<_>>();
        assert_eq!(asked(&w("--no")).fill, Leg::No);
        assert_eq!(
            asked(&w("kxgood --no")),
            Asked {
                fill: Leg::No,
                perps: false,
                ticker: Some("KXGOOD".into())
            }
        );
        assert_eq!(asked(&w("--no --fill")).fill, Leg::No);
        assert_eq!(asked(&w("--no --stop")).fill, Leg::Stop);
    }

    fn watch_leg(d: &tempfile::TempDir, st: &Store, fake: &Fake, fire: bool) -> Proof {
        let door = Door::with(Client::fake(d.path(), Site::Demo, &fake.base), st, "key:t");
        let markets = door.client().markets(&["KXGOOD".into()]).unwrap();
        let start = chrono::Utc::now() - chrono::Duration::hours(1);
        let mut readings = crate::stops::Readings::default();
        let t0 = chrono::Utc::now();
        let mut k = 0;
        let mut late: Option<Vec<(String, Option<String>)>> = None;
        let mut hidden = false;
        let mut tick = || {
            if let Some(marks) = late.take() {
                for (key, v) in marks {
                    st.set_mark(&key, v.as_deref()).unwrap();
                }
                return;
            }
            if fire {
                let all = st.kalshi_stops(&["armed", "firing"]).unwrap();
                let mut out = crate::stops::Looked::default();
                let at = t0 + chrono::Duration::seconds(10 * k);
                crate::stops::look_with(&door, st, &all, &mut readings, at, &mut out);
                k += 1;
                if let Some(s) = st
                    .kalshi_stops(&["fired"])
                    .unwrap()
                    .first()
                    .filter(|_| !hidden)
                {
                    hidden = true;
                    let keys = [
                        format!("kalshi_stop_cancels.{}", s.id),
                        format!("kalshi_stop_sales.{}", s.id),
                    ];
                    let marks: Vec<(String, Option<String>)> = keys
                        .into_iter()
                        .map(|key| {
                            let v = st.mark(&key).unwrap();
                            st.set_mark(&key, None).unwrap();
                            (key, v)
                        })
                        .collect();
                    late = Some(marks);
                }
            }
        };
        watch_with(&door, st, &markets, start, "2026-11-30", &mut tick)
    }

    #[test]
    fn the_watch_leg_arms_a_real_stop_and_passes_when_the_watcher_cancels_the_1c_buy_then_sells() {
        let (d, st, fake) = stop_world();
        fake.state.lock().unwrap().self_trade = true;
        let p = watch_leg(&d, &st, &fake, true);
        let text = p.lines.join("\n");
        assert!(p.ok, "{text}");
        let log: Vec<(String, String, serde_json::Value)> = fake.state.lock().unwrap().log.clone();
        let writes: Vec<&(String, String, serde_json::Value)> =
            log.iter().filter(|l| l.0 != "GET").collect();
        assert_eq!(writes.len(), 4, "{writes:?}");
        assert_eq!(
            (
                writes[0].0.as_str(),
                &writes[0].2["price"],
                &writes[0].2["time_in_force"]
            ),
            (
                "POST",
                &serde_json::json!("0.0100"),
                &serde_json::json!("good_till_canceled")
            )
        );
        assert_eq!(writes[1].2["price"], "0.5200");
        assert_eq!(writes[2].0, "DELETE");
        assert_eq!(
            (&writes[3].2["price"], &writes[3].2["reduce_only"]),
            (&serde_json::json!("0.0100"), &serde_json::json!(true))
        );
        assert!(text.contains("ok   the watcher's stop: fired"), "{text}");
        assert!(
            text.contains("ok   the stop cancelled your 1¢ buy before its sale"),
            "{text}"
        );
        assert!(
            p.lines
                .last()
                .unwrap()
                .starts_with("ok: the watcher fired the stop, cancelled your resting 1¢ buy first, and sold: sold 1 at 50¢"),
            "{text}"
        );
        let door = Door::with(Client::fake(d.path(), Site::Demo, &fake.base), &st, "key:t");
        assert!(door.client().resting().unwrap().is_empty());
        assert!(door.client().open_positions().unwrap().is_empty());
    }

    #[test]
    fn the_watch_leg_leaves_nothing_when_the_watcher_does_not_fire() {
        let (d, st, fake) = stop_world();
        let p = watch_leg(&d, &st, &fake, false);
        let text = p.lines.join("\n");
        assert!(!p.ok, "{text}");
        assert!(
            text.contains("FAIL the watcher did not fire the stop in 90 seconds"),
            "{text}"
        );
        assert_eq!(st.kalshi_stops(&["cancelled"]).unwrap().len(), 1);
        let door = Door::with(Client::fake(d.path(), Site::Demo, &fake.base), &st, "key:t");
        assert!(door.client().resting().unwrap().is_empty());
        assert!(door.client().open_positions().unwrap().is_empty());
        assert!(text.contains("cleanup: its stop was taken away"), "{text}");
        assert!(text.contains("cleanup: cancel of the 1¢ buy"), "{text}");
        assert!(
            text.contains("cleanup: what was held there was sold"),
            "{text}"
        );
        assert!(text.contains("left on Demo: nothing"), "{text}");
    }

    #[test]
    fn the_watch_leg_takes_away_the_stop_of_a_buy_whose_answer_was_not_clear_and_leaves_nothing() {
        let (d, st, fake) = stop_world();
        let door = Door::with(Client::fake(d.path(), Site::Demo, &fake.base), &st, "key:t");
        let markets = door.client().markets(&["KXGOOD".into()]).unwrap();
        let start = chrono::Utc::now() - chrono::Duration::hours(1);
        {
            let mut f = fake.state.lock().unwrap();
            f.create_500_after = Some(1);
            f.reads_lag = true;
        }
        let mut tick = || {};
        let p = watch_with(&door, &st, &markets, start, "2026-11-30", &mut tick);
        fake.state.lock().unwrap().reads_lag = false;
        let text = p.lines.join("\n");
        assert!(!p.ok, "{text}");
        assert!(text.contains("cleanup: its stop was taken away"), "{text}");
        assert!(text.contains("left on Demo: nothing"), "{text}");
        assert!(st.kalshi_stops(&["armed"]).unwrap().is_empty());
        assert!(door.client().resting().unwrap().is_empty());
        assert!(door.client().open_positions().unwrap().is_empty());
    }

    #[test]
    fn the_watch_leg_never_sells_again_what_the_watcher_sold_while_kalshis_positions_lag() {
        let (d, st, fake) = stop_world();
        let door = Door::with(Client::fake(d.path(), Site::Demo, &fake.base), &st, "key:t");
        let markets = door.client().markets(&["KXGOOD".into()]).unwrap();
        let start = chrono::Utc::now() - chrono::Duration::hours(1);
        let mut readings = crate::stops::Readings::default();
        let t0 = chrono::Utc::now();
        let mut k = 0;
        let mut tick = || {
            fake.state.lock().unwrap().lag_reads = u32::MAX;
            let all = st.kalshi_stops(&["armed", "firing"]).unwrap();
            let mut out = crate::stops::Looked::default();
            let at = t0 + chrono::Duration::seconds(10 * k);
            crate::stops::look_with(&door, &st, &all, &mut readings, at, &mut out);
            k += 1;
        };
        let p = watch_with(&door, &st, &markets, start, "2026-11-30", &mut tick);
        let text = p.lines.join("\n");
        let sales = fake
            .posts()
            .into_iter()
            .filter(|b| b["reduce_only"] == true)
            .count();
        assert_eq!(sales, 1, "{text}");
        assert!(
            text.contains("this program's own sale of the last two minutes covers it"),
            "{text}"
        );
    }

    #[test]
    fn the_watch_leg_never_sells_over_a_stop_at_its_sale_at_the_last_second() {
        let (d, st, fake) = stop_world();
        let door = Door::with(Client::fake(d.path(), Site::Demo, &fake.base), &st, "key:t");
        let markets = door.client().markets(&["KXGOOD".into()]).unwrap();
        let start = chrono::Utc::now() - chrono::Duration::hours(1);
        let mut n = 0;
        let mut tick = || {
            n += 1;
            let Some(s) = st
                .kalshi_stops(&["armed", "firing"])
                .unwrap()
                .first()
                .cloned()
            else {
                return;
            };
            if n == WATCH_TICKS as i32 {
                st.kalshi_stop_move(s.id, "armed", "firing", None, "the bid reached the stop")
                    .unwrap();
            }
            if n == WATCH_TICKS as i32 + 3 {
                let pos = door.client().open_positions().unwrap().remove(0);
                let c = crate::stops::sale_order(&pos, 1.0, StopSale::Market).unwrap();
                door.place(&c, &new_coid(Site::Demo), "stop");
                st.kalshi_stop_move(s.id, "firing", "fired", None, "fired")
                    .unwrap();
            }
        };
        let p = watch_with(&door, &st, &markets, start, "2026-11-30", &mut tick);
        let text = p.lines.join("\n");
        let sales: Vec<serde_json::Value> = fake
            .posts()
            .into_iter()
            .filter(|b| b["reduce_only"] == true)
            .collect();
        assert_eq!(sales.len(), 1, "{text}");
        assert!(text.contains("left on Demo: nothing"), "{text}");
        assert!(door.client().open_positions().unwrap().is_empty());
    }

    #[test]
    fn the_watch_leg_is_asked_by_its_word_and_refused_on_live_before_anything_is_read() {
        let w = |s: &str| s.split(' ').map(str::to_string).collect::<Vec<_>>();
        assert_eq!(asked(&w("--watch")).fill, Leg::Watch);
        assert_eq!(
            asked(&w("--watch kxgood")).ticker.as_deref(),
            Some("KXGOOD")
        );
        assert_eq!(asked(&w("--watch --stop")).fill, Leg::Stop);
        assert_eq!(asked(&w("--watch --no")).fill, Leg::Watch);
        let (d, st, fake) = stop_world();
        crate::fake::point(d.path(), &fake.base);
        crate::choose_site(&st, Site::Live).unwrap();
        let p = run(
            d.path(),
            &st,
            Leg::Watch,
            None,
            chrono::Utc::now(),
            "2026-11-30",
        );
        assert!(!p.ok);
        assert_eq!(p.lines.len(), 1);
        assert!(p.lines[0].starts_with("refused: the site in use is Live"));
        assert!(fake.state.lock().unwrap().log.is_empty());
    }

    #[test]
    fn the_stop_leg_is_refused_on_live_before_anything_is_read() {
        let (d, st, fake) = stop_world();
        crate::fake::point(d.path(), &fake.base);
        crate::choose_site(&st, Site::Live).unwrap();
        let p = run(
            d.path(),
            &st,
            Leg::Stop,
            None,
            chrono::Utc::now(),
            "2026-11-30",
        );
        assert!(!p.ok);
        assert_eq!(p.lines.len(), 1);
        assert!(p.lines[0].starts_with("refused: the site in use is Live"));
        assert!(fake.state.lock().unwrap().log.is_empty());
    }

    #[test]
    fn the_perps_leg_only_reads_and_says_so() {
        let d = tempfile::tempdir().unwrap();
        save_key(
            d.path(),
            Site::Demo,
            "0b5d3c1e-1111-4222-8333-444455556666",
            &ed_pem(),
        )
        .unwrap();
        let fake = Fake::start();
        {
            let mut f = fake.state.lock().unwrap();
            f.margin_off = true;
            f.margin_markets = (0..5)
                .map(|i| serde_json::json!({"ticker": format!("KXP{i}"), "status": "active", "price": "2.5000",
                    "bid": "2.4900", "bid_size_fp": "1.00", "ask": "2.5100", "ask_size_fp": "1.00", "leverage_estimate": 10.0}))
                .collect();
        }
        let c = Client::fake(d.path(), Site::Demo, &fake.base);
        let p = perps_with(&c);
        let text = p.lines.join("\n");
        assert!(p.ok, "{text}");
        assert!(p.lines[0].contains("only reads; nothing is sent"), "{text}");
        assert_eq!(text.matches("ok   market KXP").count(), 3, "{text}");
        assert!(
            text.contains("ok   Perps are not turned on for this Kalshi account (Demo)"),
            "{text}"
        );
        assert!(fake.state.lock().unwrap().log.iter().all(|l| l.0 == "GET"));
        let st = Store::open(&d.path().join("s.db")).unwrap();
        crate::choose_site(&st, Site::Live).unwrap();
        let p = perps(d.path(), &st);
        assert!(!p.ok && p.lines[0].starts_with("refused: the site in use is Live"));
    }

    #[test]
    fn the_proof_refuses_anything_but_demo() {
        let d = tempfile::tempdir().unwrap();
        let st = Store::open(&d.path().join("s.db")).unwrap();
        crate::choose_site(&st, Site::Live).unwrap();
        let p = run(
            d.path(),
            &st,
            Leg::Plain,
            None,
            chrono::Utc::now(),
            "2026-11-30",
        );
        assert!(!p.ok);
        assert!(p.lines[0].starts_with("refused: the site in use is Live"));
    }

    #[test]
    fn the_proof_reads_back_until_kalshi_shows_it_and_says_not_seen_yet_when_it_never_does() {
        let d = tempfile::tempdir().unwrap();
        save_key(
            d.path(),
            Site::Demo,
            "0b5d3c1e-1111-4222-8333-444455556666",
            &ed_pem(),
        )
        .unwrap();
        let st = Store::open(&d.path().join("s.db")).unwrap();
        let fake = Fake::start();
        fake.market("KXGOOD", 50.0, 52.0);
        let door = Door::with(Client::fake(d.path(), Site::Demo, &fake.base), &st, "key:t");
        let markets = door.client().markets(&["KXGOOD".into()]).unwrap();
        let start = chrono::Utc::now() - chrono::Duration::hours(1);
        fake.lag(3);
        let p = run_with(&door, &st, false, &markets, start, "2026-11-30");
        assert!(p.ok, "{:#?}", p.lines);
        fake.caught_up();
        fake.lag(u32::MAX);
        let p = run_with(&door, &st, false, &markets, start, "2026-11-30");
        let text = p.lines.join("\n");
        assert!(!p.ok, "{text}");
        assert_eq!(
            text.matches("FAIL read back: not seen yet").count(),
            2,
            "{text}"
        );
        assert!(text.contains("ok   cancel:"), "{text}");
        assert!(!text.contains("gone"), "{text}");
        fake.caught_up();
        assert!(door.client().resting().unwrap().is_empty());
    }
}
