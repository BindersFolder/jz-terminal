use std::collections::BTreeMap;

use alerts::Messenger;
use anyhow::{Context, Result, bail};
use broker::{BrokerError, OrderKind, OrderSpec};
use station_core::{Mode, Side};
use store::{BookTarget, CashHow, CashReason, CashRule, Insert, NewReconcileOrder};

use super::{Engine, MIN_FREE_FOR_ENTRY, OrderPort, SCREEN_READ_BACK_MAX, calendar, free_bytes};

pub const RECONCILE: &str = "reconcile";

pub const LIVE_ORDER_CLOSED: &str = "Buying or selling the difference is not yet open for a live account. Use My trade, or Make this book match the broker.";

pub const PREVIEW_WINDOW_MINUTES: i64 = 10;

pub const ACTION_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq)]
pub struct Previewed {
    pub id: String,
    pub side: Side,
    pub shares: u32,
    pub limit: f64,
    pub at: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    pub mode: Mode,
    pub symbol: String,
    pub read_at: String,
    pub account: f64,
    pub own: f64,
    pub broker: f64,
    pub books: Vec<(String, f64, f64)>,
    pub books_total: f64,
    pub proposal: Vec<(String, f64)>,
    pub blocked: Vec<String>,
    pub last_close: Option<(String, f64)>,
    pub halted: Vec<String>,
    pub other_kinds: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OrderPlan {
    pub symbol: String,
    pub side: Side,
    pub shares: u32,
    pub est_price: f64,
    pub price_src: String,
    pub limit: f64,
    pub value: f64,
    pub cost: f64,
    pub commission: Option<f64>,
    pub books: f64,
    pub broker: f64,
    pub account: f64,
    pub notices: Vec<String>,
    pub preview_id: String,
}

static PREVIEW_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

pub fn fund_shares(held: &[broker::BrokerPosition]) -> BTreeMap<String, f64> {
    let mut out: BTreeMap<String, f64> = BTreeMap::new();
    for p in held.iter().filter(|p| p.is_us_stock()) {
        *out.entry(p.symbol.clone()).or_default() += p.shares;
    }
    out
}

pub fn fund_shares_in(held: &[broker::BrokerPosition], sym: &str) -> f64 {
    fund_shares(held).get(sym).copied().unwrap_or(0.0)
}

pub fn other_kinds(held: &[broker::BrokerPosition], sym: &str) -> Vec<(String, f64)> {
    let mut others: BTreeMap<(String, bool), f64> = BTreeMap::new();
    for p in held
        .iter()
        .filter(|p| p.symbol == sym && !p.is_us_stock() && p.shares.abs() > 1e-9)
    {
        let kind = if p.sec_type == "STK" {
            format!("STK in {}", p.currency)
        } else {
            p.sec_type.clone()
        };
        *others.entry((kind, p.shares < 0.0)).or_default() += p.shares;
    }
    others.into_iter().map(|((k, _), n)| (k, n)).collect()
}

pub type OthersHeld = Vec<(String, Vec<(String, f64)>)>;

pub fn others_held(
    store: &store::Store,
    mode: Mode,
    held: &[broker::BrokerPosition],
) -> Result<OthersHeld> {
    let syms: std::collections::BTreeSet<&str> = held
        .iter()
        .filter(|p| !p.is_us_stock())
        .map(|p| p.symbol.as_str())
        .collect();
    let mut out = vec![];
    for sym in syms {
        let o = other_kinds(held, sym);
        if !o.is_empty() && !store.strategies_in(mode, sym)?.is_empty() {
            out.push((sym.to_string(), o));
        }
    }
    Ok(out)
}

pub fn kinds_in_words(others: &[(String, f64)]) -> String {
    let parts: Vec<String> = others
        .iter()
        .map(|(k, n)| {
            let one = (n.abs() - 1.0).abs() < 1e-9;
            let what = match k.as_str() {
                "OPT" if one => "option contract".to_string(),
                "OPT" => "option contracts".to_string(),
                "FUT" if one => "futures contract".to_string(),
                "FUT" => "futures contracts".to_string(),
                "FOP" if one => "option on a future".to_string(),
                "FOP" => "options on futures".to_string(),
                "WAR" if one => "warrant".to_string(),
                "WAR" => "warrants".to_string(),
                "BOND" if one => "bond".to_string(),
                "BOND" => "bonds".to_string(),
                k => match k.strip_prefix("STK in ") {
                    Some(c) => format!("{} listed in {c}", if one { "share" } else { "shares" }),
                    None => format!("contracts of the kind {k}"),
                },
            };
            format!("{}{} {what}", if *n < 0.0 { "short " } else { "" }, n.abs())
        })
        .collect();
    match parts.len() {
        0 => String::new(),
        1 => parts[0].clone(),
        n => format!("{} and {}", parts[..n - 1].join(", "), parts[n - 1]),
    }
}

pub fn others_line(mode: Mode, sym: &str, others: &[(String, f64)]) -> String {
    if others.is_empty() {
        return String::new();
    }
    format!(
        "Your IBKR {}account also holds {} under {sym}: that is yours and is not counted.",
        if mode == Mode::Paper { "paper " } else { "" },
        kinds_in_words(others)
    )
}

pub fn share_out(broker: f64, books: &[(String, f64)]) -> Vec<(String, f64)> {
    let total: f64 = books.iter().map(|b| b.1).sum();
    if books.is_empty() {
        return vec![];
    }
    if total <= 1e-9 {
        let mut out: Vec<(String, f64)> = books.iter().map(|b| (b.0.clone(), 0.0)).collect();
        out[0].1 = broker;
        return out;
    }
    let whole = (broker - broker.round()).abs() < 1e-9;
    let raw: Vec<f64> = books.iter().map(|b| broker * b.1 / total).collect();
    if !whole {
        return books
            .iter()
            .zip(raw)
            .map(|(b, r)| (b.0.clone(), r))
            .collect();
    }
    let mut out: Vec<f64> = raw.iter().map(|r| r.floor()).collect();
    let mut left = broker.round() - out.iter().sum::<f64>();
    let mut order: Vec<usize> = (0..raw.len()).collect();
    order.sort_by(|a, b| {
        (raw[*b] - raw[*b].floor())
            .partial_cmp(&(raw[*a] - raw[*a].floor()))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    for i in order {
        if left < 0.5 {
            break;
        }
        out[i] += 1.0;
        left -= 1.0;
    }
    books
        .iter()
        .zip(out)
        .map(|(b, n)| (b.0.clone(), n))
        .collect()
}

impl<P: OrderPort, M: Messenger> Engine<P, M> {
    pub(crate) async fn action_lock(&self) -> Result<tokio::sync::MutexGuard<'_, ()>> {
        let runs_wait = || self.runs_waiting.load(std::sync::atomic::Ordering::SeqCst) > 0;
        let busy = || {
            anyhow::anyhow!(
                "a run of the bots is reading the broker now and goes first: try again in a minute; nothing was read or changed"
            )
        };
        let until = std::time::Instant::now() + ACTION_WAIT;
        loop {
            if runs_wait() {
                return Err(busy());
            }
            if let Ok(g) = self.read_back.try_lock() {
                if runs_wait() {
                    return Err(busy());
                }
                return Ok(g);
            }
            if std::time::Instant::now() >= until {
                bail!(
                    "another read of the broker is still running: try again in a minute; nothing was read or changed"
                );
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    }

    async fn fresh_read(&self) -> Result<()> {
        if calendar::gateway_quiet((self.clock)()) {
            bail!(
                "from 8:20 to 9:35 am New York the Gateway is kept for the bots' runs: try again after 9:35; nothing was read or changed"
            );
        }
        if self.port.accounts_reported() > 1 {
            bail!(
                "the Gateway lists {} accounts and positions are read for the first only; nothing changed",
                self.port.accounts_reported()
            );
        }
        self.sync_held_until(Some(std::time::Instant::now() + SCREEN_READ_BACK_MAX))
            .await
            .map(|_| ())
            .map_err(|e| {
                anyhow::anyhow!("the broker could not be read back ({e:#}); nothing changed")
            })
    }

    fn a_books_fund(&self, sym: &str) -> Result<()> {
        if self.store.strategies_in(self.mode, sym)?.is_empty() {
            bail!(
                "no {} book holds or ever traded {sym}: shares there are your own, and Reconcile never sells them or takes them into a book; nothing was read or changed",
                self.mode
            );
        }
        Ok(())
    }

    async fn account_in(&self, sym: &str) -> Result<(f64, f64, Vec<(String, f64)>)> {
        let held = self.port.positions().await.map_err(|e| {
            anyhow::anyhow!("the broker's positions could not be read ({e}); nothing changed")
        })?;
        let account = fund_shares_in(&held, sym);
        let others = other_kinds(&held, sym);
        if self.port.accounts_reported() > 1 {
            bail!(
                "the Gateway lists {} accounts and positions are read for the first only; nothing changed",
                self.port.accounts_reported()
            );
        }
        let own = if self.mode == Mode::Live {
            self.store
                .live_baseline()?
                .context("your own shares were never read (no first live read-back yet); nothing changed")?
                .get(sym)
                .copied()
                .unwrap_or(0.0)
        } else {
            0.0
        };
        Ok((account, own, others))
    }

    pub async fn reconcile_match_open(&self, symbol: &str) -> Result<()> {
        let sym = symbol.trim().to_ascii_uppercase();
        self.a_books_fund(&sym)?;
        let _one = self.action_lock().await?;
        if calendar::gateway_quiet((self.clock)()) {
            bail!(
                "from 8:20 to 9:35 am New York the Gateway is kept for the bots' runs: try again after 9:35; nothing was read or changed"
            );
        }
        self.account_in(&sym).await?;
        Ok(())
    }

    fn differs_in(&self, sym: &str) -> Result<(bool, Vec<String>)> {
        let head = format!("{sym}:");
        let halted: Vec<String> = self
            .store
            .halts(None, self.mode)?
            .into_iter()
            .filter(|h| h.reason == "books_mismatch" && h.detail.starts_with(&head))
            .map(|h| h.strategy)
            .collect();
        let reported = self.last_reconcile().iter().any(|m| m.starts_with(&head));
        Ok((!halted.is_empty() || reported, halted))
    }

    async fn unsettled_in(&self, sym: &str) -> Result<Vec<String>> {
        let mut why = vec![];
        let side = self.mode.as_str().to_ascii_uppercase();
        for o in self.store.orders_with_status(
            self.mode,
            &["sending", "working", "unknown", "gone", "filled"],
        )? {
            if o.symbol != sym {
                continue;
            }
            let booked: f64 = self
                .store
                .fills(self.mode, &o.order_ref)?
                .iter()
                .map(|f| f.shares)
                .sum();
            match o.status.as_str() {
                "working" if o.order_type == "STP" => {}
                "sending" | "working" | "unknown" => why.push(format!(
                    "{}'s {} is still {} at the broker: wait until it is settled",
                    o.strategy, o.order_ref, o.status
                )),
                _ if self.mode == Mode::Paper && o.order_type == "STP" => {}
                _ if booked + 1e-9 < o.shares => why.push(format!(
                    "{}'s {} ({}) may have a fill not read: book it on Missed fill ({side}) first",
                    o.strategy, o.order_ref, o.status
                )),
                _ => {}
            }
        }
        for r in self.store.reconcile_orders(self.mode, store::WORKING)? {
            if r.symbol == sym {
                why.push(format!(
                    "the reconcile order {} is still {}: wait until it is settled",
                    r.order_ref, r.status
                ));
            }
        }
        let execs = self.port.executions().await.map_err(|e| {
            anyhow::anyhow!("the broker's fills could not be read ({e}); nothing changed")
        })?;
        for e in execs.iter().filter(|e| e.symbol == sym) {
            if self.store.order_by_ref(self.mode, &e.order_ref)?.is_some()
                && self
                    .store
                    .fills(self.mode, &e.order_ref)?
                    .iter()
                    .all(|f| f.exec_id != e.exec_id)
            {
                why.push(format!(
                    "a fill in {sym} ({}) waits for its commission: look again in a minute",
                    e.order_ref
                ));
            }
        }
        Ok(why)
    }

    fn unsettled_book(&self, strategy: &str) -> Result<Vec<String>> {
        let side = self.mode.as_str().to_ascii_uppercase();
        let mut why = vec![];
        for o in self
            .store
            .orders_with_status(self.mode, &["sending", "unknown", "gone", "filled"])?
        {
            if o.strategy != strategy {
                continue;
            }
            if matches!(o.status.as_str(), "sending" | "unknown") {
                why.push(format!(
                    "{} is still {} at the broker: wait until it is settled",
                    o.order_ref, o.status
                ));
                continue;
            }
            if self.mode == Mode::Paper && o.order_type == "STP" {
                continue;
            }
            let booked: f64 = self
                .store
                .fills(self.mode, &o.order_ref)?
                .iter()
                .map(|f| f.shares)
                .sum();
            if booked + 1e-9 < o.shares {
                why.push(format!(
                    "{} ({}) may have a fill not read: book it on Missed fill ({side}) first",
                    o.order_ref, o.status
                ));
            }
        }
        Ok(why)
    }

    pub async fn reconcile_look(&self, symbol: &str) -> Result<Look> {
        let sym = symbol.trim().to_ascii_uppercase();
        self.a_books_fund(&sym)?;
        let _one = self.action_lock().await?;
        self.fresh_read().await?;
        self.look_held(&sym).await
    }

    async fn look_held(&self, sym: &str) -> Result<Look> {
        let (account, own, others) = self.account_in(sym).await?;
        let other_kinds = others_line(self.mode, sym, &others);
        let (differs, halted) = self.differs_in(sym)?;
        let mut books: Vec<(String, f64, f64)> = vec![];
        for b in self.store.books(self.mode)? {
            let held = self
                .store
                .positions(&b.strategy, self.mode)?
                .into_iter()
                .find(|p| p.symbol == sym && p.shares.abs() > 1e-9);
            match held {
                Some(p) => books.push((b.strategy, p.shares, p.avg_price)),
                None if halted.contains(&b.strategy) => books.push((b.strategy, 0.0, 0.0)),
                None => {}
            }
        }
        let books_total: f64 = books.iter().fold(0.0, |a, b| a + b.1);
        let broker = account - own;
        let proposal = share_out(
            broker,
            &books.iter().map(|b| (b.0.clone(), b.1)).collect::<Vec<_>>(),
        );
        let mut blocked = self.unsettled_in(sym).await?;
        if (broker - books_total).abs() < 1e-6 {
            blocked.push(format!(
                "the books and the broker agree in {sym} ({books_total}): nothing to put right"
            ));
        } else if !differs {
            blocked.push(format!(
                "no books_mismatch halt names {sym}: the next read-back halts or reports a book first"
            ));
        }
        let last_close = self
            .store
            .bars(sym)?
            .last()
            .map(|b| (b.date.to_string(), b.close));
        Ok(Look {
            mode: self.mode,
            symbol: sym.to_string(),
            read_at: store::stamp((self.clock)()),
            account,
            own,
            broker,
            books,
            books_total,
            proposal,
            blocked,
            last_close,
            halted,
            other_kinds,
        })
    }

    pub async fn books_follow_broker(
        &self,
        symbol: &str,
        shares: &BTreeMap<String, f64>,
        price: Option<f64>,
        cash: CashRule,
        by: &str,
    ) -> Result<String> {
        let sym = symbol.trim().to_ascii_uppercase();
        self.a_books_fund(&sym)?;
        let _one = self.action_lock().await?;
        self.fresh_read().await?;
        let l = self.look_held(&sym).await?;
        if let Some(b) = l.blocked.first() {
            bail!("{b}; nothing changed");
        }
        if (l.broker - l.broker.round()).abs() > 1e-9 {
            bail!(
                "the broker holds {} {sym} for the books, not whole shares, and a book holds whole shares only (the engine trades no fund in fractions): Make this book match cannot write it{}; nothing changed",
                l.broker,
                if self.mode == Mode::Live {
                    ". If the fraction is yours, My trade counts it as your own"
                } else {
                    ""
                }
            );
        }
        for (s, n) in shares {
            if (n - n.round()).abs() > 1e-9 {
                bail!(
                    "{s}: {n} is not whole shares; a book holds whole shares only (the engine trades no fund in fractions); nothing changed"
                );
            }
        }
        for (s, n, _) in &l.books {
            if !shares.contains_key(s) {
                bail!("say how many {sym} {s} keeps (it holds {n}); nothing changed");
            }
        }
        let mut targets = vec![];
        for (s, n) in shares {
            if self.store.book(s, self.mode)?.is_none() {
                bail!("{s} has no {} book; nothing changed", self.mode);
            }
            if !n.is_finite() || *n < 0.0 {
                bail!("{s}: shares must be 0 or more; nothing changed");
            }
            let before = self.store.position(s, self.mode, &sym)?;
            targets.push(BookTarget {
                strategy: s.clone(),
                before,
                after: *n,
            });
        }
        let sum: f64 = shares.values().sum();
        if (sum - l.broker).abs() > 1e-6 {
            bail!(
                "the books' {sym} must add up to what the broker holds for them, {}; these add up to {sum}; nothing changed",
                l.broker
            );
        }
        let now = (self.clock)();
        let (today, t) = calendar::ny(now);
        for b in &targets {
            if (b.after - b.before).abs() < 1e-9 {
                continue;
            }
            if let Some(session) = self.pending_plan(&b.strategy, today, t)? {
                bail!(
                    "{}'s plan for the {session} open was saved from its book at the last close and would go as saved; do this after that open (9:35, once the Gateway's quiet window ends), or before the evening run; nothing changed",
                    b.strategy
                );
            }
            let stopped: f64 = self
                .store
                .working_stops(&b.strategy, self.mode, &sym)?
                .iter()
                .map(|o| o.shares)
                .sum();
            if b.after > 1e-9 && b.after + 1e-9 < stopped {
                bail!(
                    "{}'s working stop covers {stopped} {sym}, more than the {} it would hold: it could sell shares the book does not hold; nothing changed",
                    b.strategy,
                    b.after
                );
            }
        }
        let added = targets.iter().any(|b| b.after > b.before + 1e-9);
        let (price, price_words) = match price {
            Some(p) if added => (Some(p), format!(", shares added at ${p:.2} (typed)")),
            None if added => match &l.last_close {
                Some((d, c)) => (
                    Some(*c),
                    format!(", shares added at ${c:.2} (the last close, {d})"),
                ),
                None => bail!(
                    "a price for the shares added (no close is kept for {sym}); nothing changed"
                ),
            },
            _ => (None, String::new()),
        };
        let why = format!(
            "Books follow the broker: its {} account holds {} {sym} for the books, read at {} New York{price_words}; your Reconcile on the Books page, a marked adjustment, not a trade",
            self.mode,
            l.broker,
            t.format("%H:%M")
        );
        let (batch, lines) = self
            .store
            .books_follow_broker(self.mode, &sym, &targets, price, cash, &why, by)?;
        let tell = format!(
            "{}Reconcile ({}): the books follow the broker in {sym}: {}",
            if self.mode == Mode::Live { "LIVE " } else { "" },
            self.mode,
            lines.join("; ")
        );
        self.alert("system", &tell);
        Ok(self
            .after_write(&sym, &format!("Adjustment {batch}: {}", lines.join("; ")))
            .await)
    }

    fn pending_plan(
        &self,
        strategy: &str,
        today: chrono::NaiveDate,
        t: chrono::NaiveTime,
    ) -> Result<Option<String>> {
        let mut days = vec![];
        if calendar::is_trading_day(today) && t < calendar::open_time() {
            days.push(today);
        }
        days.extend(calendar::next_trading_day(today));
        for d in days {
            if self
                .store
                .targets_for(strategy, self.mode, &d.to_string())?
                .is_some()
            {
                return Ok(Some(d.to_string()));
            }
        }
        Ok(None)
    }

    async fn after_write(&self, sym: &str, words: &str) -> String {
        let again = self
            .sync_held_until(Some(std::time::Instant::now() + SCREEN_READ_BACK_MAX))
            .await;
        let still: Vec<String> = self
            .store
            .halts(None, self.mode)
            .unwrap_or_default()
            .into_iter()
            .filter(|h| h.reason == "books_mismatch" && h.detail.starts_with(&format!("{sym}:")))
            .map(|h| format!("{} is still halted: {}", h.strategy, h.detail))
            .collect();
        match again {
            Err(e) => format!(
                "{words}. The read-back after it could not run ({e:#}); the halt clears at the next one if they agree"
            ),
            Ok(_) if still.is_empty() => {
                format!("{words}. The books and the broker agree in {sym}.")
            }
            Ok(_) => format!("{words}. {}", still.join("; ")),
        }
    }

    pub async fn undo_adjustment(&self, strategy: &str, by: &str) -> Result<String> {
        let _one = self.action_lock().await?;
        self.fresh_read().await?;
        let (batch, _) = self.store.undoable(strategy, self.mode)?.context(
            "nothing to take back: no adjustment, or an order of that book was made since",
        )?;
        if self
            .store
            .option_orders_since_adjustment(strategy, self.mode)?
            > 0
        {
            bail!(
                "an option order of that book was made since: nothing to take back; nothing changed"
            );
        }
        if let Some(w) = self.unsettled_book(strategy)?.first() {
            bail!("{w}; nothing changed");
        }
        let lines = self.store.undo_adjustment(strategy, self.mode, batch, by)?;
        self.alert(
            "system",
            &format!(
                "{}Reconcile ({}): {}",
                if self.mode == Mode::Live { "LIVE " } else { "" },
                self.mode,
                lines.join("; ")
            ),
        );
        let syms: Vec<String> = self
            .store
            .adjustments(self.mode)?
            .iter()
            .filter(|r| r["batch"].as_i64() == Some(batch))
            .filter_map(|r| r["symbol"].as_str().map(str::to_string))
            .collect();
        let words = lines.join("; ");
        Ok(match syms.first() {
            Some(s) => self.after_write(s, &words).await,
            None => words,
        })
    }

    pub async fn set_cash(
        &self,
        strategy: &str,
        how: CashHow,
        amount: f64,
        reason: CashReason,
        by: &str,
    ) -> Result<String> {
        let _one = self.action_lock().await?;
        self.fresh_read().await?;
        if let Some(w) = self.unsettled_book(strategy)?.first() {
            bail!("{w}; nothing changed");
        }
        let (_, after) = self
            .store
            .adjust_cash(strategy, self.mode, how, amount, reason, by)?;
        let tell = format!(
            "{}Reconcile ({}): cash set: {after}{}",
            if self.mode == Mode::Live { "LIVE " } else { "" },
            self.mode,
            if self.mode == Mode::Live {
                ". The terminal's books only: no money moved at the broker"
            } else {
                ""
            }
        );
        self.alert("system", &tell);
        Ok(after)
    }

    pub async fn reconcile_order_preview(&self, symbol: &str) -> Result<OrderPlan> {
        if self.mode == Mode::Live {
            bail!(LIVE_ORDER_CLOSED);
        }
        let sym = symbol.trim().to_ascii_uppercase();
        self.a_books_fund(&sym)?;
        let _one = self.action_lock().await?;
        self.fresh_read().await?;
        let (mut p, _) = self.plan_order(&sym, None).await?;
        let at = (self.clock)();
        p.preview_id = format!(
            "{}-{}",
            at.timestamp_millis(),
            PREVIEW_SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        );
        self.reconcile_previews.lock().expect("previews").insert(
            sym,
            Previewed {
                id: p.preview_id.clone(),
                side: p.side,
                shares: p.shares,
                limit: p.limit,
                at,
            },
        );
        Ok(p)
    }

    async fn plan_order(&self, sym: &str, limit: Option<f64>) -> Result<(OrderPlan, OrderSpec)> {
        if self.mode == Mode::Live {
            bail!(LIVE_ORDER_CLOSED);
        }
        let l = self.look_held(sym).await?;
        if let Some(b) = l.blocked.first() {
            bail!("{b}; nothing sent");
        }
        let diff = l.books_total - l.broker;
        let shares = diff.abs().round();
        if (diff.abs() - shares).abs() > 1e-6 || shares < 1.0 {
            bail!("the difference in {sym} is {diff}, not whole shares; nothing sent");
        }
        let side = if diff > 0.0 { Side::Buy } else { Side::Sell };
        if side == Side::Sell && shares > l.account + 1e-9 {
            bail!(
                "a sale of {shares} {sym} but the account holds {}: it would go short; nothing sent",
                l.account
            );
        }
        let now = (self.clock)();
        if !calendar::is_open(now) {
            bail!("only in the regular session (9:30 am to the close, New York); nothing sent");
        }
        if let Err(e) = self.store.probe_write() {
            bail!("the store takes no write ({e:#}); nothing sent");
        }
        if side == Side::Buy
            && let Ok(free) = free_bytes(&self.root)
            && free < MIN_FREE_FOR_ENTRY
        {
            bail!(
                "only {} MB free on the disk; nothing sent",
                free / (1024 * 1024)
            );
        }
        match self.port.account().await {
            Ok(a) if !station_core::live::is_paper_id(&a) => bail!(
                "the paper Gateway reports {}, not a paper account; nothing sent",
                station_core::live::mask(&a)
            ),
            Ok(_) => {}
            Err(e) => bail!("could not confirm the account ({e}); nothing sent"),
        }
        let (est, price_src) = match self.port.quote(sym).await {
            Ok(q) => {
                let p = match side {
                    Side::Buy => q.ask.or(q.last).or(q.close),
                    Side::Sell => q.bid.or(q.last).or(q.close),
                };
                match p.filter(|p| p.is_finite() && *p > 0.0) {
                    Some(p) => (
                        p,
                        format!(
                            "the broker's quote ({})",
                            q.data_type.as_deref().unwrap_or("as given")
                        ),
                    ),
                    None => self.close_price(sym, &l)?,
                }
            }
            Err(_) => self.close_price(sym, &l)?,
        };
        let limit = limit.unwrap_or_else(|| {
            round2(match side {
                Side::Buy => est * 1.01,
                Side::Sell => est * 0.99,
            })
        });
        let day = calendar::session_day(now).context("no trading calendar for this date")?;
        let base = format!(
            "{RECONCILE}-{}-{sym}-{}",
            day.format("%Y%m%d"),
            side.as_str()
        );
        let mut r = base.clone();
        let mut n = 2;
        while self
            .store
            .reconcile_orders(self.mode, &[])?
            .iter()
            .any(|o| o.order_ref == r)
        {
            r = format!("{base}-{n}");
            n += 1;
        }
        let spec = OrderSpec {
            symbol: sym.to_string(),
            side,
            shares: shares as u32,
            kind: OrderKind::Limit(limit),
            order_ref: r,
            stop: None,
        };
        let preview = match self.port.preview_order(&spec).await {
            Ok(p) if p.ok() => p,
            Ok(p) => bail!(
                "the broker's preview refused it: {} {} {}; nothing sent",
                p.reject_reason,
                p.warning,
                p.notices.join("; ")
            ),
            Err(e) => bail!("the broker's preview did not answer ({e}); nothing sent"),
        };
        Ok((
            OrderPlan {
                symbol: sym.to_string(),
                side,
                shares: shares as u32,
                est_price: est,
                price_src,
                limit,
                value: shares * est,
                cost: station_core::CostModel::ibkr_pro().cost(shares, est),
                commission: preview.commission,
                books: l.books_total,
                broker: l.broker,
                account: l.account,
                notices: preview.notices,
                preview_id: String::new(),
            },
            spec,
        ))
    }

    fn close_price(&self, sym: &str, l: &Look) -> Result<(f64, String)> {
        match &l.last_close {
            Some((d, c)) => Ok((*c, format!("the last close ({d}); no quote was read"))),
            None => bail!("no price for {sym}: no quote and no close kept; nothing sent"),
        }
    }

    pub async fn reconcile_order_send(
        &self,
        symbol: &str,
        preview_id: &str,
        side: Side,
        shares: u32,
        limit: f64,
        by: &str,
    ) -> Result<String> {
        if self.mode == Mode::Live {
            bail!(LIVE_ORDER_CLOSED);
        }
        let sym = symbol.trim().to_ascii_uppercase();
        self.a_books_fund(&sym)?;
        let seen = {
            let mut kept = self.reconcile_previews.lock().expect("previews");
            match kept.get(&sym) {
                None => bail!(
                    "Preview this order first (a preview is used once, and none is kept past a restart); nothing sent"
                ),
                Some(p) if p.id != preview_id => {
                    bail!("the preview changed on another screen: preview again; nothing sent")
                }
                Some(p)
                    if p.side != side || p.shares != shares || (p.limit - limit).abs() > 1e-9 =>
                {
                    bail!(
                        "this is not the order previewed ({} {} {sym} at ${:.2}): preview again; nothing sent",
                        p.side.as_str(),
                        p.shares,
                        p.limit
                    )
                }
                Some(_) => kept.remove(&sym).expect("kept"),
            }
        };
        let _one = self
            .action_lock()
            .await
            .map_err(|e| anyhow::anyhow!("{e:#}; preview again; nothing sent"))?;
        if (self.clock)() - seen.at > chrono::Duration::minutes(PREVIEW_WINDOW_MINUTES) {
            bail!(
                "the preview is older than {PREVIEW_WINDOW_MINUTES} minutes: preview again; nothing sent"
            );
        }
        self.fresh_read().await?;
        let (p, spec) = self.plan_order(&sym, Some(seen.limit)).await?;
        if p.side != side || p.shares != shares {
            bail!(
                "the difference changed since the preview: now {} {} {sym}; preview again; nothing sent",
                p.side.as_str(),
                p.shares
            );
        }
        let day = calendar::session_day((self.clock)()).context("no trading calendar")?;
        let version = station_core::version_id(
            &serde_json::json!({"kind": "reconcile_order", "type": "LMT", "tif": "DAY", "bound": "the difference"}),
        );
        let r = spec.order_ref.clone();
        let row = NewReconcileOrder {
            mode: self.mode,
            version,
            order_ref: r.clone(),
            session_day: day.to_string(),
            symbol: sym.clone(),
            side,
            shares: shares as f64,
            limit_price: p.limit,
            est_price: p.est_price,
            books_shares: p.books,
            broker_shares: p.broker,
            by: by.to_string(),
        };
        if self.store.insert_reconcile_order(&row)? == Insert::Duplicate {
            bail!("reference {r} was already used; nothing sent");
        }
        let live = if self.mode == Mode::Live { "LIVE " } else { "" };
        let what = format!(
            "{} {shares} {sym}, limit ${:.2} for the day, as previewed ({r}); books unchanged",
            side.as_str(),
            p.limit
        );
        let answer = self.port.place_order(&spec).await;
        let went = answer.is_ok();
        let (words, kept) = match answer {
            Ok(placed) => (
                format!(
                    "Reconcile order sent: {what}. The broker says {}",
                    placed.status
                ),
                self.store.update_reconcile_order(
                    self.mode,
                    &r,
                    &placed.status,
                    Some(placed.order_id as i64),
                    &placed.detail,
                ),
            ),
            Err(e) => {
                let m = e.to_string();
                let how = if matches!(e, BrokerError::Timeout(_)) {
                    "sent, no answer"
                } else {
                    "the send failed"
                };
                (
                    format!(
                        "Reconcile order {how} ({m}): {what}. Saved as unknown; it is never sent again: the read-back finds out"
                    ),
                    self.store
                        .update_reconcile_order(self.mode, &r, "unknown", None, &m),
                )
            }
        };
        let changed = self
            .store
            .insert_change(
                "reconcile_order",
                &format!(
                    "{sym} {}: the books hold {}, the broker's account holds {} for them",
                    self.mode, p.books, p.broker
                ),
                &words,
                by,
            )
            .map(|_| ());
        let words = match kept.and(changed) {
            Ok(()) => words,
            Err(e) => format!(
                "{}: {words}. The store could not record it ({e:#}): its row stays as saved before the send ({r}, sending), and the read-back finds the order at the broker by that reference; nothing is sent again by itself",
                if went {
                    "AN ORDER WAS SENT"
                } else {
                    "AN ORDER MAY HAVE BEEN SENT"
                }
            ),
        };
        self.alert("system", &format!("{live}{words}."));
        Ok(words)
    }

    pub(crate) fn resolve_reconcile_orders(
        &self,
        execs: &[broker::BrokerExecution],
        open: &[broker::OpenOrder],
        completed: &[broker::OpenOrder],
        last: bool,
    ) -> Result<()> {
        let live = if self.mode == Mode::Live { "LIVE " } else { "" };
        let all = self.store.reconcile_orders(self.mode, &[])?;
        for e in execs {
            let Some(o) = all.iter().find(|o| o.order_ref == e.order_ref) else {
                continue;
            };
            let new = self.store.record_reconcile_fill(
                self.mode,
                &o.order_ref,
                &e.exec_id,
                &e.symbol,
                e.side,
                e.shares,
                e.price,
                e.commission,
                &e.time,
            )?;
            if new && !store::WORKING.contains(&o.status.as_str()) {
                let read = self
                    .store
                    .reconcile_orders(self.mode, &[])?
                    .into_iter()
                    .find(|x| x.order_ref == o.order_ref)
                    .map_or(e.shares, |x| x.filled);
                self.alert(
                    "system",
                    &format!(
                        "{live}Reconcile order {} ({}): a fill read late, {} {} at ${:.2}; {read} of {} now read. Books unchanged; the read-back compares the books and the broker again.",
                        o.order_ref,
                        o.status,
                        e.shares,
                        o.symbol,
                        e.price,
                        o.shares
                    ),
                );
            }
        }
        for o in self.store.reconcile_orders(self.mode, store::WORKING)? {
            let same = |b: &&broker::OpenOrder| {
                b.order_ref == o.order_ref
                    || (b.order_ref.is_empty()
                        && o.broker_order_id
                            .is_some_and(|id| id as i32 == b.order_id && id != 0))
            };
            let seen: f64 = execs
                .iter()
                .filter(|e| e.order_ref == o.order_ref)
                .fold(0.0, |a, e| a + e.shares)
                .max(o.filled);
            let old = || {
                chrono::DateTime::parse_from_rfc3339(&o.created_at)
                    .map(|t| {
                        chrono::Utc::now().signed_duration_since(t.with_timezone(&chrono::Utc))
                    })
                    .unwrap_or_default()
                    >= self.gone_after
            };
            let status = if let Some(b) = open.iter().find(same) {
                if b.is_working() {
                    if o.status == "working" {
                        continue;
                    }
                    "working"
                } else {
                    match b.status.as_str() {
                        "Filled" => "filled",
                        "Cancelled" | "ApiCancelled" => "cancelled",
                        "Inactive" => "rejected",
                        _ => continue,
                    }
                }
            } else if let Some(b) = completed.iter().find(same) {
                match b.status.as_str() {
                    "Filled" => "filled",
                    "Cancelled" | "ApiCancelled" => "cancelled",
                    "Inactive" => "rejected",
                    _ => continue,
                }
            } else if seen + 1e-9 >= o.shares {
                "filled"
            } else if !last || !old() {
                continue;
            } else {
                "gone"
            };
            let unread = status == "filled" && seen + 1e-9 < o.shares;
            if unread && !last && !old() {
                continue;
            }
            self.store
                .update_reconcile_order(self.mode, &o.order_ref, status, None, "")?;
            if status == "working" {
                continue;
            }
            let text = if status == "filled" && !unread {
                format!(
                    "{live}Reconcile order {} filled: {} {} {}. The read-back compares the books and the broker again.",
                    o.order_ref,
                    o.side.as_str(),
                    o.shares,
                    o.symbol
                )
            } else if unread {
                format!(
                    "{live}Reconcile order {} filled at the broker (its own record): {} {} {}. Its fills are not all read yet ({seen} of {} read); each is written when the read-back sees it, and the read-back compares the books and the broker again.",
                    o.order_ref,
                    o.side.as_str(),
                    o.shares,
                    o.symbol,
                    o.shares
                )
            } else {
                format!(
                    "{live}Reconcile order {} ended {status} with {seen} of {} {} filled. Nothing is sent again by itself; the halt stays until the books and the broker agree.",
                    o.order_ref, o.shares, o.symbol
                )
            };
            self.alert("system", &text);
        }
        Ok(())
    }

    pub(crate) fn is_reconcile_ref(&self, order_ref: &str) -> bool {
        order_ref.starts_with(&format!("{RECONCILE}-"))
            && self
                .store
                .reconcile_orders(self.mode, &[])
                .is_ok_and(|v| v.iter().any(|o| o.order_ref == order_ref))
    }
}

#[cfg(test)]
mod tests {
    use super::{fund_shares, fund_shares_in, share_out};

    #[test]
    fn only_the_funds_own_shares_are_counted() {
        let row = |sym: &str, n: f64, sec: &str, cur: &str| broker::BrokerPosition {
            symbol: sym.into(),
            shares: n,
            average_cost: 1.0,
            sec_type: sec.into(),
            currency: cur.into(),
        };
        let table: Vec<(Vec<broker::BrokerPosition>, f64)> = vec![
            (vec![], 0.0),
            (vec![row("GLDM", 69.0, "STK", "USD")], 69.0),
            (vec![row("GLDM", 0.5, "STK", "USD")], 0.5),
            (vec![row("GLDM", -3.0, "STK", "USD")], -3.0),
            (vec![row("GLDM", 0.0, "STK", "USD")], 0.0),
            (
                vec![
                    row("GLDM", 60.0, "STK", "USD"),
                    row("GLDM", 9.0, "STK", "USD"),
                ],
                69.0,
            ),
            (vec![row("GLDM", 2.0, "OPT", "USD")], 0.0),
            (vec![row("GLDM", -2.0, "OPT", "USD")], 0.0),
            (vec![row("GLDM", 1.0, "FUT", "USD")], 0.0),
            (vec![row("GLDM", 1.0, "FOP", "USD")], 0.0),
            (vec![row("GLDM", 1.0, "WAR", "USD")], 0.0),
            (vec![row("GLDM", 1.0, "BOND", "USD")], 0.0),
            (vec![row("GLDM", 1.0, "OTHER", "USD")], 0.0),
            (vec![row("GLDM", 1.0, "", "")], 0.0),
            (vec![row("GLDM", 100.0, "STK", "CAD")], 0.0),
            (vec![row("GLDM", 100.0, "STK", "")], 0.0),
            (vec![row("XLY", 10.0, "STK", "USD")], 0.0),
            (
                vec![
                    row("GLDM", 69.0, "STK", "USD"),
                    row("GLDM", 1.0, "OPT", "USD"),
                    row("GLDM", -1.0, "OPT", "USD"),
                    row("GLDM", 5.0, "FUT", "USD"),
                    row("GLDM", 100.0, "STK", "CAD"),
                    row("XLY", 10.0, "STK", "USD"),
                ],
                69.0,
            ),
        ];
        for (rows, want) in &table {
            assert_eq!(fund_shares_in(rows, "GLDM"), *want, "{rows:?}");
        }
        let all = fund_shares(&table.last().unwrap().0);
        assert_eq!(all.len(), 2);
        assert_eq!(all["GLDM"], 69.0);
        assert_eq!(all["XLY"], 10.0);
    }

    #[test]
    fn the_broker_count_is_shared_in_proportion_in_whole_shares() {
        let b = |v: &[(&str, f64)]| {
            v.iter()
                .map(|(s, n)| (s.to_string(), *n))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            share_out(100.0, &b(&[("bot1", 69.0), ("bot1_ai", 69.0)])),
            b(&[("bot1", 50.0), ("bot1_ai", 50.0)])
        );
        assert_eq!(
            share_out(0.0, &b(&[("bot1", 69.0), ("bot1_ai", 69.0)])),
            b(&[("bot1", 0.0), ("bot1_ai", 0.0)])
        );
        let s = share_out(101.0, &b(&[("bot1", 69.0), ("bot1_ai", 69.0)]));
        assert_eq!(s.iter().map(|x| x.1).sum::<f64>(), 101.0);
        assert_eq!(share_out(10.0, &b(&[("bot1", 0.0)])), b(&[("bot1", 10.0)]));
    }
}
