//! The Accounts page and the money strip: what each broker account has and holds, as the brokers'
//! own reads give it. Display only: nothing here is read by a check, a size, a limit, a book or a
//! Send, nothing here writes to a broker, and a figure the broker did not give is never made up.

use std::collections::BTreeMap;
use std::sync::Mutex;

use alerts::Messenger;
use axum::Json;
use axum::extract::{ConnectInfo, Query, State};
use axum::http::HeaderMap;
use chrono::{DateTime, Duration, Utc};
use engine::OrderPort;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::account_days::Period;
use crate::broker::{Shelf, units};
use crate::{Answer, ApiError, App, Inner};

/// The least time between two of the page's own reads of Schwab and of Kalshi, and how new an
/// Alpaca or Webull account's money may be for the page's open to show it rather than read it
/// again (a builder default).
pub const PAGE_READ_EVERY: Duration = Duration::seconds(30);
/// A read older than this is marked stale with its age (a builder default).
pub const STALE_AFTER: Duration = Duration::seconds(90);
/// How many of this program's newest order rows per table are counted for the orders chip.
pub const ROWS_COUNTED: i64 = 500;
/// Each position line's Value and P&L are this program's arithmetic, not the broker's.
pub const LINES_WORKED: &str =
    "worked out: Value is price × shares, P&L is (price − average cost) × shares";

/// The least time between two of the money readers' tries of one Alpaca mode or one funded
/// Webull account (a builder default).
pub const MONEY_READ_EVERY: Duration = Duration::seconds(60);
/// The money readers read an Alpaca or Webull mode only when its ticket has not looked or worked
/// there for this long, so an open ticket reads for itself (a builder default: three of the
/// tickets' 10-second looks).
pub const TICKET_QUIET_FOR: Duration = Duration::seconds(30);

/// A page read kept with its time.
type Kept<T> = Mutex<Option<(DateTime<Utc>, Result<T, String>)>>;
/// The Kalshi page read with its time and the site it was read for.
type KeptKalshi = Option<(DateTime<Utc>, kalshi::Site, Result<Acct, String>)>;

#[derive(Default)]
pub struct AState {
    schwab: Kept<Vec<Acct>>,
    /// Kept with the site it was read for.
    kalshi: Mutex<KeptKalshi>,
    /// One page read of each at a time; a request that finds one running shows what is kept.
    schwab_reading: tokio::sync::Mutex<()>,
    kalshi_reading: tokio::sync::Mutex<()>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Figure {
    pub key: &'static str,
    pub label: &'static str,
    pub value: f64,
    pub src: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pnl {
    pub key: &'static str,
    pub label: &'static str,
    pub dollars: f64,
    pub pct: Option<f64>,
    pub src: String,
}

impl Pnl {
    /// Worked out by this program, not the broker's own figure.
    pub(crate) fn worked(&self) -> bool {
        self.src.starts_with("worked out")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub symbol: String,
    pub qty: f64,
    pub avg: Option<f64>,
    pub price: Option<f64>,
    pub value: Option<f64>,
    /// What was paid for the line, in dollars.
    pub cost: Option<f64>,
    pub pl: Option<f64>,
}

/// A working order at the broker, as a read of its open orders gave it.
#[derive(Clone, Debug, PartialEq)]
pub struct Work {
    /// This app's own row for the order, the number its Cancel takes; None when no such row is
    /// this very order and still cancelable here.
    pub id: Option<i64>,
    /// This app sent it, cancelable here or not.
    pub ours: bool,
    pub symbol: String,
    pub side: String,
    pub qty: Option<f64>,
    pub filled: Option<f64>,
    pub price: Option<f64>,
    pub kind: String,
    pub status: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Counts {
    pub working: u32,
    pub filled: u32,
    pub failed: u32,
    pub src: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Acct {
    pub key: String,
    /// What its kept days go under. Never shown.
    pub(crate) days_key: String,
    pub broker: &'static str,
    /// paper, live or demo.
    pub mode: &'static str,
    pub label: String,
    /// stock, crypto or prediction.
    pub kind: &'static str,
    pub read_at: Option<DateTime<Utc>>,
    pub problem: Option<String>,
    pub figures: Vec<Figure>,
    pub pnls: Vec<Pnl>,
    pub periods: Vec<Period>,
    /// Why it lacks a period.
    pub periods_why: Option<&'static str>,
    pub positions: Vec<Line>,
    /// The positions read answered: an empty list then means nothing is held.
    pub positions_read: bool,
    /// When the positions were read, where that is not read_at.
    pub positions_at: Option<DateTime<Utc>>,
    pub positions_src: String,
    /// The broker's working orders in this account, read with the positions.
    pub working: Vec<Work>,
    pub working_read: bool,
    pub working_at: Option<DateTime<Utc>>,
    pub working_src: String,
    /// Why the page's open did not read the positions and working orders, where no newer read
    /// came since.
    pub held_why: Option<String>,
    pub orders: Option<Counts>,
    pub view: &'static str,
    pub note: Option<String>,
    /// Said beside the figures while this broker's ticket switch is off.
    pub blocked: Option<&'static str>,
    /// The page's open is reading this account now.
    pub reading: bool,
    /// A card that only says the next step to set a broker up: left out of the sums' counts.
    pub uncounted: bool,
}

/// A page-open read of one Alpaca mode or Webull account: under way, or ended unread and why.
#[derive(Clone, Debug, PartialEq)]
pub enum Pending {
    Reading,
    NotRead { why: String, since: DateTime<Utc> },
}

/// A page-open read stopped because the ticket began work there: the ticket goes first.
pub const TICKET_BUSY: &str = "not read: ticket busy, Refresh";

/// A card's words while its ticket switch is off: the money is still read, orders are not sent.
pub const TICKET_OFF: &str = "ticket off: orders blocked";

impl Acct {
    fn new(key: String, broker: &'static str, mode: &'static str, label: String) -> Self {
        Acct {
            days_key: key.clone(),
            key,
            broker,
            mode,
            label,
            kind: "stock",
            read_at: None,
            problem: None,
            figures: vec![],
            pnls: vec![],
            periods: vec![],
            periods_why: None,
            positions: vec![],
            positions_read: false,
            positions_at: None,
            positions_src: String::new(),
            working: vec![],
            working_read: false,
            working_at: None,
            working_src: String::new(),
            held_why: None,
            orders: None,
            view: "/ticket",
            note: None,
            blocked: None,
            reading: false,
            uncounted: false,
        }
    }

    /// Marks the card with its page-open read: reading, or why it was not read where no newer
    /// read came since (in place of "not read yet" on a card never read).
    pub(crate) fn pending(&mut self, p: Option<&Pending>) {
        match p {
            Some(Pending::Reading) => self.reading = true,
            Some(Pending::NotRead { why, since }) if self.read_at.is_none_or(|t| t <= *since) => {
                self.problem = Some(match self.problem.take() {
                    Some(p) if self.read_at.is_some() => format!("{why}; {p}"),
                    _ => why.clone(),
                });
            }
            _ => {}
        }
    }

    /// The page's open read of the positions and working orders: reading, or why it was not
    /// read, said where no newer read of them came since.
    pub(crate) fn held_pending(&mut self, p: Option<&Pending>) {
        match p {
            Some(Pending::Reading) => self.reading = true,
            Some(Pending::NotRead { why, since })
                if self.positions_at.is_none_or(|t| t <= *since) =>
            {
                self.held_why = Some(why.clone());
            }
            _ => {}
        }
    }

    /// The working orders a read gave at `at`, from `src`; None when that read gave none.
    pub(crate) fn work(&mut self, at: Option<DateTime<Utc>>, src: String, work: Option<Vec<Work>>) {
        self.working_src = src;
        self.working_at = at;
        self.working_read = work.is_some();
        self.working = work.unwrap_or_default();
    }

    pub fn live(&self) -> bool {
        self.mode == "live"
    }

    pub fn figure(&self, key: &str) -> Option<f64> {
        self.figures.iter().find(|f| f.key == key).map(|f| f.value)
    }

    /// What is available to trade: the broker's buying power; Kalshi's cash, which is what it
    /// gives for that. Never cash in place of a buying power the broker did not give.
    pub fn available(&self) -> Option<f64> {
        if self.broker == "Kalshi" {
            return self.figure("cash");
        }
        self.figure("buying_power")
    }

    fn push(&mut self, key: &'static str, label: &'static str, value: Option<f64>, src: &str) {
        if let Some(v) = value.filter(|v| v.is_finite()) {
            self.figures.push(Figure {
                key,
                label,
                value: v,
                src: src.to_string(),
            });
        }
    }
}

fn num(s: &str) -> Option<f64> {
    s.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

fn num_opt(s: Option<&str>) -> Option<f64> {
    s.and_then(num)
}

pub(crate) fn mode_word(live: bool) -> &'static str {
    if live { "live" } else { "paper" }
}

/// The label Webull's own screens give each money field of its balance read.
fn webull_label(k: &str) -> Option<&'static str> {
    Some(match k {
        "day_buying_power" => "Intraday BP",
        "overnight_buying_power" => "Overnight BP",
        "night_trading_buying_power" => "Overnight trading BP",
        "option_buying_power" => "Options BP",
        "available_withdrawal" => "Available to withdraw",
        "init_margin" => "Initial Margin",
        "maintenance_margin" => "Maintenance Margin",
        "intraday_margin" => "Intraday Margin",
        "margin_excess" => "Margin excess",
        "held_amount" => "Held",
        "frozen_amount" => "Frozen",
        _ => return None,
    })
}

fn alpaca_label(k: &str) -> Option<&'static str> {
    Some(match k {
        "portfolio_value" => "Portfolio value",
        "regt_buying_power" => "Reg T BP",
        "daytrading_buying_power" => "Intraday BP",
        "non_marginable_buying_power" => "Non-marginable BP",
        "options_buying_power" => "Options BP",
        "initial_margin" => "Initial Margin",
        "maintenance_margin" => "Maintenance Margin",
        "long_market_value" => "Long value",
        "short_market_value" => "Short value",
        "sma" => "SMA",
        "pending_transfer_in" => "Transfer in, pending",
        "pending_transfer_out" => "Transfer out, pending",
        _ => return None,
    })
}

/// Lines from a ticket's look: symbol, shares, average cost and price as the broker gave them.
pub fn shelf_lines(shelf: &Shelf) -> Vec<Line> {
    shelf
        .positions
        .iter()
        // By row, not by symbol: an option can be listed under its stock's.
        .zip(&shelf.prices)
        .map(|((s, q), (_, avg, price, per))| line(s.clone(), *q as f64 / 1e9, *avg, *price, *per))
        .collect()
}

/// `per` is the shares one unit stands for. Where it is not known, `price` is the value of one
/// unit: the line then gives its value alone, never a price or a P&L beside an average it may
/// not match.
fn line(symbol: String, qty: f64, avg: Option<f64>, price: Option<f64>, per: Option<f64>) -> Line {
    let shares = per.map(|m| m * qty);
    let value = price.map(|p| cents(p * shares.unwrap_or(qty)));
    let price = price.filter(|_| per.is_some());
    let paid = |a: f64| shares.map(|n| a * n);
    Line {
        symbol,
        qty,
        avg,
        price,
        value,
        cost: avg.and_then(paid),
        pl: avg
            .zip(price)
            .zip(shares)
            .map(|((a, p), n)| cents((p - a) * n)),
    }
}

pub(crate) fn cents(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

/// Open P&L worked out from each line's average, price and shares, only when every line gives
/// both; with its percent of what the lines cost.
pub fn open_from_lines(lines: &[Line], src: &str) -> Option<Pnl> {
    if lines.is_empty() || lines.iter().any(|l| l.pl.is_none()) {
        return None;
    }
    let pl: f64 = lines.iter().filter_map(|l| l.pl).sum();
    let cost: f64 = lines.iter().filter_map(|l| l.cost).sum();
    Some(Pnl {
        key: "open",
        label: "Open P&L",
        dollars: pl,
        pct: (cost > 0.0).then(|| pl / cost * 100.0),
        src: format!("worked out from average, price and shares: {src}"),
    })
}

/// Alpaca's GET /v2/account money fields, as its ticket read them.
pub struct AlpacaMoney {
    pub number: String,
    pub cash: String,
    pub buying_power: String,
    pub equity: Option<String>,
    pub last_equity: Option<String>,
    pub figures: Vec<(&'static str, String)>,
}

/// `by` names who read the account at `at`: the ticket, or the money reader. The positions are
/// the ticket's, at their own read time.
pub fn alpaca_acct(
    live: bool,
    account: Option<&AlpacaMoney>,
    by: &str,
    shelf: &Shelf,
    at: Option<DateTime<Utc>>,
) -> Acct {
    alpaca_acct_by(live, account, by, shelf, "the ticket", at)
}

/// As alpaca_acct, the positions read by `held_by`.
pub fn alpaca_acct_by(
    live: bool,
    account: Option<&AlpacaMoney>,
    by: &str,
    shelf: &Shelf,
    held_by: &str,
    at: Option<DateTime<Utc>>,
) -> Acct {
    let mode = mode_word(live);
    let mut a = Acct::new(
        format!("alpaca:{mode}"),
        "Alpaca",
        mode,
        account.map_or_else(|| "Alpaca".to_string(), |x| format!("Alpaca {}", x.number)),
    );
    a.view = "/ticket?broker=alpaca";
    a.read_at = at;
    a.note = Some("One Alpaca account holds both stocks and coins.".into());
    a.positions_at = shelf.at;
    let src = format!("Alpaca's {mode} account, GET /v2/account, as {by} last read it");
    a.positions_src = format!(
        "Alpaca's {mode} positions, GET /v2/positions, as {held_by} last read them: long stock positions only (coins and shorts not listed), working sales not taken off"
    );
    let Some(x) = account else { return a };
    let equity = num_opt(x.equity.as_deref());
    a.push(
        "equity",
        "Total Account Value",
        equity,
        &format!("{src} (equity)"),
    );
    a.push("cash", "Cash", num(&x.cash), &format!("{src} (cash)"));
    a.push(
        "buying_power",
        "Buying power",
        num(&x.buying_power),
        &format!("{src} (buying_power)"),
    );
    for (k, v) in &x.figures {
        if let Some(l) = alpaca_label(k) {
            a.push(k, l, num(v), &format!("{src} ({k})"));
        }
    }
    a.positions = shelf_lines(shelf);
    a.positions_read = shelf.at.is_some();
    if let Some(p) = open_from_lines(&a.positions, &a.positions_src) {
        a.pnls.push(p);
    }
    if let (Some(e), Some(last)) = (equity, num_opt(x.last_equity.as_deref())) {
        a.pnls.push(Pnl {
            key: "day",
            label: "Day's P&L",
            dollars: e - last,
            pct: (last > 0.0).then(|| (e - last) / last * 100.0),
            src: format!("worked out: equity less last_equity, from {src}"),
        });
    }
    a
}

/// Webull's balance money fields, as its ticket's look gave them.
pub struct WebullMoney {
    pub cash: Option<String>,
    pub settled_cash: Option<String>,
    pub unsettled_cash: Option<String>,
    pub buying_power: Option<String>,
    pub net_liquidation: Option<String>,
    pub figures: Vec<(&'static str, String)>,
}

/// `by` names who read the balance at `at`: the ticket, or the money reader. The positions are
/// the ticket's, at their own read time.
pub fn webull_acct(
    live: bool,
    account_id: &str,
    label: &str,
    balance: Option<&WebullMoney>,
    by: &str,
    shelf: &Shelf,
    at: Option<DateTime<Utc>>,
) -> Acct {
    let mode = mode_word(live);
    let mut a = Acct::new(
        format!("webull:{mode}:{account_id}"),
        "Webull",
        mode,
        format!("Webull {label}"),
    );
    a.view = "/ticket?broker=webull";
    a.read_at = at;
    a.positions_at = shelf.at;
    let src =
        format!("Webull's {mode} balance, GET /trading/assets/balances/get, as {by} last read it");
    a.positions_src = format!(
        "Webull's {mode} positions, GET /trading/assets/positions/list, as the ticket last read them: long positions only, working sales not taken off"
    );
    let Some(b) = balance else { return a };
    a.push(
        "equity",
        "Total Account Value",
        num_opt(b.net_liquidation.as_deref()),
        &format!("{src} (net liquidation value)"),
    );
    a.push(
        "cash",
        "Cash",
        num_opt(b.cash.as_deref()),
        &format!("{src} (cash balance)"),
    );
    a.push(
        "settled",
        "Settled cash",
        num_opt(b.settled_cash.as_deref()),
        &format!("{src} (settled_cash)"),
    );
    a.push(
        "unsettled",
        "Unsettled cash",
        num_opt(b.unsettled_cash.as_deref()),
        &format!("{src} (unsettled_cash)"),
    );
    a.push(
        "buying_power",
        "Buying power",
        num_opt(b.buying_power.as_deref()),
        &format!("{src} (buying_power, or day_buying_power where it gives none)"),
    );
    for (k, v) in &b.figures {
        if let Some(l) = webull_label(k) {
            a.push(k, l, num(v), &format!("{src} ({k})"));
        }
    }
    a.positions = shelf_lines(shelf);
    a.positions_read = shelf.at.is_some();
    let given = |k: &str| {
        b.figures
            .iter()
            .find(|(x, _)| *x == k)
            .and_then(|(_, v)| num(v))
    };
    match given("unrealized_profit_loss") {
        Some(d) => a.pnls.push(Pnl {
            key: "open",
            label: "Open P&L",
            dollars: d,
            pct: None,
            src: format!("{src} (unrealized_profit_loss)"),
        }),
        None => {
            if let Some(p) = open_from_lines(&a.positions, &a.positions_src) {
                a.pnls.push(p);
            }
        }
    }
    if let Some(d) = given("day_profit_loss") {
        a.pnls.push(Pnl {
            key: "day",
            label: "Day's P&L",
            dollars: d,
            pct: None,
            src: format!("{src} (day_profit_loss)"),
        });
    }
    a
}

/// Webull's crypto account, named from the kept account list and never read here: its balance
/// and positions calls share the coin lane's room with coin sales.
pub fn webull_coin_acct(live: bool, account_id: &str, label: &str) -> Acct {
    let mode = mode_word(live);
    let mut a = Acct::new(
        format!("webull:{mode}:{account_id}"),
        "Webull",
        mode,
        format!("Webull {label}"),
    );
    a.view = "/ticket?broker=webull";
    a.kind = "crypto";
    a.problem = Some(
        "not read here: its reads are kept for coin sales; see the coin form on the Webull ticket"
            .into(),
    );
    a
}

/// One Schwab position as its read gave it.
pub struct SchwabHolding {
    pub symbol: String,
    pub qty: f64,
    /// Shares one unit stands for: none where Schwab does not say.
    pub per: Option<f64>,
    pub average: Option<f64>,
    pub market_value: Option<f64>,
    pub day_pl: Option<f64>,
}

/// Schwab's account type and the balances its read gave.
pub struct SchwabMoney {
    pub kind: Option<String>,
    pub cash: Option<f64>,
    pub buying_power: Option<f64>,
}

pub fn schwab_acct(
    key: &str,
    masked: &str,
    positions: &[SchwabHolding],
    facts: &SchwabMoney,
    at: DateTime<Utc>,
) -> Acct {
    let mut a = Acct::new(
        format!("schwab:{key}"),
        "Schwab",
        "live",
        match &facts.kind {
            Some(k) => format!("Schwab {masked} ({k})"),
            None => format!("Schwab {masked}"),
        },
    );
    a.view = "/ticket?broker=schwab";
    a.read_at = Some(at);
    a.positions_read = true;
    let src = "Schwab's account, GET accounts/{account}?fields=positions (currentBalances), as the Accounts page last read it";
    a.push(
        "cash",
        "Cash available",
        facts.cash,
        &format!("{src} (cashAvailableForTrading)"),
    );
    a.push(
        "buying_power",
        "Buying power",
        facts.buying_power,
        &format!("{src} (buyingPower, or cashAvailableForTrading where it gives none)"),
    );
    a.positions_src = "Schwab's positions, GET accounts/{account}?fields=positions, as the Accounts page last read them".into();
    a.positions = positions
        .iter()
        .map(|p| {
            let qty = p.qty;
            let price = p.market_value.filter(|_| qty != 0.0).map(|v| v / qty);
            line(p.symbol.clone(), qty, p.average, price, p.per)
        })
        .collect();
    if let Some(p) = open_from_lines(&a.positions, &a.positions_src) {
        a.pnls.push(p);
    }
    if !positions.is_empty() && positions.iter().all(|p| p.day_pl.is_some()) {
        a.pnls.push(Pnl {
            key: "day",
            label: "Day's P&L",
            dollars: positions.iter().filter_map(|p| p.day_pl).sum(),
            pct: None,
            src: format!(
                "worked out: each position's currentDayProfitLoss added, from {}",
                a.positions_src
            ),
        });
    }
    a
}

pub fn kalshi_acct(
    site: kalshi::Site,
    balance: &kalshi::Balance,
    positions: &[(String, &'static str, f64, f64, Option<f64>)],
    at: DateTime<Utc>,
) -> Acct {
    let mut a = Acct::new(
        format!("kalshi:{}", site.dir()),
        "Kalshi",
        kalshi_mode(site),
        format!("Kalshi {}", site.word()),
    );
    a.kind = "prediction";
    a.view = "/kalshi";
    a.read_at = Some(at);
    a.positions_read = true;
    let src = format!(
        "Kalshi {} site, GET /portfolio/balance, as the Accounts page last read it",
        site.word()
    );
    let cents = |c: i64| c as f64 / 100.0;
    a.push(
        "cash",
        "Cash",
        Some(cents(balance.cents)),
        &format!("{src} (balance)"),
    );
    a.push(
        "positions_value",
        "Positions value",
        balance.portfolio_cents.map(cents),
        &format!("{src} (portfolio_value)"),
    );
    if let Some(rows) = &balance.by_index {
        a.note = Some(
            rows.iter()
                .map(|(i, c)| format!("index {i}: {}", kalshi::dollars(*c)))
                .collect::<Vec<_>>()
                .join(" · "),
        );
    }
    a.positions_src = format!(
        "Kalshi {} site, GET /portfolio/positions; price is the best bid from GET /markets",
        site.word()
    );
    a.positions = positions
        .iter()
        .map(|(t, side, held, cost_cents, bid)| {
            let avg = (*held > 0.0).then(|| cost_cents / held / 100.0);
            line(
                format!("{t} {side}"),
                *held,
                avg,
                bid.map(|b| b / 100.0),
                Some(1.0),
            )
        })
        .collect();
    if let Some(p) = open_from_lines(&a.positions, &a.positions_src) {
        a.pnls.push(p);
    }
    a
}

/// One Moomoo LIVE account's money in USD as Moomoo's funds read gave it. `cash_power` is the
/// cash buying power, never the margin one.
#[derive(Clone, Debug, PartialEq)]
pub struct MoomooMoney {
    pub cash_power: f64,
    pub cash: f64,
    pub available: f64,
    pub total_assets: f64,
    pub frozen_cash: f64,
}

/// A Moomoo card's words: there is no Moomoo ticket, so nothing here can send an order.
pub const MOOMOO_READ_ONLY: &str = "no Moomoo ticket yet: read only";

/// One Moomoo LIVE account as the money reader read it at `at`: `key` is made from its whole id
/// (never its digits), `short` is its id's last four digits, `kind` Moomoo's account type with
/// its markets.
pub fn moomoo_acct(
    key: &str,
    short: &str,
    kind: &str,
    money: Result<&MoomooMoney, &str>,
    at: DateTime<Utc>,
) -> Acct {
    let mut a = Acct::new(
        key.to_string(),
        "Moomoo",
        "live",
        format!("Moomoo {short} ({kind})"),
    );
    a.view = "";
    a.blocked = Some(MOOMOO_READ_ONLY);
    a.positions_src = "Moomoo's positions are not read on this page".into();
    let m = match money {
        Ok(m) => m,
        Err(e) => {
            a.problem = Some(e.to_string());
            return a;
        }
    };
    a.read_at = Some(at);
    let src = "Moomoo's LIVE funds, GET /api/v1.0/accounts/{account}/funds?currency=USD, as the money reader last read them";
    a.push(
        "buying_power",
        "Buying power",
        Some(m.cash_power),
        &format!("{src} (us_net_cash_power: cash buying power, never the margin power)"),
    );
    a.push("cash", "Cash", Some(m.cash), &format!("{src} (cash)"));
    a.push(
        "available_funds",
        "Available funds",
        Some(m.available),
        &format!("{src} (available_funds)"),
    );
    a.push(
        "equity",
        "Total assets",
        Some(m.total_assets),
        &format!("{src} (total_assets)"),
    );
    a.push(
        "frozen_cash",
        "Frozen cash",
        Some(m.frozen_cash),
        &format!("{src} (frozen_cash)"),
    );
    a
}

/// The one Moomoo LIVE card while no account has been read, saying why.
pub fn moomoo_unread(why: &str) -> Acct {
    let mut a = Acct::new("moomoo:live".into(), "Moomoo", "live", "Moomoo".into());
    a.view = "";
    a.problem = Some(why.to_string());
    a
}

/// The one Moomoo LIVE card while there is no live key yet: it says the next step and counts in
/// no sum.
pub fn moomoo_keyless(why: &str) -> Acct {
    let mut a = moomoo_unread(why);
    a.uncounted = true;
    a
}

/// Which chip of the orders dropdown a row of this program's own order tables counts in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bucket {
    Working,
    Filled,
    Failed,
    None,
}

const ENDED: [&str; 10] = [
    "filled",
    "canceled",
    "cancelled",
    "expired",
    "rejected",
    "replaced",
    "done_for_day",
    "failed",
    "stopped",
    "executed",
];
const FAILED: [&str; 6] = [
    "canceled",
    "cancelled",
    "expired",
    "rejected",
    "failed",
    "stopped",
];

pub fn bucket(status: &str, state: Option<&str>, filled: bool, today: bool) -> Bucket {
    let status = status.trim().to_ascii_lowercase();
    let state = state.map(|s| s.trim().to_ascii_lowercase().replace([' ', '-'], "_"));
    let ended = state.as_deref().is_some_and(|s| ENDED.contains(&s));
    match status.as_str() {
        "sending" | "unclear" | "trying" => return Bucket::Working,
        "sent" | "placed" | "accepted" | "resting" | "working" if !ended => {
            return Bucket::Working;
        }
        _ => {}
    }
    if !today {
        return Bucket::None;
    }
    if filled || state.as_deref() == Some("filled") {
        return Bucket::Filled;
    }
    let failed_state = state.as_deref().is_some_and(|s| FAILED.contains(&s));
    let failed_status = matches!(
        status.as_str(),
        "not_sent" | "refused" | "rejected" | "failed" | "canceled" | "cancelled"
    );
    if failed_state || failed_status {
        Bucket::Failed
    } else {
        Bucket::None
    }
}

pub fn count(rows: impl Iterator<Item = Bucket>, src: String) -> Counts {
    let mut c = Counts {
        src,
        ..Default::default()
    };
    for b in rows {
        match b {
            Bucket::Working => c.working += 1,
            Bucket::Filled => c.filled += 1,
            Bucket::Failed => c.failed += 1,
            Bucket::None => {}
        }
    }
    c
}

pub(crate) fn filled_text(f: Option<&str>) -> bool {
    f.and_then(units).unwrap_or(0) > 0
}

fn schwab_counts(st: &store::Store, key: &str, day: &str) -> Option<Counts> {
    let rows = st.schwab_steps(ROWS_COUNTED).ok()?;
    Some(count(
        rows.iter()
            .filter(|r| r.account_key == key && r.kind == "place")
            .map(|r| {
                bucket(
                    &r.status,
                    r.state.as_deref(),
                    false,
                    r.created_at.as_str() >= day,
                )
            }),
        format!(
            "table schwab_orders: this ticket's own orders in this account, the newest {ROWS_COUNTED}, today in New York"
        ),
    ))
}

fn kalshi_counts(rows: &[store::KalshiOrderRow], day: &str) -> Counts {
    count(
        rows.iter().map(|r| {
            bucket(
                &r.status,
                None,
                r.filled > 0.0,
                r.created_at.as_str() >= day,
            )
        }),
        format!(
            "table kalshi_orders: this program's own orders on this site without a stop's tries that sold nothing, the newest {ROWS_COUNTED}, today in New York"
        ),
    )
}

/// The sums of one side (paper, or live), never the two together: Kalshi's Demo counts with
/// paper. Each sum says how many accounts it counts, how many of those are stale, and how many it
/// leaves out.
pub fn totals(accts: &[Acct], live: bool, now: DateTime<Utc>) -> Value {
    let side: Vec<&Acct> = accts
        .iter()
        .filter(|a| a.live() == live && !a.uncounted)
        .collect();
    let old = |a: &Acct| age_s(a.read_at, now).is_none_or(|s| s > STALE_AFTER.num_seconds());
    let sum = |f: &dyn Fn(&Acct) -> Option<f64>| {
        let got: Vec<f64> = side.iter().filter_map(|a| f(a)).collect();
        json!({
            "value": (!got.is_empty()).then(|| got.iter().sum::<f64>()),
            "counted": got.len(),
            "stale": side.iter().filter(|a| f(a).is_some() && old(a)).count(),
            "left_out": side.len() - got.len(),
        })
    };
    let mut brokers: Vec<&str> = vec![];
    for a in &side {
        if !brokers.contains(&a.broker) {
            brokers.push(a.broker);
        }
    }
    json!({
        "side": if live { "live" } else { "paper" },
        "accounts": side.len(),
        "available": sum(&|a: &Acct| a.available()),
        "cash": sum(&|a: &Acct| a.figure("cash")),
        "value": sum(&|a: &Acct| a.figure("equity")),
        "by_broker": brokers.iter().map(|b| {
            let mine: Vec<Acct> = side.iter().filter(|a| a.broker == *b).map(|a| (*a).clone()).collect();
            let got: Vec<f64> = mine.iter().filter_map(Acct::available).collect();
            json!({
                "broker": b,
                "available": (!got.is_empty()).then(|| got.iter().sum::<f64>()),
                "counted": got.len(),
                "stale": mine.iter().filter(|a| a.available().is_some() && old(a)).count(),
                "left_out": mine.len() - got.len(),
            })
        }).collect::<Vec<_>>(),
        "src": "the accounts listed, each from its own read; an account not read, or one whose broker gives no such figure, is left out and counted",
    })
}

/// Each broker's own signed-in site, where its transfer page is: fixed, with nothing of the
/// account in them. Opened in a new tab by "Move at".
pub const WEBULL_SITE: &str = "https://app.webull.com/";
pub const ALPACA_SITE: &str = "https://app.alpaca.markets/";
pub const SCHWAB_SITE: &str = "https://client.schwab.com/";
pub const MOOMOO_SITE: &str = "https://www.moomoo.com/";

/// Moving money between a broker's own accounts: what each API allows.
pub fn moves() -> Value {
    json!([
        {"broker": "Kalshi", "how": "page", "url": "/kalshi",
         "words": "Move cash between exchange indexes on the Kalshi page.",
         "src": "Kalshi's API, its balance breakdown and move between exchange indexes (built on the Kalshi page)"},
        {"broker": "Webull", "how": "site", "url": WEBULL_SITE,
         "words": "Move at Webull.",
         "src": "Webull's individual Trading API (its Trade API overview and Activities reference): accounts, balance and positions read; transfers listed read-only; no move between accounts. Journals are its Broker API's, for partners."},
        {"broker": "Alpaca", "how": "site", "url": ALPACA_SITE,
         "words": "Move at Alpaca.",
         "src": "Alpaca's Trading API reference: no journal or transfer between accounts; POST /v1/journals is its Broker API's, for partners."},
        {"broker": "Schwab", "how": "site", "url": SCHWAB_SITE,
         "words": "Move at Schwab.",
         "src": "Schwab's Trader API as this program uses it (crates/schwab: accounts, orders, transactions, quotes): no transfer endpoint; Schwab's developer page could not be read to check further."},
        {"broker": "Moomoo", "how": "site", "url": MOOMOO_SITE,
         "words": "Move at Moomoo.",
         "src": "Moomoo's Web API trading pages: accounts, funds, positions and orders; no move between accounts (crates/moomoo_trade asks none)."},
    ])
}

/// The screen_marks row that keeps which accounts and chips the screen shows. Display only: no
/// check, size, limit, book, reader or Send reads it.
pub const SHOWN_MARK: &str = "accounts_shown";
pub const BROKERS: [&str; 5] = ["Alpaca", "Webull", "Moomoo", "Schwab", "Kalshi"];
/// What a top-bar chip can show: buying power, open P&L, day P&L, positions, working orders.
pub const CHIP_FIELDS: [&str; 5] = ["bp", "open", "day", "positions", "working"];
const MOST_KEYS: usize = 200;

/// Which brokers and accounts are hidden, and how the top bar's chips are drawn. Every field is
/// optional: nothing kept shows every account and every chip with all its fields, in the strip's
/// order.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shown {
    #[serde(default)]
    pub brokers: Vec<String>,
    #[serde(default)]
    pub accounts: Vec<String>,
    /// The chip fields switched off for every chip.
    #[serde(default)]
    pub fields_off: Vec<String>,
    /// An account's own chip fields switched off, in place of fields_off.
    #[serde(default)]
    pub fields_by: BTreeMap<String, Vec<String>>,
    /// The chips' order by account key; an account not named follows in the strip's order.
    #[serde(default)]
    pub order: Vec<String>,
    /// Accounts with no chip on the bar, still in the strip and on the Accounts page.
    #[serde(default)]
    pub chips_off: Vec<String>,
}

fn key_ok(k: &str) -> bool {
    !k.is_empty() && k.len() <= 120 && k.chars().all(|c| !c.is_control())
}

fn tidy(v: &[String]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for x in v {
        if !out.contains(x) {
            out.push(x.clone());
        }
    }
    out
}

impl Shown {
    pub fn hides(&self, a: &Acct) -> bool {
        self.brokers.iter().any(|b| b == a.broker) || self.accounts.contains(&a.key)
    }

    pub fn read(st: &store::Store) -> Shown {
        st.mark(SHOWN_MARK)
            .ok()
            .flatten()
            .and_then(|v| serde_json::from_str(&v).ok())
            .unwrap_or_default()
    }

    /// The same settings with each list once and in its order, or why they cannot be kept.
    pub fn checked(&self) -> Result<Shown, String> {
        if let Some(b) = self.brokers.iter().find(|b| !BROKERS.contains(&b.as_str())) {
            return Err(format!("no broker {b:?}"));
        }
        let fields_ok = |v: &[String]| {
            v.iter()
                .find(|f| !CHIP_FIELDS.contains(&f.as_str()))
                .map_or(Ok(()), |f| Err(format!("no chip field {f:?}")))
        };
        fields_ok(&self.fields_off)?;
        for v in self.fields_by.values() {
            fields_ok(v)?;
        }
        let mut keys = self
            .accounts
            .iter()
            .chain(&self.order)
            .chain(&self.chips_off)
            .chain(self.fields_by.keys());
        if let Some(k) = keys.find(|k| !key_ok(k)) {
            return Err(format!("not an account key: {k:?}"));
        }
        if [
            self.accounts.len(),
            self.order.len(),
            self.chips_off.len(),
            self.fields_by.len(),
        ]
        .iter()
        .any(|n| *n > MOST_KEYS)
        {
            return Err(format!("more than {MOST_KEYS} accounts in one list"));
        }
        Ok(Shown {
            brokers: tidy(&self.brokers),
            accounts: tidy(&self.accounts),
            fields_off: tidy(&self.fields_off),
            fields_by: self
                .fields_by
                .iter()
                .map(|(k, v)| (k.clone(), tidy(v)))
                .collect(),
            order: tidy(&self.order),
            chips_off: tidy(&self.chips_off),
        })
    }

    /// Said in the changes table: counts only, never an account's key.
    pub fn words(&self) -> String {
        let brokers = if self.brokers.is_empty() {
            "none".to_string()
        } else {
            self.brokers.join(", ")
        };
        let fields = if self.fields_off.is_empty() {
            "all".to_string()
        } else if CHIP_FIELDS
            .iter()
            .all(|f| self.fields_off.iter().any(|x| x == f))
        {
            "none".to_string()
        } else {
            CHIP_FIELDS
                .iter()
                .filter(|f| !self.fields_off.iter().any(|x| x == *f))
                .copied()
                .collect::<Vec<_>>()
                .join(", ")
        };
        format!(
            "brokers hidden: {brokers}; accounts hidden: {}; chips off the bar: {}; chip fields: {fields}; accounts with their own fields: {}; chips ordered: {}",
            self.accounts.len(),
            self.chips_off.len(),
            self.fields_by.len(),
            self.order.len()
        )
    }

    pub fn json(&self) -> Value {
        json!({
            "brokers": self.brokers,
            "accounts": self.accounts,
            "fields_off": self.fields_off,
            "fields_by": self.fields_by,
            "order": self.order,
            "chips_off": self.chips_off,
            "src": format!("table screen_marks, row key={SHOWN_MARK}; display only"),
        })
    }
}

fn age_s(at: Option<DateTime<Utc>>, now: DateTime<Utc>) -> Option<i64> {
    at.map(|t| (now - t).num_seconds().max(0))
}

pub fn acct_json(a: &Acct, now: DateTime<Utc>) -> Value {
    let age = age_s(a.read_at, now);
    json!({
        "key": a.key,
        "broker": a.broker,
        "mode": a.mode,
        "live": a.live(),
        "uncounted": a.uncounted,
        "label": a.label,
        "kind": a.kind,
        "read": a.read_at.is_some() && !a.figures.is_empty(),
        "read_at": a.read_at.map(store::stamp),
        "age_s": age,
        "stale": age.is_none_or(|s| s > STALE_AFTER.num_seconds()),
        "problem": a.problem,
        "available": a.available(),
        "cash": a.figure("cash"),
        "figures": a.figures.iter().map(|f| json!({"key": f.key, "label": f.label, "value": f.value, "src": f.src})).collect::<Vec<_>>(),
        "pnls": a.pnls.iter().map(|p| json!({
            "key": p.key, "label": p.label, "dollars": p.dollars, "pct": p.pct, "src": p.src,
            "worked": p.worked(),
        })).collect::<Vec<_>>(),
        "periods": a.periods.iter().map(|p| json!({
            "key": p.key, "label": p.label, "dollars": p.dollars, "from": p.from.to_string(), "late": p.late,
            "missing": p.missing, "waits": p.waits, "worked": p.worked, "src": p.src,
        })).collect::<Vec<_>>(),
        "periods_why": a.periods_why,
        "positions": a.positions.iter().map(|l| json!({
            "symbol": l.symbol, "qty": l.qty, "avg": l.avg, "price": l.price, "value": l.value, "cost": l.cost, "pl": l.pl,
        })).collect::<Vec<_>>(),
        "positions_read": a.positions_read,
        "positions_read_at": a.positions_at.map(store::stamp),
        "positions_age_s": age_s(a.positions_at, now),
        "positions_src": a.positions_src,
        "working": a.working.iter().map(|w| json!({
            "id": w.id, "ours": w.ours, "symbol": w.symbol, "side": w.side, "qty": w.qty, "filled": w.filled, "price": w.price,
            "kind": w.kind, "status": w.status,
        })).collect::<Vec<_>>(),
        "working_read": a.working_read,
        "working_read_at": a.working_at.map(store::stamp),
        "working_age_s": age_s(a.working_at, now),
        "working_src": a.working_src,
        "held_why": a.held_why,
        "lines_worked": LINES_WORKED,
        "orders": a.orders.as_ref().map(|c| json!({"working": c.working, "filled": c.filled, "failed": c.failed, "src": c.src})),
        "view": a.view,
        "note": a.note,
        "blocked": a.blocked,
        "reading": a.reading,
    })
}

/// Every account, each marked hidden or not; the totals count only the accounts shown and say how
/// many of their side are hidden.
pub fn page_json(accts: &[Acct], now: DateTime<Utc>, shown: &Shown) -> Value {
    let kept: Vec<Acct> = accts.iter().filter(|a| !shown.hides(a)).cloned().collect();
    let side = |live: bool| {
        let mut t = totals(&kept, live, now);
        t["hidden"] = json!(
            accts
                .iter()
                .filter(|a| a.live() == live && shown.hides(a))
                .count()
        );
        t
    };
    json!({
        "accounts": accts.iter().map(|a| {
            let mut j = acct_json(a, now);
            j["hidden"] = json!(shown.hides(a));
            j
        }).collect::<Vec<_>>(),
        "totals": [side(false), side(true)],
        "shown": shown.json(),
        "moves": moves(),
        "books_words": "A money move is not an order: it changes no book. The books' money is the program's own, set on Limits.",
        "at": store::stamp(now),
    })
}

pub(crate) fn off(broker: &'static str, live: bool, why: &str) -> Acct {
    let mode = mode_word(live);
    let mut a = Acct::new(
        format!("{}:{mode}", broker.to_lowercase()),
        broker,
        mode,
        broker.to_string(),
    );
    a.problem = Some(why.to_string());
    a.view = if broker == "Alpaca" {
        "/ticket?broker=alpaca"
    } else {
        "/ticket?broker=webull"
    };
    a
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    /// Every account. Alpaca and Webull are what their tickets' looks and the money readers last
    /// read, Moomoo LIVE what its money reader last read: nothing here asks those brokers
    /// anything or takes a lock a ticket waits on. `deep`
    /// (the page's own open or Refresh) reads Schwab and Kalshi, each at most every
    /// PAGE_READ_EVERY and one read at a time.
    pub(crate) async fn all_accounts(&self, deep: bool) -> Vec<Acct> {
        let now = self.host.now();
        let day = crate::ticket_guard::day_start(now);
        let mut out = vec![];
        for live in [false, true] {
            out.push(self.alpaca_money_card(live, &day));
        }
        for live in [false, true] {
            out.extend(self.webull_money_cards(live, &day));
        }
        out.extend(self.moomoo_money_cards());
        out.extend(self.schwab_accounts(deep, now, &day).await);
        out.push(self.kalshi_account(deep, now, &day).await);
        out
    }

    /// Starts the brokers' reads that answer later: the money readers', and with `page` the page's
    /// open or Refresh's own.
    pub(crate) fn start_account_reads(&self, page: bool) {
        if page {
            self.alpaca_page_reads();
            self.webull_page_reads();
        }
        self.alpaca_money_reads();
        self.webull_money_reads();
        self.moomoo_money_reads(page);
    }

    /// The stock accounts at Alpaca, Webull and Schwab as last read: asks no broker anything.
    /// Schwab is left out while it is signed out.
    pub(crate) fn stock_accounts(&self) -> Vec<Acct> {
        let day = crate::ticket_guard::day_start(self.host.now());
        let mut out = vec![];
        for live in [false, true] {
            out.push(self.alpaca_money_card(live, &day));
            out.extend(self.webull_money_cards(live, &day));
        }
        if schwab::market::signed_in(&self.root, Utc::now()) {
            match self.accounts.schwab.lock().expect("accounts").clone() {
                Some((_, Ok(l))) => out.extend(l),
                Some((_, Err(e))) => out.push(schwab_unread(&e)),
                None => out.push(schwab_unread("not read yet")),
            }
        }
        out.retain(|a| a.kind == "stock");
        out
    }

    /// Every stock account that is set up, real money first, for a page that only shows them: asks
    /// no broker anything. With each, why its holdings are not known, if so.
    pub(crate) fn accounts_shown(&self) -> Vec<(Acct, Option<Unread>)> {
        let mut all = self.stock_accounts();
        let signed_in = schwab::market::signed_in(&self.root, Utc::now());
        if !signed_in && schwab::keep::app_saved(&self.root) {
            all.push(schwab_unread("signed out"));
        }
        all.extend(self.moomoo_money_cards());
        all.retain(|a| a.kind == "stock" && !a.uncounted);
        all.retain(|a| match a.broker {
            _ if a.read_at.is_some() => true,
            "Alpaca" => self.alpaca_keyed(a.live()),
            "Webull" => self.webull_keyed(a.live()),
            _ => true,
        });
        all.sort_by_key(|a| !a.live());
        let with_why = |mut a: Acct| {
            // One worth nothing holds nothing.
            a.positions_read |= a.broker == "Webull" && a.figure("equity") == Some(0.0);
            let why = (!a.positions_read).then(|| unread(&a, signed_in));
            (a, why)
        };
        all.into_iter().map(with_why).collect()
    }

    async fn schwab_accounts(&self, deep: bool, now: DateTime<Utc>, day: &str) -> Vec<Acct> {
        let fresh = |k: &Option<(DateTime<Utc>, _)>| {
            k.as_ref()
                .is_some_and(|(t, _)| now >= *t && now - *t < PAGE_READ_EVERY)
        };
        let one = deep
            .then(|| self.accounts.schwab_reading.try_lock().ok())
            .flatten();
        if one.is_some() && !fresh(&self.accounts.schwab.lock().expect("accounts")) {
            let r = crate::schwab_ticket::accounts_seen(&self.app())
                .await
                .map(|l| {
                    l.into_iter()
                        .map(|s| match &s.facts {
                            Ok((p, f)) => {
                                let mut a = schwab_acct(&s.key, &s.masked, p, f, now);
                                a.orders = schwab_counts(self.store(), &s.key, day);
                                a
                            }
                            Err(e) => {
                                let mut a = Acct::new(
                                    format!("schwab:{}", s.key),
                                    "Schwab",
                                    "live",
                                    format!("Schwab {}", s.masked),
                                );
                                a.view = "/ticket?broker=schwab";
                                a.problem = Some(e.clone());
                                a
                            }
                        })
                        .collect()
                });
            *self.accounts.schwab.lock().expect("accounts") = Some((now, r));
        }
        let blocked = (!self.schwab_trading_on()).then_some(TICKET_OFF);
        match self.accounts.schwab.lock().expect("accounts").clone() {
            Some((_, Ok(l))) => l.into_iter().map(|a| Acct { blocked, ..a }).collect(),
            Some((_, Err(e))) => vec![schwab_unread(&e)],
            None => vec![schwab_unread(
                "read on the Accounts page only: open it or press Refresh",
            )],
        }
    }

    async fn kalshi_account(&self, deep: bool, now: DateTime<Utc>, day: &str) -> Acct {
        let one = deep
            .then(|| self.accounts.kalshi_reading.try_lock().ok())
            .flatten();
        let site = kalshi::site_in_use(self.store());
        let fresh = kalshi_fresh(&self.accounts.kalshi.lock().expect("accounts"), site, now);
        if one.is_some() && !fresh {
            let kept = match crate::kalshi_page::accounts_seen(&self.app()).await {
                Ok(k) => {
                    let mut a = kalshi_acct(k.site, &k.balance, &k.positions, now);
                    a.orders = Some(kalshi_counts(&k.orders, day));
                    (now, k.site, Ok(a))
                }
                Err(e) => (now, site, Err(e)),
            };
            *self.accounts.kalshi.lock().expect("accounts") = Some(kept);
        }
        let site = kalshi::site_in_use(self.store());
        let mut a = kept_kalshi(self.accounts.kalshi.lock().expect("accounts").clone(), site);
        // Demo is always on; Live trades only while Live trading is on for this Kalshi account.
        let live_off = site == kalshi::Site::Live
            && !kalshi::account(&self.root, self.store(), site)
                .is_ok_and(|acct| self.store().kalshi_live_on(&acct).unwrap_or(false));
        if live_off && !a.figures.is_empty() {
            a.blocked = Some(TICKET_OFF);
        }
        a
    }
}

/// A kept Kalshi read, its failure included, is fresh only for the site it was read for: after a
/// switch of site the next Refresh reads at once.
fn kalshi_fresh(kept: &KeptKalshi, site: kalshi::Site, now: DateTime<Utc>) -> bool {
    kept.as_ref()
        .is_some_and(|(t, s, _)| *s == site && now >= *t && now - *t < PAGE_READ_EVERY)
}

/// The kept Kalshi read, shown only for the site it was read for when that is the site in use
/// now, its failure included; an unread card names the site in use.
fn kept_kalshi(kept: KeptKalshi, site: kalshi::Site) -> Acct {
    match kept {
        Some((_, s, Ok(a))) if s == site && a.mode == kalshi_mode(site) => a,
        Some((_, s, Err(e))) if s == site => kalshi_unread(site, &e),
        Some(_) => kalshi_unread(
            site,
            "the site in use changed since the last read: press Refresh",
        ),
        None => kalshi_unread(
            site,
            "read on the Accounts page only: open it or press Refresh",
        ),
    }
}

fn kalshi_mode(site: kalshi::Site) -> &'static str {
    match site {
        kalshi::Site::Live => "live",
        kalshi::Site::Demo => "demo",
    }
}

/// Why what an account holds is not known.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Unread {
    /// It is not read here, and that is how it stands.
    Stands(&'static str),
    /// Nothing went wrong: it was not its turn yet.
    Yet(&'static str),
    Failed(String),
}

fn unread(a: &Acct, schwab_in: bool) -> Unread {
    let problem = a.problem.as_deref();
    let problem = problem.filter(|p| !p.starts_with("not read yet"));
    match (a.broker, problem) {
        ("Moomoo", _) => Unread::Stands("its positions are not read here"),
        ("Schwab", _) if !schwab_in => Unread::Stands("signed out"),
        _ if a.blocked.is_some() => Unread::Stands("orders are off, not read"),
        (_, Some(p)) => Unread::Failed(p.trim_end_matches('.').to_string()),
        ("Schwab", _) => Unread::Yet("not read yet: open Accounts"),
        ("Webull", _) => Unread::Yet("not read yet: open the Webull ticket on it"),
        _ => Unread::Yet("not read yet"),
    }
}

fn schwab_unread(why: &str) -> Acct {
    let mut a = Acct::new("schwab:all".into(), "Schwab", "live", "Schwab".into());
    a.view = "/ticket?broker=schwab";
    a.problem = Some(why.to_string());
    a
}

fn kalshi_unread(site: kalshi::Site, why: &str) -> Acct {
    let mut a = Acct::new(
        format!("kalshi:{}", site.dir()),
        "Kalshi",
        kalshi_mode(site),
        format!("Kalshi {}", site.word()),
    );
    a.kind = "prediction";
    a.view = "/kalshi";
    a.problem = Some(why.to_string());
    a
}

#[derive(Deserialize)]
pub struct AccountsQuery {
    #[serde(default)]
    read: Option<u8>,
}

/// GET /api/accounts: every account. `read=1` (the page's open and Refresh) reads every account
/// whose money is older than PAGE_READ_EVERY: Schwab and Kalshi before answering, Alpaca and
/// Webull after it, each card saying it is reading until its read lands. Each signed-in GET may
/// start the Alpaca, Webull and Moomoo money readers, which answer after.
pub async fn view<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<AccountsQuery>,
) -> Answer {
    app.require(&headers)?;
    app.start_account_reads(q.read == Some(1));
    let mut accts = app.all_accounts(q.read == Some(1)).await;
    if app.account_periods(&mut accts) {
        app.days.wake.notify_one();
    }
    Ok(Json(page_json(
        &accts,
        app.host.now(),
        &Shown::read(app.store()),
    )))
}

/// GET /api/setup/accounts-shown: what is hidden and how the chips are drawn.
pub async fn shown<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    Ok(Json(json!({"shown": Shown::read(app.store()).json()})))
}

/// POST /api/setup/accounts-shown: the whole setting from Setup's Accounts shown. Display only.
pub async fn set_shown<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<std::net::SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<Shown>,
) -> Answer {
    app.require(&headers)?;
    let next = b.checked().map_err(|e| {
        app.log("/api/setup/accounts-shown", peer, "refused");
        ApiError::bad(format!("{e}; nothing was kept"))
    })?;
    let before = Shown::read(app.store());
    if before != next {
        app.change("accounts_shown", &before.words(), &next.words())?;
        let body = serde_json::to_string(&next).map_err(|e| ApiError::bad(e.to_string()))?;
        app.store().set_mark(
            SHOWN_MARK,
            (next != Shown::default()).then_some(body.as_str()),
        )?;
    }
    app.log("/api/setup/accounts-shown", peer, "accounts shown saved");
    Ok(Json(json!({"saved": true, "shown": next.json()})))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(1_800_000_000 + s, 0).unwrap()
    }

    fn alpaca_account(v: Value) -> AlpacaMoney {
        let t = |k: &str| v[k].as_str().map(str::to_string);
        AlpacaMoney {
            number: t("account_number").unwrap(),
            cash: t("cash").unwrap(),
            buying_power: t("buying_power").unwrap(),
            equity: t("equity"),
            last_equity: t("last_equity"),
            figures: [
                "portfolio_value",
                "regt_buying_power",
                "options_buying_power",
                "initial_margin",
                "maintenance_margin",
            ]
            .into_iter()
            .filter_map(|k| t(k).map(|x| (k, x)))
            .collect(),
        }
    }

    fn row<'a>(
        symbol: &str,
        qty: f64,
        avg: Option<&'a str>,
        value: Option<&'a str>,
        per: Option<f64>,
    ) -> crate::broker::ShelfRow<'a> {
        crate::broker::ShelfRow {
            symbol: symbol.into(),
            qty: (qty * 1e9) as i128,
            avg,
            value,
            last: None,
            per,
        }
    }

    fn shelf(rows: &[(&str, f64, Option<&str>, Option<&str>)]) -> Shelf {
        let mut s = Shelf::default();
        s.read(
            t(0),
            rows.iter()
                .map(|(sym, q, a, m)| row(sym, *q, *a, *m, Some(1.0))),
        );
        s
    }

    fn held(sym: &str, qty: f64, avg: &str, mv: &str, per: Option<f64>) -> Shelf {
        let mut s = Shelf::default();
        s.read(t(0), [row(sym, qty, Some(avg), Some(mv), per)].into_iter());
        s
    }

    #[test]
    fn an_options_profit_counts_the_shares_in_its_contracts() {
        // Alpaca's own example of an option position: cost_basis 1210, unrealized_pl -142.
        let s = held("PTON240126C00000500", 2.0, "6.05", "1068", Some(100.0));
        let l = &shelf_lines(&s)[0];
        assert!((l.price.unwrap() - 5.34).abs() < 1e-9);
        assert_eq!((l.value, l.pl), (Some(1068.0), Some(-142.0)));
        assert!((l.cost.unwrap() - 1210.0).abs() < 1e-9);
        let open = open_from_lines(&shelf_lines(&s), "x").unwrap();
        assert_eq!(open.dollars, -142.0);
        assert!((open.pct.unwrap() + 11.735).abs() < 0.001);
        let g = s.guard("PTON240126C00000500", t(0));
        assert!(g.current_price.unwrap() < g.avg_cost.unwrap());
    }

    #[test]
    fn a_stock_beside_an_option_keeps_its_own_figures() {
        let mut s = Shelf::default();
        s.read(
            t(0),
            [
                row("ABCD", 3.0, Some("10"), Some("36"), Some(1.0)),
                row(
                    "ABCD270115C00010000",
                    1.0,
                    Some("2"),
                    Some("150"),
                    Some(100.0),
                ),
            ]
            .into_iter(),
        );
        let l = shelf_lines(&s);
        assert_eq!(
            (l[0].price, l[0].value, l[0].cost, l[0].pl),
            (Some(12.0), Some(36.0), Some(30.0), Some(6.0))
        );
        assert_eq!(
            (l[1].price, l[1].value, l[1].cost, l[1].pl),
            (Some(1.5), Some(150.0), Some(200.0), Some(-50.0))
        );
        let open = open_from_lines(&l, "x").unwrap();
        assert_eq!(open.dollars, -44.0);
        assert!((open.pct.unwrap() + 44.0 / 230.0 * 100.0).abs() < 1e-9);
    }

    #[test]
    fn a_last_price_stands_in_for_a_value_only_where_a_unit_is_a_share() {
        let mut s = Shelf::default();
        let last = |symbol, per| crate::broker::ShelfRow {
            last: Some("10.1"),
            ..row(symbol, 3.0, Some("10.1"), None, per)
        };
        s.read(
            t(0),
            [last("ABCD", Some(1.0)), last("WXYZ", None)].into_iter(),
        );
        let l = shelf_lines(&s);
        assert_eq!(
            (l[0].price, l[0].value, l[0].pl),
            (Some(10.1), Some(30.3), Some(0.0))
        );
        assert_eq!((l[1].price, l[1].value, l[1].pl), (None, None, None));
        assert_eq!(s.guard("ABCD", t(0)).current_price, Some(10.1));
        let g = s.guard("WXYZ", t(0));
        assert_eq!((g.avg_cost, g.current_price), (None, None));
    }

    #[test]
    fn an_option_listed_under_its_stocks_symbol_and_the_stock_keep_their_own_figures() {
        let stock = || row("ABCD", 3.0, Some("10"), Some("36"), Some(1.0));
        let option = || row("ABCD", 2.0, Some("1.5"), Some("310"), None);
        for stock_first in [true, false] {
            let mut rows = vec![stock(), option()];
            if !stock_first {
                rows.reverse();
            }
            let mut s = Shelf::default();
            s.read(t(0), rows.into_iter());
            let mut l = shelf_lines(&s);
            if !stock_first {
                l.reverse();
            }
            assert_eq!(
                (l[0].avg, l[0].price, l[0].value, l[0].pl),
                (Some(10.0), Some(12.0), Some(36.0), Some(6.0)),
                "stock first: {stock_first}"
            );
            assert_eq!(
                (l[1].avg, l[1].price, l[1].value, l[1].pl),
                (Some(1.5), None, Some(310.0), None),
                "stock first: {stock_first}"
            );
        }
    }

    #[test]
    fn a_unit_the_broker_does_not_name_gives_a_value_and_no_profit() {
        let s = held("ABCD270115C00010000", 2.0, "6.05", "1068", None);
        let l = &shelf_lines(&s)[0];
        assert_eq!((l.value, l.avg), (Some(1068.0), Some(6.05)));
        assert_eq!((l.price, l.cost, l.pl), (None, None, None));
        assert!(open_from_lines(&shelf_lines(&s), "x").is_none());
        assert_eq!(s.guard("ABCD270115C00010000", t(0)).current_price, None);
    }

    #[test]
    fn alpaca_shows_only_the_fields_alpaca_gave_with_their_source() {
        let x = alpaca_account(json!({
            "account_number": "PA3ABCDEF789", "status": "ACTIVE", "cash": "1000",
            "buying_power": "4000", "equity": "1500", "last_equity": "1400",
            "options_buying_power": "900", "maintenance_margin": "250"
        }));
        let a = alpaca_acct(
            false,
            Some(&x),
            "the ticket",
            &shelf(&[("SPY", 1.0, Some("400"), Some("500"))]),
            Some(t(0)),
        );
        let keys: Vec<&str> = a.figures.iter().map(|f| f.key).collect();
        assert_eq!(
            keys,
            [
                "equity",
                "cash",
                "buying_power",
                "options_buying_power",
                "maintenance_margin"
            ]
        );
        assert!(a.figure("initial_margin").is_none());
        assert!(a.figure("regt_buying_power").is_none());
        assert_eq!(a.available(), Some(4000.0));
        assert!(a.figures.iter().all(|f| f.src.contains("GET /v2/account")));
        let open = a.pnls.iter().find(|p| p.key == "open").unwrap();
        assert_eq!(open.dollars, 100.0);
        assert_eq!(open.pct, Some(25.0));
        let day = a.pnls.iter().find(|p| p.key == "day").unwrap();
        assert_eq!(day.dollars, 100.0);
        assert!(!a.pnls.iter().any(|p| p.key == "day_realized"));
        let j = acct_json(&a, t(1));
        assert!(
            j["pnls"]
                .as_array()
                .unwrap()
                .iter()
                .all(|p| p["worked"] == true),
            "both are worked out from Alpaca's figures: {j}"
        );
        assert_eq!(a.positions[0].value, Some(500.0));
    }

    #[test]
    fn webull_labels_each_buying_power_by_the_field_read_and_never_works_out_margin() {
        let b = WebullMoney {
            cash: Some("92.49".into()),
            settled_cash: None,
            unsettled_cash: None,
            buying_power: Some("92.49".into()),
            net_liquidation: None,
            figures: vec![
                ("option_buying_power", "92.49".into()),
                ("unrealized_profit_loss", "-20".into()),
                ("day_profit_loss", "-132.62".into()),
            ],
        };
        let a = webull_acct(
            true,
            "A1",
            "Individual Margin",
            Some(&b),
            "the ticket",
            &Shelf::default(),
            Some(t(0)),
        );
        assert!(a.live());
        let labels: Vec<&str> = a.figures.iter().map(|f| f.label).collect();
        assert_eq!(labels, ["Cash", "Buying power", "Options BP"]);
        assert!(a.figure("init_margin").is_none() && a.figure("maintenance_margin").is_none());
        assert!(!labels.contains(&"Intraday BP") && !labels.contains(&"Overnight BP"));
        let pnl: Vec<(&str, f64)> = a.pnls.iter().map(|p| (p.key, p.dollars)).collect();
        assert_eq!(pnl, [("open", -20.0), ("day", -132.62)]);
        let j = acct_json(&a, t(1));
        assert!(
            j["pnls"]
                .as_array()
                .unwrap()
                .iter()
                .all(|p| p["worked"] == false),
            "both as Webull gave them: {j}"
        );
    }

    #[test]
    fn an_account_not_read_has_no_figures_and_says_not_read() {
        let a = alpaca_acct(false, None, "the ticket", &Shelf::default(), None);
        assert!(a.figures.is_empty() && a.available().is_none());
        let j = acct_json(&a, t(10));
        assert_eq!(j["read"], false);
        assert_eq!(j["stale"], true);
        assert!(j["age_s"].is_null());
    }

    #[test]
    fn a_read_shows_its_age_and_turns_stale() {
        let x = alpaca_account(
            json!({"account_number": "PA3ABCDEF789", "status": "ACTIVE", "cash": "1", "buying_power": "2"}),
        );
        let a = alpaca_acct(false, Some(&x), "the ticket", &Shelf::default(), Some(t(0)));
        assert_eq!(acct_json(&a, t(30))["age_s"], 30);
        assert_eq!(acct_json(&a, t(30))["stale"], false);
        assert_eq!(acct_json(&a, t(91))["stale"], true);
    }

    #[test]
    fn paper_and_live_are_never_added_together() {
        let x = alpaca_account(
            json!({"account_number": "PA3ABCDEF789", "status": "ACTIVE", "cash": "100", "buying_power": "200"}),
        );
        let paper = alpaca_acct(false, Some(&x), "the ticket", &Shelf::default(), Some(t(0)));
        let live = alpaca_acct(true, Some(&x), "the ticket", &Shelf::default(), Some(t(0)));
        let unread = alpaca_acct(true, None, "the ticket", &Shelf::default(), None);
        let k = kalshi_acct(
            kalshi::Site::Demo,
            &kalshi::Balance {
                cents: 5000,
                portfolio_cents: None,
                by_index: None,
            },
            &[],
            t(0),
        );
        let all = [paper, live, unread, k];
        let p = totals(&all, false, t(10));
        let l = totals(&all, true, t(10));
        assert_eq!(p["available"]["value"], 250.0);
        assert_eq!(p["available"]["counted"], 2);
        assert_eq!(l["available"]["value"], 200.0);
        assert_eq!(l["available"]["left_out"], 1);
        assert_eq!(l["side"], "live");
        assert_eq!(l["available"]["stale"], 0);
        let later = totals(&all, true, t(100));
        assert_eq!(later["available"]["stale"], 1, "{later}");
        assert_eq!(later["by_broker"][0]["stale"], 1, "{later}");
    }

    #[test]
    fn orders_count_working_filled_today_and_canceled_or_failed_today() {
        let b = [
            bucket("sent", Some("new"), false, false),
            bucket("unclear", None, false, false),
            bucket("sent", Some("filled"), true, true),
            bucket("sent", Some("partially_filled"), true, true),
            bucket("sent", Some("canceled"), false, true),
            bucket("not_sent", None, false, true),
            bucket("sent", Some("canceled"), false, false),
            bucket("sent", Some("filled"), true, false),
            bucket("trying", None, false, true),
            bucket("placed", Some("FILLED"), false, true),
        ];
        let c = count(b.into_iter(), "x".into());
        assert_eq!((c.working, c.filled, c.failed), (4, 2, 2));
    }

    #[test]
    fn schwab_shows_cash_and_buying_power_as_given_and_adds_each_day_pl() {
        let p = SchwabHolding {
            symbol: "SPY".into(),
            qty: 2.0,
            per: Some(1.0),
            average: Some(400.0),
            market_value: Some(1000.0),
            day_pl: Some(-3.5),
        };
        let f = SchwabMoney {
            kind: Some("Margin".into()),
            cash: Some(50.0),
            buying_power: None,
        };
        let a = schwab_acct("k1", "…222", &[p], &f, t(0));
        assert!(a.live());
        assert_eq!(a.figure("cash"), Some(50.0));
        assert!(a.figure("buying_power").is_none());
        assert_eq!(a.available(), None, "cash never stands in for buying power");
        assert_eq!(a.positions[0].price, Some(500.0));
        assert_eq!(a.positions[0].pl, Some(200.0));
        let option = SchwabHolding {
            symbol: "ABCD  270115C00010000".into(),
            qty: 1.0,
            per: None,
            average: Some(2.0),
            market_value: Some(150.0),
            day_pl: None,
        };
        let b = schwab_acct("k1", "…222", &[option], &f, t(0));
        assert_eq!(
            (b.positions[0].value, b.positions[0].pl),
            (Some(150.0), None)
        );
        assert!(!b.pnls.iter().any(|x| x.key == "open"));
        let day = a.pnls.iter().find(|x| x.key == "day").unwrap();
        assert_eq!(day.dollars, -3.5);
    }

    #[test]
    fn kalshi_live_is_live_and_demo_counts_with_paper() {
        let bal = kalshi::Balance {
            cents: 1234,
            portfolio_cents: Some(500),
            by_index: Some(vec![(0, 1000), (1, 234)]),
        };
        let a = kalshi_acct(
            kalshi::Site::Live,
            &bal,
            &[("KX-1".into(), "YES", 10.0, 400.0, Some(50.0))],
            t(0),
        );
        assert!(a.live());
        assert_eq!(a.figure("cash"), Some(12.34));
        assert_eq!(a.positions[0].avg, Some(0.4));
        assert_eq!(a.positions[0].pl, Some(1.0));
        assert!(a.note.as_deref().unwrap().contains("index 1: $2.34"));
        let d = kalshi_acct(kalshi::Site::Demo, &bal, &[], t(0));
        assert!(!d.live());
    }

    #[test]
    fn a_kalshi_read_shows_only_for_the_site_it_was_read_for_and_unread_names_the_site_in_use() {
        let bal = kalshi::Balance {
            cents: 100,
            portfolio_cents: None,
            by_index: None,
        };
        let demo = kalshi_acct(kalshi::Site::Demo, &bal, &[], t(0));
        let (d, l) = (kalshi::Site::Demo, kalshi::Site::Live);
        let a = kept_kalshi(Some((t(0), d, Ok(demo.clone()))), d);
        assert_eq!(a, demo);
        let a = kept_kalshi(Some((t(0), d, Ok(demo))), l);
        assert!(a.live() && a.figures.is_empty(), "{a:?}");
        assert!(
            a.problem
                .as_deref()
                .unwrap()
                .contains("site in use changed")
        );
        let a = kept_kalshi(Some((t(0), l, Err("no key".into()))), l);
        assert!(a.live() && a.label.contains("Live"), "{a:?}");
        assert_eq!(a.problem.as_deref(), Some("no key"));
        let a = kept_kalshi(Some((t(0), d, Err("no key".into()))), l);
        assert!(a.live(), "{a:?}");
        assert!(
            a.problem
                .as_deref()
                .unwrap()
                .contains("site in use changed"),
            "a Demo failure is never said of Live: {a:?}"
        );
        let kept = Some((t(0), d, Err::<Acct, String>("no key".into())));
        assert!(kalshi_fresh(&kept, d, t(29)));
        assert!(
            !kalshi_fresh(&kept, l, t(1)),
            "a switch of site reads at once"
        );
        assert!(!kalshi_fresh(&kept, d, t(30)));
        let a = kept_kalshi(None, kalshi::Site::Live);
        assert!(a.live());
        let j = page_json(&[a], t(0), &Shown::default());
        assert_eq!(j["totals"][1]["available"]["left_out"], 1, "{j}");
    }

    #[test]
    fn a_hidden_account_is_marked_left_out_of_its_totals_and_counted_as_hidden() {
        let x = alpaca_account(
            json!({"account_number": "PA3ABCDEF789", "status": "ACTIVE", "cash": "100", "buying_power": "200"}),
        );
        let paper = alpaca_acct(false, Some(&x), "the ticket", &Shelf::default(), Some(t(0)));
        let live = alpaca_acct(true, Some(&x), "the ticket", &Shelf::default(), Some(t(0)));
        let k = kalshi_acct(
            kalshi::Site::Demo,
            &kalshi::Balance {
                cents: 5000,
                portfolio_cents: None,
                by_index: None,
            },
            &[],
            t(0),
        );
        let all = [paper.clone(), live, k];
        let none = page_json(&all, t(1), &Shown::default());
        assert_eq!(none["totals"][0]["available"]["value"], 250.0);
        assert_eq!(none["totals"][0]["hidden"], 0);
        let by_key = Shown {
            accounts: vec!["kalshi:demo".into()],
            ..Default::default()
        };
        let j = page_json(&all, t(1), &by_key);
        assert_eq!(j["totals"][0]["available"]["value"], 200.0, "{j}");
        assert_eq!(j["totals"][0]["hidden"], 1);
        assert_eq!(j["totals"][1]["hidden"], 0);
        assert_eq!(j["accounts"][2]["hidden"], true);
        assert_eq!(j["accounts"][0]["hidden"], false);
        assert_eq!(j["accounts"].as_array().unwrap().len(), 3, "still listed");
        let by_broker = Shown {
            brokers: vec!["Alpaca".into()],
            ..Default::default()
        };
        let j = page_json(&all, t(1), &by_broker);
        assert_eq!(j["totals"][0]["available"]["value"], 50.0, "{j}");
        assert_eq!(j["totals"][1]["hidden"], 1);
        assert!(j["totals"][1]["available"]["value"].is_null());
        assert!(by_broker.hides(&paper));
        let chips_only = Shown {
            chips_off: vec!["alpaca:paper".into()],
            fields_off: vec!["day".into()],
            ..Default::default()
        };
        let j = page_json(&all, t(1), &chips_only);
        assert_eq!(
            j["accounts"][0]["hidden"], false,
            "a chip off the bar hides nothing else"
        );
        assert_eq!(j["totals"][0]["available"]["value"], 250.0);
        assert_eq!(j["shown"]["chips_off"][0], "alpaca:paper");
    }

    #[test]
    fn the_shown_setting_keeps_only_known_brokers_and_fields_each_once() {
        let s = Shown {
            brokers: vec!["Webull".into(), "Webull".into()],
            accounts: vec!["webull:live:A1".into()],
            fields_off: vec!["day".into(), "positions".into()],
            fields_by: [("alpaca:paper".to_string(), vec!["bp".to_string()])].into(),
            order: vec![
                "kalshi:demo".into(),
                "alpaca:paper".into(),
                "kalshi:demo".into(),
            ],
            chips_off: vec!["schwab:all".into()],
        };
        let c = s.checked().unwrap();
        assert_eq!(c.brokers, ["Webull"]);
        assert_eq!(c.order, ["kalshi:demo", "alpaca:paper"]);
        let w = c.words();
        assert!(w.contains("chip fields: bp, open, working"), "{w}");
        let none = Shown {
            fields_off: CHIP_FIELDS.iter().map(|f| f.to_string()).collect(),
            ..Default::default()
        };
        assert!(
            none.words().contains("chip fields: none;"),
            "{}",
            none.words()
        );
        assert!(
            !w.contains("A1") && !w.contains("alpaca:paper"),
            "no key said: {w}"
        );
        let bad = |s: Shown| s.checked().unwrap_err();
        assert!(
            bad(Shown {
                brokers: vec!["IBKR".into()],
                ..Default::default()
            })
            .contains("IBKR")
        );
        assert!(
            bad(Shown {
                fields_off: vec!["cash".into()],
                ..Default::default()
            })
            .contains("cash")
        );
        assert!(
            bad(Shown {
                fields_by: [("x".to_string(), vec!["qty".to_string()])].into(),
                ..Default::default()
            })
            .contains("qty")
        );
        assert!(
            bad(Shown {
                order: vec![String::new()],
                ..Default::default()
            })
            .contains("key")
        );
        assert!(
            bad(Shown {
                chips_off: (0..201).map(|i| format!("k{i}")).collect(),
                ..Default::default()
            })
            .contains("200")
        );
        let text = serde_json::to_string(&c).unwrap();
        assert_eq!(serde_json::from_str::<Shown>(&text).unwrap(), c);
        assert_eq!(
            serde_json::from_str::<Shown>("{}").unwrap(),
            Shown::default()
        );
    }

    #[test]
    fn an_empty_list_means_nothing_held_only_when_the_positions_read_answered() {
        let x = alpaca_account(
            json!({"account_number": "PA3ABCDEF789", "status": "ACTIVE", "cash": "1", "buying_power": "2"}),
        );
        let unread = alpaca_acct(false, Some(&x), "the ticket", &Shelf::default(), Some(t(0)));
        assert_eq!(acct_json(&unread, t(1))["positions_read"], false);
        let read = alpaca_acct(false, Some(&x), "the ticket", &shelf(&[]), Some(t(0)));
        assert_eq!(acct_json(&read, t(1))["positions_read"], true);
        let w = webull_coin_acct(true, "C1", "Crypto");
        let j = acct_json(&w, t(0));
        assert_eq!(
            (j["read"].clone(), j["kind"].clone()),
            (json!(false), json!("crypto"))
        );
        assert!(j["problem"].as_str().unwrap().contains("coin sales"), "{j}");
    }

    #[test]
    fn only_kalshi_moves_inside_the_program_and_every_other_broker_says_where() {
        let m = moves();
        let l = m.as_array().unwrap();
        assert_eq!(l.iter().filter(|x| x["how"] == "page").count(), 1);
        assert_eq!(
            l.iter().find(|x| x["how"] == "page").unwrap()["broker"],
            "Kalshi"
        );
        for (b, site) in [
            ("Webull", WEBULL_SITE),
            ("Alpaca", ALPACA_SITE),
            ("Schwab", SCHWAB_SITE),
            ("Moomoo", MOOMOO_SITE),
        ] {
            let x = l.iter().find(|x| x["broker"] == b).unwrap();
            assert_eq!(x["words"], format!("Move at {b}."));
            assert_eq!(x["url"], site);
            let host = site.strip_prefix("https://").unwrap().strip_suffix('/');
            assert!(
                host.is_some_and(|h| h
                    .split('.')
                    .all(|p| !p.is_empty() && p.bytes().all(|c| c.is_ascii_lowercase()))),
                "{site}: a fixed https host and nothing after it"
            );
        }
    }

    #[test]
    fn a_moomoo_card_shows_the_cash_buying_power_as_given_and_never_a_full_id() {
        let m = MoomooMoney {
            cash_power: 1200.5,
            cash: 1300.0,
            available: 1250.0,
            total_assets: 5000.0,
            frozen_cash: 0.0,
        };
        let a = moomoo_acct(
            "moomoo:live:0123456789abcdef",
            "…7634",
            "margin · US stocks",
            Ok(&m),
            t(0),
        );
        let j = acct_json(&a, t(10));
        assert_eq!(j["key"], "moomoo:live:0123456789abcdef");
        assert_eq!(j["label"], "Moomoo …7634 (margin · US stocks)");
        assert_eq!(j["live"], true);
        assert_eq!(j["available"], 1200.5);
        assert_eq!(j["read"], true);
        assert_eq!(j["view"], "");
        assert_eq!(j["blocked"], MOOMOO_READ_ONLY);
        assert!(
            j["figures"][0]["src"]
                .as_str()
                .unwrap()
                .contains("us_net_cash_power")
        );
        assert_eq!(a.figure("equity"), Some(5000.0));
        let e = moomoo_acct("k", "…7634", "margin", Err("not read: busy"), t(0));
        let j = acct_json(&e, t(10));
        assert_eq!(j["read"], false);
        assert_eq!(j["problem"], "not read: busy");
        let paper = Acct::new("x:paper".into(), "Alpaca", "paper", "Alpaca".into());
        let sums = totals(&[a.clone(), paper], true, t(10));
        assert_eq!(sums["available"]["value"], 1200.5);
        assert_eq!(
            moomoo_unread("not read yet").problem.as_deref(),
            Some("not read yet")
        );
        let keyless = moomoo_keyless("no live trade key: station moomoo-trade-key new live");
        let sums = totals(&[a.clone(), keyless.clone()], true, t(10));
        assert_eq!(sums["available"]["left_out"], 0, "{sums}");
        assert_eq!(sums["accounts"], 1);
        assert_eq!(sums["by_broker"][0]["left_out"], 0);
        let sums = totals(&[a, moomoo_unread("not read yet")], true, t(10));
        assert_eq!(
            sums["available"]["left_out"], 1,
            "an unread account still counts"
        );
        assert_eq!(
            acct_json(&keyless, t(10))["problem"],
            "no live trade key: station moomoo-trade-key new live"
        );
    }

    #[test]
    fn a_card_that_counts_in_no_sum_says_so() {
        assert_eq!(
            acct_json(&moomoo_keyless("no key"), t(0))["uncounted"],
            true
        );
        assert_eq!(
            acct_json(&moomoo_unread("not read yet"), t(0))["uncounted"],
            false
        );
    }

    #[test]
    fn a_card_says_orders_are_blocked_beside_its_figures_only_when_set() {
        let mut a = Acct::new("x:paper".into(), "Alpaca", "paper", "Alpaca".into());
        assert_eq!(acct_json(&a, t(0))["blocked"], Value::Null);
        a.blocked = Some(TICKET_OFF);
        assert_eq!(acct_json(&a, t(0))["blocked"], "ticket off: orders blocked");
    }

    #[test]
    fn a_card_says_it_is_reading_and_why_it_was_not_read_until_a_newer_read() {
        let card = |read_at: Option<i64>, problem: Option<&str>, p: Option<Pending>| {
            let mut a = Acct::new("x:paper".into(), "Webull", "paper", "Webull".into());
            a.read_at = read_at.map(t);
            a.problem = problem.map(str::to_string);
            a.pending(p.as_ref());
            a
        };
        let busy = |since| {
            Some(Pending::NotRead {
                why: TICKET_BUSY.into(),
                since: t(since),
            })
        };
        let a = card(None, Some("not read yet"), Some(Pending::Reading));
        assert!(a.reading);
        assert_eq!(acct_json(&a, t(0))["reading"], true);
        assert_eq!(a.problem.as_deref(), Some("not read yet"));
        let a = card(None, None, None);
        assert_eq!(acct_json(&a, t(0))["reading"], false);
        let a = card(None, Some("not read yet"), busy(10));
        assert_eq!(a.problem.as_deref(), Some(TICKET_BUSY));
        assert!(!a.reading);
        let a = card(Some(5), Some("orders: timed out"), busy(10));
        assert_eq!(
            a.problem.as_deref(),
            Some("not read: ticket busy, Refresh; orders: timed out")
        );
        let a = card(Some(5), None, busy(10));
        assert_eq!(a.problem.as_deref(), Some(TICKET_BUSY));
        let a = card(Some(11), None, busy(10));
        assert_eq!(a.problem, None, "a newer read says no more");
    }

    #[test]
    fn a_card_lists_working_orders_with_their_source_and_says_why_positions_were_not_read() {
        let mut a = Acct::new("x:live".into(), "Webull", "live", "Webull".into());
        let w = Work {
            id: Some(7),
            ours: true,
            symbol: "SPY".into(),
            side: "SELL".into(),
            qty: Some(2.0),
            filled: Some(0.0),
            price: Some(51.5),
            kind: "LIMIT".into(),
            status: "SUBMITTED".into(),
        };
        a.work(
            Some(t(3)),
            "open orders, as the page read them".into(),
            Some(vec![w]),
        );
        let j = acct_json(&a, t(5));
        assert_eq!(j["working_read"], true);
        assert_eq!(j["working_age_s"], 2);
        assert_eq!(j["working_src"], "open orders, as the page read them");
        assert_eq!(
            j["working"],
            json!([{"id": 7, "ours": true, "symbol": "SPY", "side": "SELL", "qty": 2.0, "filled": 0.0,
                     "price": 51.5, "kind": "LIMIT", "status": "SUBMITTED"}])
        );
        a.work(None, String::new(), None);
        assert_eq!(acct_json(&a, t(5))["working_read"], false);

        let open = |since| Pending::NotRead {
            why: "ticket open".into(),
            since: t(since),
        };
        a.positions_at = Some(t(5));
        a.held_pending(Some(&open(10)));
        assert_eq!(a.held_why.as_deref(), Some("ticket open"));
        let mut b = Acct::new("x:live".into(), "Webull", "live", "Webull".into());
        b.positions_at = Some(t(11));
        b.held_pending(Some(&open(10)));
        assert_eq!(b.held_why, None, "a newer read says no more");
        b.held_pending(Some(&Pending::Reading));
        assert!(b.reading);
        assert_eq!(acct_json(&b, t(12))["held_why"], Value::Null);
    }
}
