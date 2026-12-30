use std::collections::BTreeMap;
use std::path::Path;

use alerts::Messenger;
use anyhow::Result;
use broker::{
    Broker, BrokerError, BrokerExecution, BrokerPosition, BrokerResult, Change, OpenOrder,
    OrderSpec, Placed, Preview,
};
use chrono::{DateTime, Utc};
use engine::{Engine, OrderPort, calendar};
use station_core::Mode;
use store::{BOOKS_RESET, BookReset, Store};

pub const BY: &str = "station paper-reset-books";

#[derive(Debug, Clone, Default)]
pub struct Look {
    pub lines: Vec<String>,
    pub resets: Vec<BookReset>,
    pub refusal: Option<String>,
    pub read: bool,
    pub agree: bool,
}

impl Look {
    pub fn dry_run(&self) -> (Vec<String>, bool) {
        let mut lines = self.lines.clone();
        if !self.read {
            return (lines, false);
        }
        if lines.last().is_some_and(|l| l.starts_with("Refused: ")) {
            lines.pop();
        }
        if self.agree {
            lines.push("Books and broker agree (both flat); nothing to do.".into());
            return (lines, true);
        }
        if let Some(w) = &self.refusal {
            lines.push(format!("--apply would refuse: {w}"));
        }
        (lines, self.refusal.is_none())
    }
}

fn refused(mut lines: Vec<String>, why: String) -> Look {
    lines.push(format!("Refused: {why}"));
    Look {
        lines,
        refusal: Some(why),
        ..Look::default()
    }
}

pub async fn look<P: OrderPort>(
    mode: Mode,
    port: &P,
    store: &Store,
    paper_money: &BTreeMap<String, f64>,
    now: DateTime<Utc>,
) -> Result<Look> {
    let mut lines = vec![];
    if mode != Mode::Paper {
        return Ok(refused(
            lines,
            format!(
                "this is the {mode} side; paper-reset-books acts on paper only. Nothing was read."
            ),
        ));
    }
    let account = match port.account().await {
        Ok(a) => a,
        Err(e) => {
            return Ok(refused(
                lines,
                format!(
                    "the paper Gateway's account could not be read ({e}). Nothing else was read."
                ),
            ));
        }
    };
    if !station_core::live::is_paper_id(&account) {
        return Ok(refused(
            lines,
            format!(
                "the link is on account {}, not a paper account (DU…). Nothing else was read.",
                station_core::live::mask(&account)
            ),
        ));
    }
    if port.accounts_reported() > 1 {
        return Ok(refused(
            lines,
            format!(
                "the paper Gateway lists {} accounts and positions are read for the first only ({}); a second account's holdings would not be seen. Nothing else was read.",
                port.accounts_reported(),
                station_core::live::mask(&account)
            ),
        ));
    }
    let held = port.positions().await?;
    let open: Vec<OpenOrder> = port
        .open_orders()
        .await?
        .into_iter()
        .filter(|o| o.is_working())
        .collect();
    let today = calendar::ny(now).0.to_string();
    lines.push(format!(
        "Paper account {}, read at {} New York.",
        station_core::live::mask(&account),
        calendar::ny(now).1.format("%H:%M")
    ));

    lines.push("The books (table books, table positions):".into());
    let mut resets = vec![];
    for b in store.books(Mode::Paper)? {
        let pos = store.positions(&b.strategy, Mode::Paper)?;
        let r = BookReset {
            strategy: b.strategy.clone(),
            money: b.money,
            cash: b.cash,
            held: pos,
        };
        lines.push(format!(
            "  {}: {}; cash ${:.2}; money ${:.2}",
            b.strategy,
            r.held_words(),
            b.cash,
            b.money
        ));
        if !r.held.is_empty() {
            resets.push(r);
        }
    }

    lines.push("The broker's paper account:".into());
    let holding: Vec<&BrokerPosition> = held.iter().filter(|p| p.shares.abs() > 1e-9).collect();
    if holding.is_empty() {
        lines.push("  holds nothing".into());
    }
    for p in &holding {
        lines.push(format!("  {} {}", p.shares, p.symbol));
    }
    if open.is_empty() {
        lines.push("  no working order".into());
    }
    for o in &open {
        lines.push(format!(
            "  working: {} {} {} {} ({})",
            o.order_ref, o.side, o.shares, o.symbol, o.status
        ));
    }

    lines.push("What --apply would change (one transaction; no order, no fill):".into());
    if resets.is_empty() {
        lines.push("  nothing: every paper book already holds nothing".into());
    }
    for r in &resets {
        lines.push(format!(
            "  {}: {} closed out of the book at no trade; cash ${:.2} -> ${:.2}",
            r.strategy,
            r.held_words(),
            r.cash,
            r.money
        ));
    }
    lines.push("  every other book, every order and every fill: unchanged".into());

    let why = refusal(store, &resets, &holding, &open, paper_money, &today)?;
    let agree = holding.is_empty() && open.is_empty() && resets.is_empty();
    match why {
        Some(w) => Ok(Look {
            read: true,
            agree,
            ..refused(lines, w)
        }),
        None => {
            lines.push("Every condition holds: --apply would make the change above.".into());
            Ok(Look {
                lines,
                resets,
                refusal: None,
                read: true,
                agree,
            })
        }
    }
}

fn refusal(
    store: &Store,
    resets: &[BookReset],
    holding: &[&BrokerPosition],
    open: &[OpenOrder],
    paper_money: &BTreeMap<String, f64>,
    today: &str,
) -> Result<Option<String>> {
    if !holding.is_empty() || !open.is_empty() {
        let mut what: Vec<String> = holding
            .iter()
            .map(|p| format!("{} {}", p.shares, p.symbol))
            .collect();
        what.extend(
            open.iter()
                .map(|o| format!("working order {}", o.order_ref)),
        );
        return Ok(Some(format!(
            "the broker's paper account is not empty (it holds {}); this tool is only for an account reset at IBKR. Nothing changed.",
            what.join(", ")
        )));
    }
    let mut options: Vec<String> = store
        .option_positions("me", Mode::Paper)?
        .into_iter()
        .filter(|p| p.contracts.abs() > 1e-9)
        .map(|p| format!("{} of con id {}", p.contracts, p.contract.con_id))
        .collect();
    options.extend(
        store
            .option_orders_with_status(Mode::Paper, store::WORKING)?
            .into_iter()
            .filter(|o| o.strategy == "me")
            .map(|o| format!("working option order {}", o.order_ref)),
    );
    if !options.is_empty() {
        return Ok(Some(format!(
            "the me paper book holds an option or has one working ({}): close it and let the read-back see it first. Nothing changed.",
            options.join(", ")
        )));
    }
    if !store.notes(BOOKS_RESET, Some(today))?.is_empty() {
        return Ok(Some(format!(
            "the paper books were already reset today ({today}). Nothing changed."
        )));
    }
    if resets.is_empty() {
        return Ok(Some(
            "no paper book holds anything; nothing to reset.".into(),
        ));
    }
    for r in resets {
        let halted = store
            .halts(Some(&r.strategy), Mode::Paper)?
            .iter()
            .any(|h| h.reason == "books_mismatch");
        if !halted {
            return Ok(Some(format!(
                "{} has no books_mismatch halt; this tool is not for an account the program has not found wrong. Nothing changed.",
                r.strategy
            )));
        }
    }
    let unsettled: Vec<String> = store
        .orders_with_status(Mode::Paper, store::WORKING)?
        .into_iter()
        .filter(|o| o.session_day == today || resets.iter().any(|r| r.strategy == o.strategy))
        .map(|o| format!("{} ({})", o.order_ref, o.status))
        .collect();
    if !unsettled.is_empty() {
        return Ok(Some(format!(
            "orders are unsettled in the store: {}. Wait for the read-back to settle them. Nothing changed.",
            unsettled.join(", ")
        )));
    }
    for r in resets {
        match paper_money.get(&r.strategy) {
            Some(m) if (m - r.money).abs() < 1e-9 => {}
            Some(m) => {
                return Ok(Some(format!(
                    "{}'s money is ${:.2} in the store but paper_money in config/system.yaml says ${m:.2}; which is its starting amount is yours to say. Nothing changed.",
                    r.strategy, r.money
                )));
            }
            None => {
                return Ok(Some(format!(
                    "config/system.yaml has no paper_money for {}. Nothing changed.",
                    r.strategy
                )));
            }
        }
    }
    Ok(None)
}

pub async fn apply<P: OrderPort, M: Messenger, R: OrderPort, T: Messenger>(
    engine: &Engine<P, M>,
    port: &R,
    paper_money: &BTreeMap<String, f64>,
    telegram: &T,
    now: DateTime<Utc>,
    root: &Path,
) -> Result<Look> {
    let store = &engine.store;
    let mut l = look(engine.mode(), port, store, paper_money, now).await?;
    if l.refusal.is_some() {
        if l.read {
            log(root, &l.lines);
        }
        return Ok(l);
    }
    let today = calendar::ny(now).0.to_string();
    let since = store
        .halts(None, Mode::Paper)?
        .into_iter()
        .filter(|h| h.reason == "books_mismatch")
        .map(|h| h.since)
        .min()
        .unwrap_or_default();
    let why = format!(
        "The paper account was reset at Interactive Brokers (found holding nothing by the read-back of {since}); your word of {today}: books reset to their starting amount to agree with it. A marked reset, not a trade."
    );
    if let Err(e) = store.reset_paper_books(&today, &l.resets, &why, BY) {
        let w = format!("{e:#}");
        l.lines.push(format!("Refused: {w}"));
        l.refusal = Some(w);
        log(root, &l.lines);
        return Ok(l);
    }
    l.lines.push(format!(
        "Written in one transaction: {} book(s) flat at their money; a row in Changes and a {BOOKS_RESET} note per book.",
        l.resets.len()
    ));
    let words: Vec<String> = l
        .resets
        .iter()
        .map(|r| {
            format!(
                "{} {} and ${:.2} cash -> nothing and ${:.2}",
                r.strategy,
                r.held_words(),
                r.cash,
                r.money
            )
        })
        .collect();
    let line = format!(
        "Paper books reset to agree with the paper account reset at IBKR (no trade): {}.",
        words.join("; ")
    );
    if let Err(e) = telegram.send(&line) {
        l.lines.push(format!("Telegram: not sent ({e})."));
    }
    match port.positions().await {
        Ok(held) => match engine.reconcile(&held, &[]) {
            Ok(problems) => {
                if problems.is_empty() {
                    l.lines
                        .push("Books against the broker: they agree (both flat).".into());
                }
                for p in problems {
                    l.lines.push(format!("Books against the broker: {p}"));
                }
            }
            Err(e) => l.lines.push(format!(
                "The comparison with the broker failed ({e:#}); the halts stay until the next read-back compares."
            )),
        },
        Err(e) => l.lines.push(format!(
            "The broker could not be read again ({e}); the halts stay until the next read-back compares."
        )),
    }
    match store.halts(None, Mode::Paper) {
        Ok(halts) => {
            if halts.is_empty() {
                l.lines.push("Halts: none.".into());
            }
            for h in halts {
                l.lines.push(format!(
                    "Halt still on: {} ({}) since {}: {}",
                    h.strategy, h.reason, h.since, h.detail
                ));
            }
        }
        Err(e) => l
            .lines
            .push(format!("The halts could not be read ({e:#}).")),
    }
    log(root, &l.lines);
    Ok(l)
}

pub fn log(root: &Path, lines: &[String]) {
    use std::io::Write as _;
    let dir = root.join("logs/paper");
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("paper-reset-books.log"))
    {
        let _ = writeln!(f, "== {}", Utc::now().to_rfc3339());
        for l in lines {
            let _ = writeln!(f, "{l}");
        }
    }
}

pub struct ReadOnly(pub Broker);

fn no_orders() -> BrokerError {
    BrokerError::Broker("paper-reset-books sends no order".into())
}

impl OrderPort for ReadOnly {
    async fn account(&self) -> BrokerResult<String> {
        self.0.account().await
    }
    fn accounts_reported(&self) -> usize {
        self.0.status().accounts
    }
    async fn preview_order(&self, _spec: &OrderSpec) -> BrokerResult<Preview> {
        Err(no_orders())
    }
    async fn place_order(&self, _spec: &OrderSpec) -> BrokerResult<Placed> {
        Err(no_orders())
    }
    async fn cancel_order(&self, _order_id: i32) -> BrokerResult<String> {
        Err(no_orders())
    }
    async fn modify_order(&self, _change: &Change) -> BrokerResult<Placed> {
        Err(no_orders())
    }
    async fn open_orders(&self) -> BrokerResult<Vec<OpenOrder>> {
        self.0.open_orders().await
    }
    async fn completed_orders(&self) -> BrokerResult<Vec<OpenOrder>> {
        self.0.completed_orders().await
    }
    async fn executions(&self) -> BrokerResult<Vec<BrokerExecution>> {
        self.0.executions().await
    }
    async fn positions(&self) -> BrokerResult<Vec<BrokerPosition>> {
        self.0.positions().await
    }
    async fn daily_bars(&self, symbol: &str, days: u32) -> BrokerResult<Vec<station_core::Bar>> {
        self.0.daily_bars(symbol, days).await
    }
    async fn adjusted_daily_bars(
        &self,
        symbol: &str,
        span: broker::BarSpan,
    ) -> BrokerResult<Vec<station_core::Bar>> {
        self.0.adjusted_daily_bars(symbol, span).await
    }
}
