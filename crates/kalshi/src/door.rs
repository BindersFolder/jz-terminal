use std::path::Path;

use serde_json::{Value, json};
use store::{KalshiEventCap, KalshiFill, KalshiIntent, KalshiLimits, KalshiStop, Store};

use super::limits::{self, Checked, Room};
use super::market::Market;
use super::state::{self, Position, Resting};
use super::{Client, Fail, Method, NOT_SEEN, Result, Seen, Site, cents_word, count, dollars};

#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct Sent {
    pub client_order_id: String,
    pub status: String,
    pub order_id: Option<String>,
    pub asked: f64,
    pub filled: f64,
    pub unfilled: f64,
    pub stop_failed: bool,
    pub words: String,
    pub ok: bool,
    #[serde(skip)]
    pub tell: Vec<String>,
    #[serde(skip)]
    pub ticker: String,
    #[serde(skip)]
    pub yes_delta: f64,
    #[serde(skip)]
    pub blocks: bool,
    /// Kalshi's status and code when it refused the order.
    #[serde(skip)]
    pub refused: Option<(u16, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Expect {
    Gone { order_id: String, what: String },
    Rests { order_id: String, what: String },
    Holds { ticker: String, yes: f64 },
}

pub fn expects(sent: &[Sent], before: &[Position]) -> Vec<Expect> {
    let mut out = vec![];
    for s in sent.iter().filter(|s| s.ok) {
        let what = s.words.clone();
        match (s.status.as_str(), &s.order_id) {
            ("canceled", Some(id)) if s.yes_delta == 0.0 && s.asked == 0.0 => {
                out.push(Expect::Gone {
                    order_id: id.clone(),
                    what,
                })
            }
            ("resting", Some(id)) => out.push(Expect::Rests {
                order_id: id.clone(),
                what,
            }),
            _ => {}
        }
    }
    let mut tickers: Vec<&str> = sent
        .iter()
        .filter(|s| s.yes_delta != 0.0)
        .map(|s| s.ticker.as_str())
        .collect();
    tickers.sort();
    tickers.dedup();
    for t in tickers {
        let was = before
            .iter()
            .find(|p| p.ticker == t)
            .map(|p| p.yes)
            .unwrap_or(0.0);
        let filled: f64 = sent
            .iter()
            .filter(|s| s.ticker == t)
            .map(|s| s.yes_delta)
            .sum();
        out.push(Expect::Holds {
            ticker: t.to_string(),
            yes: was + filled,
        });
    }
    out
}

pub fn new_coid(site: Site) -> String {
    use rand_core::RngCore as _;
    let mut b = [0u8; 12];
    rand_core::OsRng.fill_bytes(&mut b);
    format!(
        "jzk-{}-{}",
        &site.dir()[..1],
        b.iter().map(|x| format!("{x:02x}")).collect::<String>()
    )
}

fn new_transfer_id() -> String {
    use rand_core::RngCore as _;
    let mut b = [0u8; 16];
    rand_core::OsRng.fill_bytes(&mut b);
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &h[..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..]
    )
}

#[derive(Clone, Debug, PartialEq)]
pub struct MovePlan {
    pub from: i64,
    pub to: i64,
    pub cents: i64,
    pub from_before: i64,
    pub to_before: i64,
}

fn moved(request: &str, cents: i64, b: &super::Balance) -> Option<bool> {
    let v: Value = serde_json::from_str(request).ok()?;
    let side = |shard: &str, before: &str| {
        Some((
            b.cash_on(v[shard].as_i64()?)?,
            v["before"][before].as_i64()?,
        ))
    };
    let (from, from_was) = side("source_exchange_shard", "from")?;
    let (to, to_was) = side("destination_exchange_shard", "to")?;
    if from == from_was - cents && to == to_was + cents {
        Some(true)
    } else if from == from_was && to == to_was {
        Some(false)
    } else {
        None
    }
}

impl MovePlan {
    pub fn words(&self) -> String {
        format!(
            "Move {} from exchange {} to exchange {}. Exchange {}: {} now, {} after. Exchange {}: {} now, {} after.",
            dollars(self.cents),
            self.from,
            self.to,
            self.from,
            dollars(self.from_before),
            dollars(self.from_before - self.cents),
            self.to,
            dollars(self.to_before),
            dollars(self.to_before + self.cents)
        )
    }
}

pub struct Fresh {
    pub market: Market,
    pub positions: Vec<Position>,
    pub resting: Vec<Resting>,
    pub unclear_cents: i64,
    pub realised_today: std::result::Result<f64, String>,
    pub limits: KalshiLimits,
    pub event_cap: KalshiEventCap,
    pub event_risk: std::result::Result<i64, String>,
    pub live_on: bool,
    pub cash_here: Option<i64>,
    pub just_filled_cents: i64,
    pub just_filled_here: bool,
    pub unlisted_sales_cents: i64,
    pub sold_here: bool,
}

impl Fresh {
    pub fn room(&self, site: Site) -> Room<'_> {
        Room {
            site,
            market: &self.market,
            positions: &self.positions,
            resting: &self.resting,
            unclear_cents: self.unclear_cents,
            realised_today: self.realised_today.clone(),
            limits: self.limits,
            event_cap: self.event_cap,
            event_risk: self.event_risk.clone(),
            live_on: self.live_on,
            cash_here: self.cash_here,
            just_filled_cents: self.just_filled_cents,
            just_filled_here: self.just_filled_here,
            unlisted_sales_cents: self.unlisted_sales_cents,
            sold_here: self.sold_here,
        }
    }
}

pub struct Door<'a> {
    client: Client,
    st: &'a Store,
    account: String,
}

const UNCLEAR: &[&str] = &["sending", "unknown"];

/// Kalshi's refusals that say an order with this client order id is there, or on its way there:
/// it is read back, never taken as refused.
fn may_be_there(code: &str) -> bool {
    matches!(code, "order_already_exists" | "order_in_progress")
}
const MOVE: &str = "/portfolio/intra_exchange_instance_transfer";
pub(crate) const READ_LAG_SECS: i64 = 120;
const GIVE_UP_SECS: i64 = 600;
pub const BEHIND: &str = "Kalshi's positions may be behind this program's own sale there: nothing more is sold yet; ask again in a moment";

/// Begins the answer kept for a take-now buy that still showed some left and was not read back.
pub(crate) const LEFT_OPEN: &str = "its count is not read back yet: ";
pub const NOT_AT_KALSHI: &str = "not at Kalshi: its read by id answered 404 on two looks a minute apart; it is ended here and no longer counted";
const MISSING_APART_SECS: i64 = 60;

static MISSING: std::sync::Mutex<
    std::collections::BTreeMap<String, chrono::DateTime<chrono::Utc>>,
> = std::sync::Mutex::new(std::collections::BTreeMap::new());

fn missing_for(coid: &str, now: chrono::DateTime<chrono::Utc>) -> i64 {
    let mut m = MISSING.lock().unwrap_or_else(|p| p.into_inner());
    (now - *m.entry(coid.to_string()).or_insert(now)).num_seconds()
}

fn still_there(coid: &str) {
    MISSING
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .remove(coid);
}

fn ago(secs: i64) -> String {
    match secs {
        s if s < 120 => format!("{} seconds", s.max(0)),
        s if s < 7200 => format!("{} minutes", s / 60),
        s => format!("{} hours", s / 3600),
    }
}

pub fn ended_line(r: &store::KalshiOrderRow) -> Option<String> {
    let a = r.answer.as_deref()?;
    if !a.starts_with("not at Kalshi") && !a.contains("ten minutes on") {
        return None;
    }
    Some(match r.kind.as_str() {
        "transfer" => format!("Move of {}: {a}", dollars(r.count.round() as i64)),
        "cancel" => format!("{} cancel: {a}", r.ticker),
        _ => format!(
            "{} {} {} {}: {a}",
            r.ticker,
            r.action.to_uppercase(),
            r.count,
            r.side.to_uppercase()
        ),
    })
}

#[derive(Default)]
pub struct Own {
    pub rests: Vec<String>,
    pub notes: Vec<String>,
}

const ONE_MORE: &str =
    "; ten minutes on: one more read that does not show it, at least a minute on, ends it";

fn odd_status(order: &Value) -> String {
    match order["status"].as_str() {
        Some(s) => format!("a status this program does not know, \"{s}\""),
        None => "no status".into(),
    }
}

pub(crate) fn filled_read(order: &Value, row: f64) -> Option<f64> {
    (!order["fill_count_fp"].is_null()).then(|| count(&order["fill_count_fp"]).max(row))
}

fn no_status(order: &Value) -> String {
    format!(
        "Kalshi's answer named {} for it: not seen yet; it is read again, never sent again",
        odd_status(order)
    )
}

impl<'a> Door<'a> {
    pub fn open(root: &Path, st: &'a Store, site: Site) -> Result<Door<'a>> {
        let client = Client::open(root, site)?;
        Ok(Door {
            account: super::account_proven(root, st, &client)?,
            client,
            st,
        })
    }

    #[cfg(test)]
    pub(crate) fn with(client: Client, st: &'a Store, account: &str) -> Door<'a> {
        Door {
            client,
            st,
            account: account.into(),
        }
    }

    pub fn client(&self) -> &Client {
        &self.client
    }
    pub fn site(&self) -> Site {
        self.client.site()
    }
    pub fn account(&self) -> &str {
        &self.account
    }
    fn s(&self) -> &'static str {
        self.site().dir()
    }

    pub fn limits(&self) -> KalshiLimits {
        self.st
            .kalshi_limits(self.s(), &self.account)
            .map(|x| x.0)
            .unwrap_or_default()
    }

    pub fn event_cap(&self) -> KalshiEventCap {
        self.st
            .kalshi_event_cap(self.s(), &self.account)
            .map(|x| x.0)
            .unwrap_or_default()
    }

    pub fn live_on(&self) -> bool {
        self.site() == Site::Demo || self.st.kalshi_live_on(&self.account).unwrap_or(false)
    }

    fn rows_in(&self, statuses: &[&str], limit: i64) -> Vec<store::KalshiOrderRow> {
        let words: Vec<String> = statuses
            .iter()
            .filter(|s| s.chars().all(|c| c.is_ascii_lowercase() || c == '_'))
            .map(|s| format!("'{s}'"))
            .collect();
        self.st
            .query_json(
                &format!(
                    "SELECT client_order_id FROM kalshi_orders WHERE site = ?1 AND account = ?2 AND status IN ({}) ORDER BY id DESC LIMIT ?3",
                    words.join(", ")
                ),
                &[&self.s(), &self.account, &limit],
            )
            .unwrap_or_default()
            .iter()
            .filter_map(|m| self.st.kalshi_order(m["client_order_id"].as_str()?).ok()?)
            .collect()
    }

    pub fn unclear_cents(&self) -> i64 {
        self.rows_in(UNCLEAR, 500)
            .iter()
            .filter(|r| r.kind == "place" && r.opening)
            .map(|r| r.at_risk_cents)
            .sum()
    }

    #[cfg(test)]
    pub fn just_filled_at(&self, now: chrono::DateTime<chrono::Utc>) -> i64 {
        self.unshown_cents(&[], now)
    }

    /// What this program's buys of the last two minutes put at risk, as far as Kalshi's positions
    /// do not show it yet.
    pub fn unshown_cents(&self, positions: &[Position], now: chrono::DateTime<chrono::Utc>) -> i64 {
        self.unshown_rows(positions, now)
            .iter()
            .map(|(r, w)| (r.at_risk_cents as f64 * w).ceil() as i64)
            .sum()
    }

    /// The buys filled in the last two minutes, each with the share of it that is filled and not
    /// in Kalshi's positions yet. Where that cannot be told (a sale there as well, both sides
    /// bought, a buy that rested first) all that filled counts.
    fn unshown_rows(
        &self,
        positions: &[Position],
        now: chrono::DateTime<chrono::Utc>,
    ) -> Vec<(store::KalshiOrderRow, f64)> {
        let recent = |r: &store::KalshiOrderRow| {
            chrono::DateTime::parse_from_rfc3339(&r.created_at)
                .is_ok_and(|t| (now.timestamp() - t.timestamp()).abs() <= READ_LAG_SECS)
        };
        let filled = self.just_filled_rows(now);
        let sold: Vec<String> = self
            .st
            .kalshi_orders_that_count(self.s(), &self.account, 200)
            .unwrap_or_default()
            .into_iter()
            .filter(|r| r.kind == "place" && !r.opening && recent(r))
            .map(|r| r.ticker)
            .collect();
        filled
            .iter()
            .map(|r| {
                let there = || {
                    let ticker = &r.ticker;
                    filled.iter().filter(move |x| x.ticker == *ticker)
                };
                let plain =
                    !sold.contains(&r.ticker) && there().all(|x| recent(x) && x.side == r.side);
                let before = there()
                    .min_by_key(|x| x.id)
                    .filter(|_| plain)
                    .and_then(|x| {
                        serde_json::from_str::<Value>(&self.request_of(&x.client_order_id)).ok()
                    })
                    .and_then(|v| v["shown"].as_f64());
                let missing = before.map_or(r.filled, |before| {
                    let now = positions
                        .iter()
                        .find(|p| p.ticker == r.ticker)
                        .map_or(0.0, |p| p.yes);
                    let came = if r.side == "yes" {
                        now - before
                    } else {
                        before - now
                    };
                    // The newest are the ones not shown yet.
                    let up_to_this: f64 = there().filter(|x| x.id <= r.id).map(|x| x.filled).sum();
                    (up_to_this - came).clamp(0.0, r.filled)
                });
                (r.clone(), (missing / r.count).min(1.0))
            })
            .collect()
    }

    fn just_filled_rows(&self, now: chrono::DateTime<chrono::Utc>) -> Vec<store::KalshiOrderRow> {
        self.st
            .kalshi_orders_that_count(self.s(), &self.account, 200)
            .unwrap_or_default()
            .into_iter()
            .filter(|r| r.kind == "place" && r.opening && r.filled > 0.0 && r.count > 0.0)
            .filter(|r| {
                r.answered_at
                    .as_deref()
                    .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
                    .is_some_and(|t| (now.timestamp() - t.timestamp()).abs() <= READ_LAG_SECS)
            })
            .collect()
    }

    fn unlisted_rows(&self, resting: &[Resting]) -> Vec<store::KalshiOrderRow> {
        self.rows_in(&["resting"], 200)
            .into_iter()
            .filter(|r| r.kind == "place" && r.opening && r.count > 0.0)
            .filter(|r| {
                !resting
                    .iter()
                    .any(|o| Some(o.order_id.as_str()) == r.kalshi_order_id.as_deref())
            })
            .collect()
    }

    pub fn unlisted_cents(&self, resting: &[Resting]) -> i64 {
        self.unlisted_rows(resting)
            .iter()
            .map(|r| {
                (r.at_risk_cents as f64 * ((r.count - r.filled) / r.count).clamp(0.0, 1.0)).ceil()
                    as i64
            })
            .sum()
    }

    pub fn realised_today(
        &self,
        day_start: chrono::DateTime<chrono::Utc>,
        day: &str,
    ) -> std::result::Result<f64, String> {
        Ok(self.realised_with_fills(day_start, day)?.0)
    }

    fn realised_with_fills(
        &self,
        day_start: chrono::DateTime<chrono::Utc>,
        day: &str,
    ) -> std::result::Result<(f64, Vec<state::Fill>), String> {
        let since = day_start.timestamp();
        let today = self.client.fills_since(since)?;
        let mut tickers: Vec<String> = today.iter().map(|f| f.ticker.clone()).collect();
        tickers.sort();
        tickers.dedup();
        let history = self.client.fills_of(&tickers)?;
        let settled = self.client.settlements_since(since)?;
        let r = state::realised(&history, day_start, &settled);
        let _ = self
            .st
            .kalshi_day_loss(self.s(), &self.account, day, r.round() as i64);
        Ok((r, today))
    }

    fn unlisted_sales_cents(
        &self,
        today: &[state::Fill],
        now: chrono::DateTime<chrono::Utc>,
    ) -> i64 {
        self.st
            .kalshi_orders_that_count(self.s(), &self.account, 200)
            .unwrap_or_default()
            .iter()
            .filter(|r| r.kind == "place" && !r.opening && r.filled > 0.0)
            .filter(|r| {
                r.answered_at
                    .as_deref()
                    .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
                    .is_some_and(|t| (now.timestamp() - t.timestamp()).abs() <= READ_LAG_SECS)
            })
            .filter(|r| {
                !today
                    .iter()
                    .any(|f| Some(f.order_id.as_str()) == r.kalshi_order_id.as_deref())
            })
            .map(|r| (r.filled * (100.0 - r.price_cents.unwrap_or(0.0)).max(0.0)).ceil() as i64)
            .sum()
    }

    fn event_risk(
        &self,
        market: &Market,
        positions: &[Position],
        resting: &[Resting],
        now: chrono::DateTime<chrono::Utc>,
    ) -> Result<i64> {
        if market.event_ticker.is_empty() {
            return Err("Kalshi named no event for the market".into());
        }
        // As the total limit counts them: an unclear order whole, a just-filled one by the filled
        // part the positions do not show yet, an unlisted one by its unfilled part; one order
        // never past its whole.
        let mut parts: Vec<(store::KalshiOrderRow, f64)> = vec![];
        for r in self.rows_in(UNCLEAR, 500) {
            if r.kind == "place" && r.opening {
                parts.push((r, 1.0));
            }
        }
        parts.extend(self.unshown_rows(positions, now));
        for r in self.unlisted_rows(resting) {
            let w = ((r.count - r.filled) / r.count).clamp(0.0, 1.0);
            parts.push((r, w));
        }
        parts.sort_by_key(|(r, _)| r.id);
        let mut pending: Vec<(store::KalshiOrderRow, f64)> = vec![];
        for (r, w) in parts {
            match pending.last_mut() {
                Some((last, lw)) if last.id == r.id => *lw = (*lw + w).min(1.0),
                _ => pending.push((r, w)),
            }
        }
        let named: Vec<&str> = positions
            .iter()
            .map(|p| p.ticker.as_str())
            .chain(resting.iter().map(|o| o.ticker.as_str()))
            .chain(pending.iter().map(|(r, _)| r.ticker.as_str()))
            .collect();
        let mut tickers: Vec<String> = named
            .iter()
            .filter(|t| **t != market.ticker)
            .map(|t| t.to_string())
            .collect();
        tickers.sort();
        tickers.dedup();
        let markets = self.client.markets(&tickers)?;
        let event_of = |ticker: &str| {
            if ticker == market.ticker {
                Some(market.event_ticker.as_str())
            } else {
                markets
                    .iter()
                    .find(|m| m.ticker == ticker)
                    .map(|m| m.event_ticker.as_str())
            }
        };
        if named.iter().any(|t| event_of(t).is_none_or(str::is_empty)) {
            return Err("Kalshi did not name every position or order's event".into());
        }
        let in_event = |ticker: &str| event_of(ticker) == Some(market.event_ticker.as_str());
        let mut total: f64 = positions
            .iter()
            .filter(|p| in_event(&p.ticker))
            .map(|p| p.exposure_cents.max(0.0))
            .sum();
        for o in resting.iter().filter(|o| in_event(&o.ticker)) {
            total += limits::resting_risk(o, positions.iter().find(|p| p.ticker == o.ticker));
        }
        total += pending
            .iter()
            .filter(|(r, _)| in_event(&r.ticker))
            .map(|(r, w)| (r.at_risk_cents as f64 * w).ceil())
            .sum::<f64>();
        Ok(total.ceil() as i64)
    }

    pub fn fresh(
        &self,
        ticker: &str,
        day_start: chrono::DateTime<chrono::Utc>,
        day: &str,
    ) -> Result<Fresh> {
        self.fresh_for(ticker, true, day_start, day)
    }

    /// `buying` false skips the event cap's /markets read, which only a buy needs.
    pub fn fresh_for(
        &self,
        ticker: &str,
        buying: bool,
        day_start: chrono::DateTime<chrono::Utc>,
        day: &str,
    ) -> Result<Fresh> {
        let market = self.client.market(ticker)?;
        let positions = self.client.open_positions();
        let resting = self.resting_known();
        let (positions, resting) = match (positions, resting) {
            (Ok(p), Ok(r)) => (p, r),
            (Err(e), _) | (_, Err(e)) => {
                let unchecked = if self.event_cap().on {
                    "; event cap: unchecked"
                } else {
                    ""
                };
                return Err(format!(
                    "what is at risk could not be read from Kalshi ({e}){unchecked}"
                ));
            }
        };
        let cash_here = market
            .exchange_index
            .zip(self.client.balance_recent().ok())
            .and_then(|(i, b)| b.cash_on(i));
        let now = chrono::Utc::now();
        let shown_here = positions.iter().any(|p| p.ticker == ticker);
        let positions: Vec<Position> = positions
            .into_iter()
            .map(|p| match p.ticker == ticker {
                true => self.sale_room(&p, now),
                false => Ok(p),
            })
            .collect::<Result<_>>()?;
        let sold_here = shown_here && positions.iter().any(|p| p.ticker == ticker && p.yes == 0.0);
        let (realised_today, unlisted_sales_cents) = match self.realised_with_fills(day_start, day)
        {
            Ok((r, fills)) => {
                let u = self.unlisted_sales_cents(&fills, now);
                (Ok(r - u as f64), u)
            }
            Err(e) => (Err(e), 0),
        };
        let event_cap = self.event_cap();
        let event_risk = match (event_cap.on, buying) {
            (false, _) => Ok(0),
            (true, false) => Err("not read for a sale".into()),
            (true, true) => self.event_risk(&market, &positions, &resting, now),
        };
        Ok(Fresh {
            sold_here,
            realised_today,
            unlisted_sales_cents,
            just_filled_cents: self.unshown_cents(&positions, now),
            just_filled_here: self
                .just_filled_rows(now)
                .iter()
                .any(|r| r.ticker == ticker),
            cash_here,
            market,
            unclear_cents: self.unclear_cents() + self.unlisted_cents(&resting),
            positions,
            resting,
            limits: self.limits(),
            event_cap,
            event_risk,
            live_on: self.live_on(),
        })
    }

    fn write(
        &self,
        intent: KalshiIntent,
        stop: Option<&KalshiStop>,
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> std::result::Result<Value, Fail> {
        debug_assert!(method != Method::Get);
        if let Err(e) = self.st.kalshi_intent_with(&intent, stop) {
            let words = if self
                .st
                .kalshi_order(&intent.client_order_id)
                .ok()
                .flatten()
                .is_some()
            {
                "this order was sent already; it is not sent again".to_string()
            } else {
                eprintln!("kalshi: the store refused an intent: {e:#}");
                "the store could not take the order's row, so nothing was sent".to_string()
            };
            return Err(Fail::No {
                status: 0,
                code: "not_sent".into(),
                words,
            });
        }
        // What an order filled is written after this: until then its row says it is not known,
        // so a program that ends in between reads it back.
        let taken = if intent.kind == "place" {
            "unknown"
        } else {
            "done"
        };
        let coid = intent.client_order_id;
        let r = self.client.send(method, path, body);
        let (status, answer) = match &r {
            Ok(v) => (taken, v.to_string()),
            Err(Fail::No {
                status: 0, words, ..
            }) => ("not_placed", words.clone()),
            Err(Fail::No { words, code, .. }) if may_be_there(code) => ("unknown", words.clone()),
            Err(Fail::No { words, .. }) => ("rejected", words.clone()),
            Err(Fail::Unclear(words)) => ("unknown", words.clone()),
        };
        if let Err(e) = self.st.kalshi_answer(&coid, status, None, None, &answer) {
            eprintln!("kalshi: the store refused an answer: {e:#}");
        }
        r
    }

    fn intent(&self, coid: &str, kind: &str, via: &str) -> KalshiIntent {
        KalshiIntent {
            site: self.s().into(),
            account: self.account.clone(),
            client_order_id: coid.into(),
            kind: kind.into(),
            product: "prediction".into(),
            ticker: String::new(),
            action: String::new(),
            side: String::new(),
            count: 0.0,
            price_cents: None,
            opening: false,
            at_risk_cents: 0,
            via: via.into(),
            request: String::new(),
        }
    }

    pub fn place(&self, c: &Checked, coid: &str, via: &str) -> Sent {
        let t = c.ticket();
        let mut sent = Sent {
            client_order_id: coid.into(),
            asked: t.count as f64,
            ticker: t.ticker.clone(),
            ..Default::default()
        };
        if c.opening() && !self.live_on() {
            sent.status = "refused".into();
            sent.words = "Live trading is off; nothing was sent".into();
            return sent;
        }
        let body = t.body(coid);
        let mut i = self.intent(coid, "place", via);
        i.ticker = t.ticker.clone();
        i.action = format!("{:?}", t.action).to_lowercase();
        i.side = format!("{:?}", t.side).to_lowercase();
        i.count = t.count as f64;
        i.price_cents = Some(t.worst_cents() as f64);
        i.opening = c.opening();
        i.at_risk_cents = c.at_risk_cents();
        let mut kept = body.clone();
        if let Some(h) = c.held() {
            kept["held"] = json!(h);
            // One that is over with its count not sure adds nothing after this sale either.
            let over = self
                .st
                .kalshi_orders_that_count(self.s(), &self.account, 200)
                .unwrap_or_default();
            kept["buys"] = self
                .rows_in(&["resting", "sending", "unknown"], 200)
                .iter()
                .chain(over.iter().filter(|r| {
                    matches!(r.status.as_str(), "executed" | "canceled")
                        && super::stops::count_open(r)
                }))
                .filter(|r| r.kind == "place" && r.ticker == t.ticker && r.action == "buy")
                .map(|r| {
                    let then = if r.status == "resting" {
                        r.filled
                    } else {
                        r.count
                    };
                    (r.client_order_id.clone(), json!(then))
                })
                .collect::<serde_json::Map<String, Value>>()
                .into();
        }
        if let Some(n) = c.shown() {
            kept["shown"] = json!(n);
        }
        i.request = kept.to_string();
        let stop = self.stop_of(t, coid);
        let path = "/portfolio/events/orders";
        let r = self.write(i, stop.as_ref(), Method::Post, path, Some(&body));
        match r {
            Ok(v) => {
                let o = if v["order"].is_object() {
                    &v["order"]
                } else {
                    &v
                };
                let id = o["order_id"].as_str().map(str::to_string);
                let said_fill = !o["fill_count"].is_null() || !o["fill_count_fp"].is_null();
                let mut filled = count(&o["fill_count"]).max(count(&o["fill_count_fp"]));
                let mut left = count(&o["remaining_count"]).max(count(&o["remaining_count_fp"]));
                let mut odd = String::new();
                let mut answer = v.to_string();
                if t.take_now() && (!said_fill || left > 0.0) {
                    let read = id.as_deref().map(|id| {
                        self.client.confirm(
                            || self.client.order(id),
                            |x| matches!(state::status_of(x), Some("executed" | "canceled")),
                        )
                    });
                    let read = match read {
                        Some(Seen::Yes(x)) if !x["fill_count_fp"].is_null() => {
                            answer = format!("read back: {x}");
                            Some(count(&x["fill_count_fp"]))
                        }
                        _ => None,
                    };
                    match read {
                        Some(n) => filled = filled.max(n),
                        _ if said_fill => {
                            odd = format!(
                                " (Kalshi's answer showed {left} left on a take-now order; its read back is {NOT_SEEN})"
                            )
                        }
                        _ => {
                            let w = format!(
                                "Kalshi's answer did not say what filled, and its read back is {NOT_SEEN}; it is read again, never sent again"
                            );
                            let _ = self
                                .st
                                .kalshi_answer(coid, "unknown", id.as_deref(), None, &w);
                            sent.status = "unknown".into();
                            sent.order_id = id;
                            sent.unfilled = t.count as f64;
                            sent.words = format!("{}: {w}", t.words());
                            return self.placed(sent, c, coid, via);
                        }
                    }
                    left = 0.0;
                }
                let sale = t.action == limits::Action::Sell;
                let (status, how) = if left > 0.0 {
                    (
                        "resting",
                        if filled > 0.0 {
                            format!("{filled} filled, {left} resting")
                        } else {
                            "resting".into()
                        },
                    )
                } else if filled >= t.count as f64 {
                    ("executed", format!("{filled} filled"))
                } else if filled > 0.0 && sale {
                    (
                        "executed",
                        format!(
                            "sold {filled} of {}, {} not sold at that price{odd}",
                            t.count,
                            t.count as f64 - filled
                        ),
                    )
                } else if filled > 0.0 {
                    (
                        "executed",
                        format!(
                            "{filled} of {} filled, {} not filled at that price{odd}",
                            t.count,
                            t.count as f64 - filled
                        ),
                    )
                } else {
                    ("canceled", format!("nothing filled at that price{odd}"))
                };
                sent.unfilled = (t.count as f64 - filled - left).max(0.0);
                let open = if odd.is_empty() || sale {
                    ""
                } else {
                    LEFT_OPEN
                };
                let _ = self.st.kalshi_answer(
                    coid,
                    status,
                    id.as_deref(),
                    Some(filled),
                    &format!("{open}{answer}"),
                );
                sent.ok = true;
                sent.status = status.into();
                sent.order_id = id;
                sent.filled = filled;
                sent.words = format!("{}: {how}", t.words());
            }
            Err(Fail::Unclear(w)) => {
                sent.status = "unknown".into();
                sent.words = format!(
                    "{}: no clear answer from Kalshi ({w}); it is read back, not sent again",
                    t.words()
                );
                let (s, w) = self.settle_seen(coid);
                sent.status = s;
                sent.words.push_str(&format!("; read back: {w}"));
            }
            Err(Fail::No { code, words, .. }) if may_be_there(&code) => {
                sent.status = "unknown".into();
                sent.words = format!("{}: {words}; it is read back", t.words());
                sent.status = self.settle_seen(coid).0;
            }
            Err(f) => {
                sent.refused = match &f {
                    Fail::No { status, code, .. } if *status > 0 => Some((*status, code.clone())),
                    _ => None,
                };
                sent.status = if sent.refused.is_none() {
                    "not_placed".into()
                } else {
                    "rejected".into()
                };
                sent.words = format!("{}: not sent: {}", t.words(), f.words());
            }
        }
        self.placed(sent, c, coid, via)
    }

    fn placed(&self, mut sent: Sent, c: &Checked, coid: &str, via: &str) -> Sent {
        let t = c.ticket();
        let row = self.st.kalshi_order(coid).ok().flatten();
        sent.filled = row
            .as_ref()
            .map_or(sent.filled, |r| r.filled.max(sent.filled));
        let bid = matches!(
            (t.action, t.side),
            (limits::Action::Buy, limits::Side::Yes) | (limits::Action::Sell, limits::Side::No)
        );
        sent.yes_delta = if bid { sent.filled } else { -sent.filled };
        if t.stop_cents.is_some() {
            if row.as_ref().is_some_and(super::stops::bought_nothing) {
                let _ = self.st.kalshi_stop_drop(coid);
            } else if !matches!(sent.status.as_str(), "not_placed" | "rejected") {
                if let Some(r) = row.filter(|r| !super::stops::buy_open(r)) {
                    let _ = self.st.kalshi_stop_covers(coid, r.filled);
                }
                self.arm_stop(&mut sent, t, coid);
            }
        }
        if self.site() == Site::Live && !matches!(sent.status.as_str(), "not_placed" | "refused") {
            sent.tell.push(format!(
                "Kalshi LIVE order ({via}): {}{}",
                sent.words,
                if c.opening() {
                    format!(" (most it can lose {})", dollars(c.at_risk_cents()))
                } else {
                    String::new()
                }
            ));
        }
        sent
    }

    /// The stop asked for with an order, saved in the same write as the order's row.
    fn stop_of(&self, t: &limits::Ticket, coid: &str) -> Option<KalshiStop> {
        let (stop, sale) = t.stop()?;
        Some(KalshiStop {
            id: 0,
            site: self.s().into(),
            account: self.account.clone(),
            product: "prediction".into(),
            ticker: t.ticker.clone(),
            side: format!("{:?}", t.side).to_lowercase(),
            count: t.count as f64,
            stop_cents: stop as f64,
            slippage_cents: sale.kept(),
            from_order: coid.into(),
            status: String::new(),
            order_coid: None,
            detail: String::new(),
            created_at: String::new(),
            updated_at: String::new(),
        })
    }

    /// Says the stop kept with an order that went, and in capitals one that is not in the store.
    pub(crate) fn arm_stop(&self, sent: &mut Sent, t: &limits::Ticket, coid: &str) {
        let Some((stop, sale)) = t.stop() else { return };
        let kept = match self.st.kalshi_stops(&[]) {
            Ok(all) => all.iter().find(|s| s.from_order == coid).map(|s| s.count),
            // It was saved with the order's row, or the order would not have gone.
            Err(_) => Some(t.count as f64),
        };
        if let Some(count) = kept {
            sent.words.push_str(&format!(
                "; stop {}, {}, watched",
                cents_word(stop as f64),
                sale.said()
            ));
            let _ = self.st.insert_change(
                &format!("Kalshi stop ({})", self.site().word()),
                "none",
                &format!(
                    "{} {} {count} at {}, {}",
                    t.ticker,
                    t.side.word(),
                    cents_word(stop as f64),
                    sale.words()
                ),
                "the ticket",
            );
        } else {
            eprintln!("kalshi: the stop of order {coid} is not in the store");
            sent.stop_failed = true;
            sent.words.push_str(&format!(
                "; THE STOP at {} WAS NOT SAVED: nothing watches this order",
                cents_word(stop as f64)
            ));
        }
    }

    pub fn move_plan(&self, from: i64, to: i64, cents: i64) -> Result<MovePlan> {
        if from == to {
            return Err("pick two different exchanges".into());
        }
        if cents <= 0 {
            return Err("amount: more than $0".into());
        }
        if !self.live_on() {
            return Err(
                "Live trading is off: cash on Live moves only while it is on (turn it on below with your screen password)"
                    .into(),
            );
        }
        let b = self.client.balance()?;
        let on = |i: i64| {
            b.cash_on(i).ok_or_else(|| {
                format!("Kalshi lists no cash for exchange {i}, so nothing can be moved there or from there")
            })
        };
        let (from_before, to_before) = (on(from)?, on(to)?);
        if cents > from_before {
            return Err(format!(
                "exchange {from} holds {}, less than the {} asked",
                dollars(from_before),
                dollars(cents)
            ));
        }
        Ok(MovePlan {
            from,
            to,
            cents,
            from_before,
            to_before,
        })
    }

    pub fn move_cash(&self, p: &MovePlan, via: &str) -> Sent {
        let id = new_transfer_id();
        let body = json!({
            "source": "event_contract",
            "destination": "event_contract",
            "amount": p.cents * 100,
            "source_exchange_shard": p.from,
            "destination_exchange_shard": p.to,
            "client_transfer_id": id,
        });
        let mut kept = body.clone();
        kept["before"] = json!({"from": p.from_before, "to": p.to_before});
        let what = format!(
            "{} from exchange {} to exchange {}",
            dollars(p.cents),
            p.from,
            p.to
        );
        let mut i = self.intent(&id, "transfer", via);
        i.product = "money".into();
        i.count = p.cents as f64;
        i.request = kept.to_string();
        let mut sent = Sent {
            client_order_id: id.clone(),
            asked: p.cents as f64,
            ..Default::default()
        };
        if !self.live_on() {
            sent.status = "refused".into();
            sent.words = format!("Move {what}: Live trading is off; nothing was sent");
            return sent;
        }
        match self.write(i, None, Method::Post, MOVE, Some(&body)) {
            Ok(v) => {
                let tid = v["transfer_id"].as_str().unwrap_or("").to_string();
                let read = self.client.confirm(
                    || self.client.transfer(&tid),
                    |t| matches!(t["status"].as_str(), Some("complete" | "failed")),
                );
                let read = match read {
                    Seen::Yes(t) | Seen::NotYet(Ok(t)) => Ok(t),
                    Seen::NotYet(Err(e)) => Err(e),
                };
                let (status, how) = match read {
                    Ok(t) => {
                        let got = super::cents(&t["amount"]).map(|c| c.round() as i64);
                        let st = t["status"].as_str().unwrap_or("").to_string();
                        if got.is_some_and(|g| g != p.cents) {
                            (
                                "done",
                                format!(
                                    "Kalshi says it is moving {}, NOT the {} asked: read your balances and tell the guide",
                                    dollars(got.unwrap_or(0)),
                                    dollars(p.cents)
                                ),
                            )
                        } else if st == "failed" {
                            (
                                "rejected",
                                "Kalshi says the transfer failed; nothing moved".to_string(),
                            )
                        } else if st == "complete" {
                            ("done", "moved".to_string())
                        } else {
                            (
                                "done",
                                "Kalshi took it and is moving it; Refresh shows it".to_string(),
                            )
                        }
                    }
                    Err(e) => (
                        "done",
                        format!(
                            "Kalshi took it; {NOT_SEEN} when read back ({e}). Refresh shows it"
                        ),
                    ),
                };
                let _ = self
                    .st
                    .kalshi_answer(&id, status, Some(&tid), None, &v.to_string());
                sent.ok = status == "done" && !how.contains("NOT");
                sent.filled = if sent.ok { p.cents as f64 } else { 0.0 };
                sent.status = status.into();
                sent.order_id = Some(tid);
                sent.words = format!("Move {what}: {how}");
            }
            Err(Fail::Unclear(w)) => {
                sent.status = "unknown".into();
                sent.words = format!(
                    "Move {what}: no clear answer from Kalshi ({w}); it is read back, not sent again"
                );
                let (s, w) = self.settle_seen(&id);
                sent.ok = s == "done";
                sent.filled = if sent.ok { p.cents as f64 } else { 0.0 };
                sent.status = s;
                sent.words.push_str(&format!("; read back: {w}"));
            }
            Err(f) => {
                sent.status = if matches!(f, Fail::No { status: 0, .. }) {
                    "not_placed".into()
                } else {
                    "rejected".into()
                };
                sent.words = format!("Move {what}: not moved: {}", f.words());
            }
        }
        super::forget_balance();
        if self.site() == Site::Live && sent.status != "not_placed" {
            sent.tell
                .push(format!("Kalshi LIVE cash ({via}): {}", sent.words));
        }
        sent
    }

    pub fn cancel(&self, o: &Resting, via: &str) -> Sent {
        let (mut sent, rests) = self.cancel_one(o, via, true);
        sent.blocks = !sent.ok && (o.seen || rests);
        sent
    }

    pub fn cancel_unread(&self, o: &Resting, via: &str) -> Sent {
        self.cancel_one(o, via, false).0
    }

    fn cancel_one(&self, o: &Resting, via: &str, read_back: bool) -> (Sent, bool) {
        let mut rests = false;
        let coid = new_coid(self.site());
        let mut i = self.intent(&coid, "cancel", via);
        i.ticker = o.ticker.clone();
        i.request = json!({"order_id": o.order_id}).to_string();
        let mut sent = Sent {
            client_order_id: coid.clone(),
            order_id: Some(o.order_id.clone()),
            ticker: o.ticker.clone(),
            ..Default::default()
        };
        if !o
            .order_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-')
            || !super::market::ticker_ok(&o.ticker)
        {
            sent.words = "not a Kalshi order".into();
            return (sent, false);
        }
        let path = format!(
            "/portfolio/events/orders/{}?market_ticker={}",
            o.order_id, o.ticker
        );
        match self.write(i, None, Method::Delete, &path, None) {
            Ok(_) => {
                sent.ok = true;
                sent.status = "canceled".into();
                sent.words = format!("{} {}: cancelled", o.ticker, o.words());
            }
            Err(f @ (Fail::No { status: 404, .. } | Fail::Unclear(_))) if !read_back => {
                sent.status = "unknown".into();
                let how = format!(
                    "no clear answer ({}); it is read back after the sale",
                    f.words()
                );
                let _ = self.st.kalshi_answer(&coid, "unknown", None, None, &how);
                sent.words = format!("{} {}: {how}", o.ticker, o.words());
            }
            Err(f @ (Fail::No { status: 404, .. } | Fail::Unclear(_))) => {
                let was_404 = matches!(f, Fail::No { .. });
                let read = self.client.confirm(
                    || self.client.order(&o.order_id),
                    |x| matches!(state::status_of(x), Some("executed" | "canceled")),
                );
                let (row, how) = match read {
                    Seen::Yes(_) if was_404 => {
                        sent.ok = true;
                        sent.status = "gone".into();
                        (
                            "done",
                            "gone already (filled, cancelled or expired)".to_string(),
                        )
                    }
                    Seen::Yes(_) => {
                        sent.ok = true;
                        sent.status = "canceled".into();
                        (
                            "done",
                            "cancelled (no clear answer; read back: no longer resting)".to_string(),
                        )
                    }
                    Seen::NotYet(r) => {
                        sent.status = "unknown".into();
                        (
                            "unknown",
                            format!(
                                "not cancelled as far as Kalshi shows: {}; read back: {}. It is not taken as gone",
                                f.words(),
                                match r {
                                    Ok(x) if state::status_of(&x).is_some() => {
                                        rests = true;
                                        "still resting".to_string()
                                    }
                                    Ok(x) =>
                                        format!("{NOT_SEEN} (the answer named {})", odd_status(&x)),
                                    Err(e) => format!("{NOT_SEEN} ({e})"),
                                }
                            ),
                        )
                    }
                };
                let _ = self.st.kalshi_answer(&coid, row, None, None, &how);
                sent.words = format!("{} {}: {how}", o.ticker, o.words());
            }
            Err(f) => {
                sent.status = "rejected".into();
                sent.words = format!("{} {}: not cancelled: {}", o.ticker, o.words(), f.words());
            }
        }
        (sent, rests)
    }

    pub fn not_seen(&self, want: &[Expect]) -> Vec<String> {
        if want.is_empty() {
            return vec![];
        }
        let orders = want.iter().any(|w| !matches!(w, Expect::Holds { .. }));
        let held = want.iter().any(|w| matches!(w, Expect::Holds { .. }));
        let read = || -> Result<Vec<String>> {
            let resting = if orders {
                self.client.resting()?
            } else {
                vec![]
            };
            let positions = if held {
                self.client.open_positions()?
            } else {
                vec![]
            };
            Ok(want
                .iter()
                .filter_map(|w| match w {
                    Expect::Gone { order_id, what } => resting
                        .iter()
                        .any(|o| o.order_id == *order_id)
                        .then(|| format!("{what}: Kalshi's resting orders still list it")),
                    Expect::Rests { order_id, what } => (!resting
                        .iter()
                        .any(|o| o.order_id == *order_id))
                    .then(|| format!("{what}: not among Kalshi's resting orders")),
                    Expect::Holds { ticker, yes } => {
                        let have = positions
                            .iter()
                            .find(|p| p.ticker == *ticker)
                            .map(|p| p.yes)
                            .unwrap_or(0.0);
                        ((have - yes).abs() > 1e-9).then(|| {
                            format!(
                                "{ticker}: Kalshi's positions show {have}, not the {yes} this leaves"
                            )
                        })
                    }
                })
                .collect())
        };
        match self.client.confirm(read, |v| v.is_empty()) {
            Seen::Yes(_) => vec![],
            Seen::NotYet(Ok(v)) => v,
            Seen::NotYet(Err(e)) => vec![format!("Kalshi could not be read back ({e})")],
        }
    }

    fn settle_seen(&self, coid: &str) -> (String, String) {
        let read = self.client.confirm_slow(
            || {
                super::forget_balance();
                self.settle(coid)
            },
            |s| s.0 != "unknown",
        );
        match read {
            Seen::Yes(s) | Seen::NotYet(Ok(s)) => s,
            Seen::NotYet(Err(e)) => ("unknown".into(), format!("{NOT_SEEN} ({e})")),
        }
    }

    pub fn settle(&self, coid: &str) -> Result<(String, String)> {
        self.settle_at(coid, chrono::Utc::now())
    }

    pub(crate) fn settle_at(
        &self,
        coid: &str,
        now: chrono::DateTime<chrono::Utc>,
    ) -> Result<(String, String)> {
        let row = self
            .st
            .kalshi_order(coid)
            .map_err(|_| "the store could not be read".to_string())?
            .ok_or_else(|| "no such order".to_string())?;
        if !UNCLEAR.contains(&row.status.as_str()) {
            return Ok((row.status, "already settled".into()));
        }
        let created = chrono::DateTime::parse_from_rfc3339(&row.created_at)
            .map(|t| t.timestamp())
            .unwrap_or(0);
        let past = now.timestamp() - created > GIVE_UP_SECS;
        let gone = || past && missing_for(coid, now) >= MISSING_APART_SECS;
        if row.kind == "cancel" {
            let id = serde_json::from_str::<Value>(&self.request_of(coid))
                .ok()
                .and_then(|v| v["order_id"].as_str().map(str::to_string))
                .unwrap_or_default();
            let o = self.client.order(&id)?;
            let Some(st) = state::status_of(&o) else {
                return Ok((
                    "unknown".into(),
                    format!(
                        "Kalshi's answer named {} for its order: whether the cancel took is not known; it stays unknown and is read again, never sent again, and the order is not taken as gone",
                        odd_status(&o)
                    ),
                ));
            };
            let (s, w) = if st != "resting" {
                ("done", "no longer resting at Kalshi")
            } else if gone() {
                (
                    "rejected",
                    "still resting at Kalshi ten minutes on, on two reads a minute apart: the cancel did not take",
                )
            } else {
                return Ok((
                    "unknown".into(),
                    format!(
                        "still resting when read back: the cancel is {NOT_SEEN}{}",
                        if past { ONE_MORE } else { "" }
                    ),
                ));
            };
            still_there(coid);
            let _ = self.st.kalshi_answer(coid, s, None, None, w);
            return Ok((s.into(), w.into()));
        }
        if row.kind == "transfer" {
            if self
                .client
                .transfers()?
                .iter()
                .any(|t| t["client_transfer_id"].as_str() == Some(coid))
            {
                let w = "found among Kalshi's transfers";
                let _ = self.st.kalshi_answer(coid, "done", None, None, w);
                return Ok(("done".into(), w.into()));
            }
            let shows = moved(
                &self.request_of(coid),
                row.count.round() as i64,
                &self.client.balance_recent()?,
            );
            if shows == Some(true) {
                let w = "both balances show it moved";
                let _ = self.st.kalshi_answer(coid, "done", None, None, w);
                return Ok(("done".into(), w.into()));
            }
            if shows == Some(false) && gone() {
                let w = "ten minutes on, not among Kalshi's transfers and both balances as before on two reads a minute apart: nothing moved";
                still_there(coid);
                let _ = self.st.kalshi_answer(coid, "not_placed", None, None, w);
                return Ok(("not_placed".into(), w.into()));
            }
            return Ok((
                "unknown".into(),
                format!(
                    "{NOT_SEEN} among Kalshi's transfers, and the balances {}; it is read again, never sent again{}",
                    if shows == Some(false) {
                        "are as before"
                    } else {
                        "do not settle it"
                    },
                    if past && shows == Some(false) {
                        ONE_MORE
                    } else {
                        ""
                    }
                ),
            ));
        }
        let orders = self
            .client
            .orders_since(&row.ticker, created - READ_LAG_SECS)?;
        if let Some(o) = orders
            .iter()
            .find(|o| o["client_order_id"].as_str() == Some(coid))
        {
            let Some(st) = state::status_of(o) else {
                return Ok(("unknown".into(), no_status(o)));
            };
            let filled = filled_read(o, row.filled);
            let w = match filled {
                Some(n) => format!("found at Kalshi: {st}, {n} filled"),
                None => format!("found at Kalshi: {st}; its answer did not say what filled"),
            };
            still_there(coid);
            let _ = self.st.kalshi_answer(
                coid,
                st,
                o["order_id"].as_str(),
                filled,
                &format!("read back: {o}"),
            );
            return Ok((st.into(), w));
        }
        if gone() {
            let w = format!(
                "ten minutes on, not among Kalshi's orders on {} on two reads a minute apart: taken as not placed",
                row.ticker
            );
            still_there(coid);
            let _ = self.st.kalshi_answer(coid, "not_placed", None, None, &w);
            return Ok(("not_placed".into(), w));
        }
        Ok((
            "unknown".into(),
            format!(
                "{NOT_SEEN} among Kalshi's orders; it is read again, never sent again{}",
                if past { ONE_MORE } else { "" }
            ),
        ))
    }

    fn request_of(&self, coid: &str) -> String {
        self.st
            .query_json(
                "SELECT request FROM kalshi_orders WHERE client_order_id = ?1",
                &[&coid],
            )
            .ok()
            .and_then(|r| {
                r.first()
                    .and_then(|m| m["request"].as_str().map(str::to_string))
            })
            .unwrap_or_default()
    }

    pub fn resting_known(&self) -> Result<Vec<Resting>> {
        Ok(self.resting_noted(chrono::Utc::now())?.0)
    }

    pub fn resting_noted(
        &self,
        now: chrono::DateTime<chrono::Utc>,
    ) -> Result<(Vec<Resting>, Vec<String>)> {
        let mut list = self.client.resting()?;
        let own = self.refresh_rows(&list, now);
        for r in self.rows_in(&["resting"], 200) {
            let Some(id) = r.kalshi_order_id.clone().filter(|_| r.kind == "place") else {
                continue;
            };
            if list.iter().any(|o| o.order_id == id) {
                continue;
            }
            let bid = matches!(
                (r.action.as_str(), r.side.as_str()),
                ("buy", "yes") | ("sell", "no")
            );
            let price = r.price_cents.unwrap_or(0.0);
            list.push(Resting {
                seen: own.rests.contains(&id),
                order_id: id,
                client_order_id: r.client_order_id.clone(),
                ticker: r.ticker.clone(),
                book_side: if bid { "bid" } else { "ask" }.into(),
                yes_price_cents: if r.side == "no" { 100.0 - price } else { price },
                remaining: (r.count - r.filled).max(0.0),
                filled: r.filled,
                created: r.created_at.clone(),
            });
        }
        Ok((list, own.notes))
    }

    pub fn unseen_fills(&self, positions: &[Position]) -> Vec<String> {
        let now = chrono::Utc::now();
        let recent: Vec<store::KalshiOrderRow> = self
            .st
            .kalshi_orders_that_count(self.s(), &self.account, 200)
            .unwrap_or_default()
            .into_iter()
            .filter(|r| r.kind == "place" && r.filled > 0.0)
            .filter(|r| {
                r.answered_at
                    .as_deref()
                    .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
                    .is_some_and(|t| (now.timestamp() - t.timestamp()).abs() <= READ_LAG_SECS)
            })
            .collect();
        let mut tickers: Vec<String> = recent.iter().map(|r| r.ticker.clone()).collect();
        tickers.sort();
        tickers.dedup();
        tickers
            .into_iter()
            .filter(|t| !positions.iter().any(|p| p.ticker == *t))
            .filter(|t| {
                recent
                    .iter()
                    .filter(|r| r.ticker == *t)
                    .map(|r| if r.opening { r.filled } else { -r.filled })
                    .sum::<f64>()
                    > 0.0
            })
            .collect()
    }

    pub fn sale_room(&self, p: &Position, now: chrono::DateTime<chrono::Utc>) -> Result<Position> {
        let yes = p.yes > 0.0;
        let side = if yes { "yes" } else { "no" };
        let shown = p.held(yes);
        let mut rows: Vec<store::KalshiOrderRow> = super::kept(
            "this program's own orders",
            self.st
                .kalshi_orders_that_count(self.s(), &self.account, 200),
        )?
        .into_iter()
        .filter(|r| r.kind == "place" && r.ticker == p.ticker)
        .collect();
        rows.sort_by_key(|r| r.id);
        let recent = |r: &store::KalshiOrderRow| {
            chrono::DateTime::parse_from_rfc3339(&r.created_at)
                .is_ok_and(|t| (now.timestamp() - t.timestamp()).abs() <= READ_LAG_SECS)
        };
        let lessens = |r: &store::KalshiOrderRow| (r.action == "sell") == (r.side == side);
        let took = |r: &store::KalshiOrderRow| {
            if UNCLEAR.contains(&r.status.as_str()) {
                r.count
            } else {
                r.filled
            }
        };
        // One that surely sold nothing says nothing of what is left, and what it knew was held may
        // have been held down by one not known then. Read back late, it still says what was there.
        let counts = |r: &store::KalshiOrderRow| {
            took(r) > 0.0
                || super::stops::no_count(r)
                || r.answer
                    .as_deref()
                    .is_some_and(|a| a.starts_with("read back: "))
        };
        let sales = || rows.iter().filter(|r| recent(r) && lessens(r));
        let Some(first) = sales()
            .find(|r| counts(r))
            .filter(|_| sales().any(|r| took(r) > 0.0 || super::stops::no_count(r)))
        else {
            return Ok(p.clone());
        };
        let sold: f64 = rows
            .iter()
            .filter(|r| r.id >= first.id && lessens(r))
            .map(took)
            .sum();
        let kept = serde_json::from_str::<Value>(&self.request_of(&first.client_order_id))
            .unwrap_or(Value::Null);
        let left = match kept["held"].as_f64() {
            Some(h) => {
                let since = |r: &store::KalshiOrderRow| {
                    if r.id > first.id {
                        return r.filled;
                    }
                    match kept["buys"][&r.client_order_id].as_f64() {
                        Some(then) => (r.filled - then).max(0.0),
                        None if r
                            .answered_at
                            .as_deref()
                            .is_some_and(|t| t > first.created_at.as_str()) =>
                        {
                            r.filled
                        }
                        None => 0.0,
                    }
                };
                let bought: f64 = rows
                    .iter()
                    .filter(|r| r.action == "buy" && r.side == side)
                    .map(since)
                    .sum();
                h - sold + bought
            }
            None => shown - sold,
        };
        let room = shown.min(left).max(0.0);
        Ok(Position {
            yes: if yes { room } else { -room },
            ..p.clone()
        })
    }

    pub fn sale_wait(
        &self,
        p: &Position,
        now: chrono::DateTime<chrono::Utc>,
    ) -> Result<Option<(chrono::DateTime<chrono::Utc>, String)>> {
        let yes = p.yes > 0.0;
        if p.held(yes) < 1.0 || self.sale_room(p, now)?.held(yes) >= 1.0 {
            return Ok(None);
        }
        let side = if yes { "yes" } else { "no" };
        let recent: Vec<store::KalshiOrderRow> = super::kept(
            "this program's own orders",
            self.st
                .kalshi_orders_that_count(self.s(), &self.account, 200),
        )?
        .into_iter()
        .filter(|r| r.kind == "place" && r.ticker == p.ticker)
        .filter(|r| (r.action == "sell") == (r.side == side))
        .filter(|r| {
            chrono::DateTime::parse_from_rfc3339(&r.created_at)
                .is_ok_and(|t| (now.timestamp() - t.timestamp()).abs() <= READ_LAG_SECS)
        })
        .collect();
        let Some(first) = recent
            .iter()
            .filter_map(|r| chrono::DateTime::parse_from_rfc3339(&r.created_at).ok())
            .min()
        else {
            return Ok(None);
        };
        let until = first.with_timezone(&chrono::Utc) + chrono::Duration::seconds(READ_LAG_SECS);
        let why = if recent.iter().any(|r| UNCLEAR.contains(&r.status.as_str())) {
            "a sale there is not known yet (its answer was not clear), so nothing more is sold for two minutes after it was sent"
        } else {
            "Kalshi's positions may not show this program's own sale there yet, so nothing more is sold for two minutes after it"
        };
        Ok(Some((until, why.to_string())))
    }

    pub fn refresh_rows(&self, resting: &[Resting], now: chrono::DateTime<chrono::Utc>) -> Own {
        let mut own = Own::default();
        for r in self.rows_in(&["resting"], 200) {
            let Some(id) = r.kalshi_order_id.as_deref() else {
                continue;
            };
            if let Some(o) = resting.iter().find(|o| o.order_id == id) {
                still_there(&r.client_order_id);
                if o.filled > r.filled {
                    let _ = self.st.kalshi_answer(
                        &r.client_order_id,
                        "resting",
                        None,
                        Some(o.filled),
                        "read back: resting, filled in part",
                    );
                }
                continue;
            }
            let age = chrono::DateTime::parse_from_rfc3339(&r.created_at)
                .map_or(0, |t| now.timestamp() - t.timestamp());
            let what = format!(
                "{} {} {} {} at {}",
                r.ticker,
                r.action.to_uppercase(),
                r.count,
                r.side.to_uppercase(),
                cents_word(r.price_cents.unwrap_or(0.0))
            );
            let not_checked = |why: &str| {
                format!(
                    "could not check one of this program's orders ({what}, made {} ago): {why}",
                    ago(age)
                )
            };
            match self
                .client
                .order_read(id)
                .map(|o| (state::status_of(&o), o))
            {
                Ok((Some("resting"), _)) => {
                    still_there(&r.client_order_id);
                    own.rests.push(id.to_string());
                }
                Ok((Some(st), o)) => {
                    still_there(&r.client_order_id);
                    let _ = self.st.kalshi_answer(
                        &r.client_order_id,
                        st,
                        None,
                        filled_read(&o, r.filled),
                        &format!("read back: {o}"),
                    );
                }
                Ok((None, o)) => own.notes.push(not_checked(&format!(
                    "Kalshi's answer named {}; it is kept as resting and read again",
                    odd_status(&o)
                ))),
                Err(Fail::No { status: 404, .. }) => {
                    let twice = missing_for(&r.client_order_id, now) >= MISSING_APART_SECS;
                    if !twice || age <= READ_LAG_SECS {
                        continue;
                    }
                    let _ = self.st.kalshi_answer(
                        &r.client_order_id,
                        "canceled",
                        None,
                        None,
                        NOT_AT_KALSHI,
                    );
                    still_there(&r.client_order_id);
                    let _ = self.st.insert_change(
                        &format!("Kalshi order ({})", self.site().word()),
                        &format!("resting: {what}"),
                        NOT_AT_KALSHI,
                        "the program",
                    );
                    own.notes.push(format!("{what}: {NOT_AT_KALSHI}"));
                }
                Err(f) => own.notes.push(not_checked(&f.words())),
            }
        }
        own
    }

    pub fn cancel_sales_of(&self, ticker: &str, held_yes: bool, via: &str) -> Result<Vec<Sent>> {
        Ok(self
            .resting_known()?
            .iter()
            .filter(|o| o.ticker == ticker && o.is_bid() != held_yes)
            .map(|o| self.cancel(o, via))
            .collect())
    }

    pub fn settle_all(&self) -> (Vec<String>, Vec<String>) {
        self.settle_all_at(chrono::Utc::now())
    }

    pub(crate) fn settle_all_at(
        &self,
        now: chrono::DateTime<chrono::Utc>,
    ) -> (Vec<String>, Vec<String>) {
        let mut tell = vec![];
        let said = self
            .rows_in(UNCLEAR, 100)
            .iter()
            .filter_map(|r| {
                let (s, w) = self.settle_at(&r.client_order_id, now).ok()?;
                if self.site() == Site::Live && s != "unknown" && w.contains("ten minutes on") {
                    tell.push(format!(
                        "Kalshi LIVE: {} {} ended unseen: {w}",
                        r.kind, r.ticker
                    ));
                }
                Some(format!("{} {}: {s} ({w})", r.ticker, r.client_order_id))
            })
            .collect();
        (said, tell)
    }

    pub fn take_fills(&self, since: chrono::DateTime<chrono::Utc>) -> Result<Vec<String>> {
        Ok(self.take_fills_noted(since)?.0)
    }

    pub fn take_fills_noted(
        &self,
        since: chrono::DateTime<chrono::Utc>,
    ) -> Result<(Vec<String>, Option<String>)> {
        let mut tell = vec![];
        let (fills, unread) = self.client.fills_since_counted(since.timestamp())?;
        let note = (unread > 0).then(|| {
            format!(
                "{unread} of Kalshi's fills today could not be read (no id, market, time or side): not kept, and not in Today or the daily loss"
            )
        });
        for f in fills {
            let ours = self
                .st
                .query_json(
                    "SELECT action, side FROM kalshi_orders WHERE kalshi_order_id = ?1 AND site = ?2 LIMIT 1",
                    &[&f.order_id, &self.s()],
                )
                .ok()
                .and_then(|r| r.into_iter().next());
            let (action, side, price) = match &ours {
                Some(m) => {
                    let side = m["side"].as_str().unwrap_or("yes").to_string();
                    let p = if side == "no" {
                        100.0 - f.yes_price_cents
                    } else {
                        f.yes_price_cents
                    };
                    (m["action"].as_str().unwrap_or("").to_string(), side, p)
                }
                None => {
                    let (a, s, p) = f.words();
                    (a.to_string(), s.to_string(), p)
                }
            };
            let k = KalshiFill {
                fill_id: f.fill_id.clone(),
                order_id: f.order_id.clone(),
                ticker: f.ticker.clone(),
                product: "prediction".into(),
                side: side.clone(),
                action: action.clone(),
                count: f.yes_count.abs(),
                price_cents: price,
                fee_cents: f.fee_cents,
                filled_at: f.at.to_rfc3339(),
            };
            if self
                .st
                .kalshi_fill_seen(self.s(), &self.account, &k)
                .unwrap_or(false)
                && self.site() == Site::Live
            {
                tell.push(format!(
                    "Kalshi LIVE fill: {} {} {} {} @ {} (fee {})",
                    action.to_uppercase(),
                    k.count,
                    side.to_uppercase(),
                    k.ticker,
                    cents_word(price),
                    dollars(f.fee_cents.round() as i64)
                ));
            }
        }
        Ok((tell, note))
    }

    pub fn cancel_all(&self, via: &str) -> Result<Vec<Sent>> {
        let resting = self.resting_known()?;
        Ok(resting.iter().map(|o| self.cancel(o, via)).collect())
    }

    pub fn sale_prices(
        &self,
        slippage: u32,
    ) -> Result<Vec<(Position, std::result::Result<limits::Checked, String>)>> {
        let positions = self.client.open_positions()?;
        let tickers: Vec<String> = positions.iter().map(|p| p.ticker.clone()).collect();
        let markets = self.client.markets(&tickers)?;
        let now = chrono::Utc::now();
        Ok(positions
            .into_iter()
            .map(|shown| {
                let p = match self.sale_room(&shown, now) {
                    Ok(p) => p,
                    Err(e) => return (shown, Err(e)),
                };
                let c = match markets.iter().find(|m| m.ticker == p.ticker) {
                    _ if p.yes == 0.0 => Err(BEHIND.to_string()),
                    Some(m) => limits::closing(m, &p, p.yes.abs(), slippage),
                    None => Err("its market could not be read".to_string()),
                };
                (p, c)
            })
            .collect())
    }

    pub fn sell_everything(&self, hold: &[(String, u32)]) -> Result<Vec<Sent>> {
        Ok(self.sell_everything_from(hold)?.0)
    }

    pub fn sell_everything_from(
        &self,
        hold: &[(String, u32)],
    ) -> Result<(Vec<Sent>, Vec<Position>)> {
        let resting = self.resting_known()?;
        let mut out = vec![];
        let mut stuck: Vec<(String, bool, String)> = vec![];
        for o in &resting {
            let s = self.cancel(o, "sell_everything");
            if s.blocks {
                stuck.push((o.ticker.clone(), o.is_bid(), s.words.clone()));
            }
            out.push(s);
        }
        let positions = match self.client.open_positions() {
            Ok(x) => x,
            Err(e) => {
                out.push(Sent {
                    words: format!(
                        "nothing sold: the positions could not be read after the cancels ({e})"
                    ),
                    ..Default::default()
                });
                return Ok((out, vec![]));
            }
        };
        let now = chrono::Utc::now();
        let shown = positions;
        let rooms: Vec<Result<Position>> = shown.iter().map(|p| self.sale_room(p, now)).collect();
        for (room, shown) in rooms.iter().zip(&shown) {
            let held_yes = shown.yes > 0.0;
            let not_sold = |why: String| Sent {
                asked: shown.yes.abs(),
                unfilled: shown.yes.abs(),
                words: format!("{}: not sold: {why}", shown.ticker),
                ..Default::default()
            };
            let p = match room {
                Ok(p) => p,
                Err(e) => {
                    out.push(not_sold(e.clone()));
                    continue;
                }
            };
            if let Some(bad) = stuck.iter().find(|x| x.0 == p.ticker && x.1 != held_yes) {
                out.push(not_sold(format!(
                    "an offer to sell there could not be cancelled first ({})",
                    bad.2
                )));
                continue;
            }
            if p.yes == 0.0 {
                out.push(not_sold(BEHIND.into()));
                continue;
            }
            let Some(worst) = hold.iter().find(|h| h.0 == p.ticker).map(|h| h.1) else {
                out.push(not_sold(
                    "it was not on the list you confirmed; ask again".into(),
                ));
                continue;
            };
            match limits::closing_at(p, p.yes.abs(), worst) {
                Ok(c) => out.push(self.place(&c, &new_coid(self.site()), "sell_everything")),
                Err(e) => out.push(not_sold(e)),
            }
        }
        let positions: Vec<Position> = rooms
            .into_iter()
            .zip(&shown)
            .map(|(r, s)| {
                r.unwrap_or_else(|_| Position {
                    yes: 0.0,
                    ..s.clone()
                })
            })
            .collect();
        for t in self.unseen_fills(&positions) {
            out.push(Sent {
                words: format!(
                    "{t}: not sold: Kalshi's positions do not show your fill there yet ({NOT_SEEN}); ask again in a moment"
                ),
                unfilled: 1.0,
                ..Default::default()
            });
        }
        Ok((out, positions))
    }
}
