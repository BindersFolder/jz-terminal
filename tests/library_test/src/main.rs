//! P1 library test: proves the ibapi crate does what Trading Station needs.
//!
//! Paper only. Hard-coded to 127.0.0.1:4002 and client id 72; it reads no
//! .env file and no secrets. It refuses to run past step a unless every
//! account the Gateway reports starts with DU.
//!
//! This binary sends paper orders straight through ibapi. It is the one-off
//! library test (build step 0), not part of the program. In the program only
//! the engine crate sends, changes or cancels orders.
//!
//! Every order it places is tracked and cancelled before it exits, and it
//! ends by listing what is still open for client 72.
//!
//! `--orders-only` runs a, d, e, f and the cleanup only: no Gateway restart,
//! so a fresh session can be checked for write access without a new login.

use std::collections::BTreeMap;
use std::process::ExitCode;
use std::time::Duration;

use ibapi::TRANSPORT_RECONNECT_CODE;
use ibapi::orders::{CancelOrder, Order, OrderStatusKind, TimeInForce};
use ibapi::prelude::*;
use time::OffsetDateTime;
use tokio::time::{Instant, timeout, timeout_at};

const ADDRESS: &str = "127.0.0.1:4002";
const CLIENT_ID: i32 = 72;
const CONTAINER: &str = "ib-gateway-paper";
const STEP_TIMEOUT: Duration = Duration::from_secs(120);
const RECONNECT_TIMEOUT: Duration = Duration::from_secs(300);
const SETTLE: Duration = Duration::from_secs(4);

/// Next item from a subscription, or None once the deadline passes or the
/// stream ends.
macro_rules! next_until {
    ($sub:expr, $deadline:expr) => {
        match timeout_at($deadline, $sub.next()).await {
            Ok(Some(item)) => Some(item),
            _ => None,
        }
    };
}

struct Step {
    name: &'static str,
    pass: bool,
    evidence: Vec<String>,
}

impl Step {
    fn new(name: &'static str) -> Self {
        println!("\n=== {name}");
        Step {
            name,
            pass: false,
            evidence: Vec::new(),
        }
    }

    fn note(&mut self, line: impl Into<String>) {
        let line = line.into();
        println!("  {line}");
        self.evidence.push(line);
    }

    fn finish(mut self, pass: bool) -> Self {
        self.pass = pass;
        println!("  -> {}", if pass { "PASS" } else { "FAIL" });
        self
    }
}

struct Ctx {
    client: Client,
    account: String,
    tracked: Vec<i32>,
}

fn mask(account: &str) -> String {
    let n = account.len();
    if n <= 5 {
        return account.to_string();
    }
    format!("{}…{}", &account[..2], &account[n - 3..])
}

fn round_cents(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

fn is_working(status: &OrderStatusKind) -> bool {
    matches!(
        status,
        OrderStatusKind::ApiPending
            | OrderStatusKind::PendingSubmit
            | OrderStatusKind::PreSubmitted
            | OrderStatusKind::Submitted
    )
}

fn stock(symbol: &str) -> Contract {
    Contract::stock(symbol).build()
}

fn base_order(account: &str, action: Action, order_type: &str, order_ref: &str) -> Order {
    Order {
        action,
        total_quantity: 1.0,
        order_type: order_type.to_string(),
        account: account.to_string(),
        order_ref: order_ref.to_string(),
        transmit: true,
        ..Order::default()
    }
}

/// One line per open order of this client: id -> (status, description).
async fn open_orders(client: &Client) -> Result<BTreeMap<i32, (OrderStatusKind, String)>, String> {
    let mut sub = client
        .open_orders()
        .await
        .map_err(|e| format!("open_orders: {e}"))?;
    let mut out: BTreeMap<i32, (OrderStatusKind, String)> = BTreeMap::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    while let Some(item) = next_until!(sub, deadline) {
        match item {
            Ok(SubscriptionItem::Data(Orders::OrderData(d))) => {
                let desc = format!(
                    "{:?} {} {} {} tif={:?} lmt={:?} aux={:?} parent={} ref='{}' transmit={}",
                    d.order.action,
                    d.order.total_quantity,
                    d.contract.symbol,
                    d.order.order_type,
                    d.order.tif,
                    d.order.limit_price,
                    d.order.aux_price,
                    d.order.parent_id,
                    d.order.order_ref,
                    d.order.transmit,
                );
                out.insert(d.order_id, (d.order_state.status.clone(), desc));
            }
            Ok(SubscriptionItem::Data(Orders::OrderStatus(s))) => {
                if let Some(entry) = out.get_mut(&s.order_id) {
                    entry.0 = s.status.clone();
                }
            }
            Ok(SubscriptionItem::Notice(n)) => println!("  notice (open orders): {n}"),
            Err(e) => return Err(format!("open_orders stream: {e}")),
        }
    }
    Ok(out)
}

/// Sends an order and records what the broker answers within `wait`.
async fn place(
    ctx: &mut Ctx,
    step: &mut Step,
    contract: &Contract,
    order: &Order,
    wait: Duration,
) -> Result<i32, String> {
    let id = ctx.client.next_order_id();
    let mut sub = ctx
        .client
        .place_order(id, contract, order)
        .await
        .map_err(|e| format!("place_order {id}: {e}"))?;
    if !order.what_if {
        ctx.tracked.push(id);
    }
    step.note(format!(
        "sent order {id}: {:?} 1 {} {} tif={:?} lmt={:?} aux={:?} parent={} ref='{}' what_if={} transmit={}",
        order.action,
        contract.symbol,
        order.order_type,
        order.tif,
        order.limit_price,
        order.aux_price,
        order.parent_id,
        order.order_ref,
        order.what_if,
        order.transmit
    ));
    if !order.transmit {
        // A parent held for its child gets no answer until the child goes.
        return Ok(id);
    }
    let deadline = Instant::now() + wait;
    while let Some(item) = next_until!(sub, deadline) {
        match item {
            Ok(SubscriptionItem::Data(PlaceOrder::OrderStatus(s))) => {
                step.note(format!(
                    "  status {}: {:?} filled={} remaining={}",
                    s.order_id, s.status, s.filled, s.remaining
                ));
            }
            Ok(SubscriptionItem::Data(PlaceOrder::OpenOrder(d))) => {
                let st = &d.order_state;
                if order.what_if {
                    step.note(format!(
                        "  what-if {}: status={:?} commission={:?} (min {:?} max {:?}) {} init margin change={:?} equity w/ loan after={:?} warning='{}' reject='{}'",
                        d.order_id,
                        st.status,
                        st.commission,
                        st.minimum_commission,
                        st.maximum_commission,
                        st.commission_currency,
                        st.initial_margin_change,
                        st.equity_with_loan_after,
                        st.warning_text,
                        st.reject_reason
                    ));
                    break;
                }
                step.note(format!(
                    "  open order {}: {:?} ref='{}'",
                    d.order_id, st.status, d.order.order_ref
                ));
            }
            Ok(SubscriptionItem::Data(PlaceOrder::ExecutionData(e))) => {
                step.note(format!(
                    "  EXECUTION {}: {} @ {}",
                    e.execution.order_id, e.execution.shares, e.execution.price
                ));
            }
            Ok(SubscriptionItem::Data(PlaceOrder::CommissionReport(_))) => {}
            Ok(SubscriptionItem::Notice(n)) => step.note(format!("  broker notice: {n}")),
            Err(e) => {
                step.note(format!("  broker error: {e}"));
                break;
            }
        }
    }
    Ok(id)
}

async fn cancel(ctx: &Ctx, step: &mut Step, id: i32) {
    let mut sub = match ctx.client.cancel_order(id, "").await {
        Ok(s) => s,
        Err(e) => {
            step.note(format!("cancel {id}: send failed: {e}"));
            return;
        }
    };
    step.note(format!("cancel sent for {id}"));
    let deadline = Instant::now() + Duration::from_secs(8);
    while let Some(item) = next_until!(sub, deadline) {
        match item {
            Ok(SubscriptionItem::Data(CancelOrder::OrderStatus(s))) => {
                step.note(format!("  status {}: {:?}", s.order_id, s.status));
                if matches!(
                    s.status,
                    OrderStatusKind::Cancelled | OrderStatusKind::ApiCancelled
                ) {
                    break;
                }
            }
            Ok(SubscriptionItem::Notice(n)) => {
                step.note(format!("  broker notice: {n}"));
                if n.is_cancellation() {
                    break;
                }
            }
            Err(e) => {
                step.note(format!("  broker error: {e}"));
                break;
            }
        }
    }
}

/// Cancels anything this run placed that is still working.
async fn cleanup(ctx: &Ctx) -> Step {
    let mut step = Step::new("cleanup: cancel every order this run placed");
    match open_orders(&ctx.client).await {
        Ok(open) => {
            for id in &ctx.tracked {
                if let Some((status, _)) = open.get(id)
                    && is_working(status)
                {
                    cancel(ctx, &mut step, *id).await;
                }
            }
        }
        Err(e) => step.note(format!("could not list open orders: {e}")),
    }
    tokio::time::sleep(SETTLE).await;
    match open_orders(&ctx.client).await {
        Ok(open) => {
            let left: Vec<_> = open.iter().filter(|(_, (s, _))| is_working(s)).collect();
            step.note(format!(
                "working orders left for client {CLIENT_ID}: {}",
                left.len()
            ));
            for (id, (s, d)) in &left {
                step.note(format!("  STILL OPEN {id}: {s:?} {d}"));
            }
            step.finish(left.is_empty())
        }
        Err(e) => {
            step.note(format!("could not list open orders: {e}"));
            step.finish(false)
        }
    }
}

async fn last_close(client: &Client, symbol: &str) -> Result<(String, f64), String> {
    let data = client
        .historical_data(&stock(symbol), HistoricalBarSize::Day)
        .what_to_show(HistoricalWhatToShow::Trades)
        .duration(10.days())
        .fetch()
        .await
        .map_err(|e| format!("{symbol} daily bars: {e}"))?;
    let bar = data.bars.last().ok_or(format!("{symbol}: no daily bars"))?;
    Ok((bar.date.to_string(), bar.close))
}

// ---------------------------------------------------------------- steps

async fn step_a(client: &Client) -> (Step, Option<String>) {
    let mut step = Step::new("a. connect as client 72 and read the account id");
    step.note(format!(
        "connected to {ADDRESS} as client {}",
        client.client_id()
    ));
    step.note(format!("server version {}", client.server_version()));
    match client.managed_accounts().await {
        Ok(accounts) => {
            let masked: Vec<_> = accounts.iter().map(|a| mask(a)).collect();
            step.note(format!("managed accounts: {masked:?}"));
            let all_paper = !accounts.is_empty() && accounts.iter().all(|a| a.starts_with("DU"));
            if all_paper {
                let account = accounts[0].clone();
                step.note(format!("using {} (starts with DU)", mask(&account)));
                (step.finish(true), Some(account))
            } else {
                step.note("REFUSING TO GO ON: not every account starts with DU");
                (step.finish(false), None)
            }
        }
        Err(e) => {
            step.note(format!("managed_accounts failed: {e}"));
            (step.finish(false), None)
        }
    }
}

async fn step_b(ctx: &Ctx) -> Step {
    let mut step = Step::new("b. net liquidation and cash");
    let tags = &[
        AccountSummaryTags::NET_LIQUIDATION,
        AccountSummaryTags::TOTAL_CASH_VALUE,
    ];
    let mut sub = match ctx
        .client
        .account_summary(&AccountGroup("All".to_string()), tags)
        .await
    {
        Ok(s) => s,
        Err(e) => {
            step.note(format!("account_summary failed: {e}"));
            return step.finish(false);
        }
    };
    let (mut net_liq, mut cash) = (None, None);
    let deadline = Instant::now() + Duration::from_secs(20);
    while let Some(item) = next_until!(sub, deadline) {
        match item {
            Ok(SubscriptionItem::Data(AccountSummaryResult::Summary(s)))
                if s.account == ctx.account =>
            {
                step.note(format!("{} = {} {}", s.tag, s.value, s.currency));
                if s.tag == AccountSummaryTags::NET_LIQUIDATION {
                    net_liq = Some(s.value.clone());
                } else if s.tag == AccountSummaryTags::TOTAL_CASH_VALUE {
                    cash = Some(s.value.clone());
                }
            }
            Ok(SubscriptionItem::Data(AccountSummaryResult::Summary(_))) => {}
            Ok(SubscriptionItem::Data(AccountSummaryResult::End)) => break,
            Ok(SubscriptionItem::Notice(n)) => step.note(format!("broker notice: {n}")),
            Err(e) => {
                step.note(format!("broker error: {e}"));
                break;
            }
        }
    }
    let pass = net_liq.is_some() && cash.is_some();
    step.finish(pass)
}

async fn step_c(ctx: &Ctx) -> Step {
    let mut step = Step::new("c. 300 daily bars for QQQ");
    let result = ctx
        .client
        .historical_data(&stock("QQQ"), HistoricalBarSize::Day)
        .what_to_show(HistoricalWhatToShow::Trades)
        .trading_hours(TradingHours::Regular)
        .duration(2.years())
        .fetch()
        .await;
    match result {
        Ok(data) => {
            let n = data.bars.len();
            step.note(format!(
                "received {n} daily bars ({} to {})",
                data.start, data.end
            ));
            let last300 = &data.bars[n.saturating_sub(300)..];
            if let (Some(first), Some(last)) = (last300.first(), last300.last()) {
                step.note(format!(
                    "kept last {}: first {} close {:.2}",
                    last300.len(),
                    first.date,
                    first.close
                ));
                step.note(format!(
                    "last {} O {:.2} H {:.2} L {:.2} C {:.2} V {:?}",
                    last.date, last.open, last.high, last.low, last.close, last.volume
                ));
            }
            step.finish(n >= 300)
        }
        Err(e) => {
            step.note(format!("historical_data failed: {e}"));
            step.finish(false)
        }
    }
}

async fn step_d(ctx: &mut Ctx) -> Step {
    let mut step = Step::new("d. what-if (preview only) market order, 1 QQQM");
    let mut order = base_order(&ctx.account, Action::Buy, "MKT", "P1-WHATIF");
    order.what_if = true;
    let open_before = open_orders(&ctx.client)
        .await
        .map(|m| m.len())
        .unwrap_or(usize::MAX);
    if let Err(e) = place(
        ctx,
        &mut step,
        &stock("QQQM"),
        &order,
        Duration::from_secs(15),
    )
    .await
    {
        step.note(e);
        return step.finish(false);
    }
    let got_preview = step
        .evidence
        .iter()
        .any(|l| l.contains("what-if ") && l.contains("reject=''"));
    let open_after = open_orders(&ctx.client)
        .await
        .map(|m| m.len())
        .unwrap_or(usize::MAX);
    step.note(format!(
        "open orders before {open_before}, after {open_after} (a preview must leave none)"
    ));
    step.finish(got_preview && open_before == open_after)
}

async fn step_e(ctx: &mut Ctx, close: f64) -> Step {
    let mut step =
        Step::new("e. market-on-open buy 1 QQQM with an attached stop, read back, cancel");
    let contract = stock("QQQM");
    let stop = round_cents(close * 0.90);
    step.note(format!(
        "QQQM last close {close:.2}; child stop at {stop:.2} (10% below)"
    ));

    let mut parent = base_order(&ctx.account, Action::Buy, "MKT", "P1-MOO-PARENT");
    parent.tif = TimeInForce::OnOpen;
    parent.transmit = false;
    let parent_id = match place(ctx, &mut step, &contract, &parent, SETTLE).await {
        Ok(id) => id,
        Err(e) => {
            step.note(e);
            return step.finish(false);
        }
    };
    let mut child = base_order(&ctx.account, Action::Sell, "STP", "P1-MOO-STOP");
    child.aux_price = Some(stop);
    child.parent_id = parent_id;
    child.tif = TimeInForce::GoodTillCanceled;
    child.transmit = true;
    let child_id = match place(ctx, &mut step, &contract, &child, Duration::from_secs(8)).await {
        Ok(id) => id,
        Err(e) => {
            step.note(e);
            return step.finish(false);
        }
    };

    tokio::time::sleep(SETTLE).await;
    let open = match open_orders(&ctx.client).await {
        Ok(m) => m,
        Err(e) => {
            step.note(e);
            return step.finish(false);
        }
    };
    let mut both_working = true;
    for id in [parent_id, child_id] {
        match open.get(&id) {
            Some((s, d)) => {
                step.note(format!("read back {id}: {s:?} {d}"));
                both_working &= is_working(s);
            }
            None => {
                step.note(format!("read back {id}: NOT in open orders"));
                both_working = false;
            }
        }
    }
    let child_linked = open
        .get(&child_id)
        .is_some_and(|(_, d)| d.contains(&format!("parent={parent_id} ")));
    step.note(format!(
        "child carries parent id {parent_id}: {child_linked}"
    ));

    cancel(ctx, &mut step, parent_id).await;
    tokio::time::sleep(SETTLE).await;
    let after_parent = open_orders(&ctx.client).await.unwrap_or_default();
    match after_parent.get(&child_id) {
        Some((s, _)) if is_working(s) => {
            step.note(format!(
                "child {child_id} still {s:?} after parent cancel; cancelling it"
            ));
            cancel(ctx, &mut step, child_id).await;
        }
        Some((s, _)) => step.note(format!("child {child_id} went {s:?} with its parent")),
        None => step.note(format!(
            "child {child_id} left the open list with its parent"
        )),
    }
    tokio::time::sleep(SETTLE).await;
    let after = open_orders(&ctx.client).await.unwrap_or_default();
    let gone = [parent_id, child_id]
        .iter()
        .all(|id| after.get(id).is_none_or(|(s, _)| !is_working(s)));
    step.note(format!("both cancelled: {gone}"));
    step.finish(both_working && child_linked && gone)
}

async fn step_f(ctx: &mut Ctx, close: f64) -> Step {
    let mut step =
        Step::new("f. limit order with an order reference, cancel, resend the same reference");
    let contract = stock("QQQM");
    let limit = round_cents(close * 0.98);
    let date = OffsetDateTime::now_utc().date();
    let reference = format!("P1-{date}-QQQM-BUY");
    step.note(format!(
        "QQQM last close {close:.2}; limit {limit:.2} (2% below); ref '{reference}'"
    ));

    let mut order = base_order(&ctx.account, Action::Buy, "LMT", &reference);
    order.limit_price = Some(limit);
    order.tif = TimeInForce::Day;

    let first = match place(ctx, &mut step, &contract, &order, SETTLE).await {
        Ok(id) => id,
        Err(e) => {
            step.note(e);
            return step.finish(false);
        }
    };
    tokio::time::sleep(SETTLE).await;
    let open = open_orders(&ctx.client).await.unwrap_or_default();
    let first_seen = open.get(&first).map(|(s, d)| format!("{s:?} {d}"));
    step.note(format!(
        "read back {first}: {}",
        first_seen.clone().unwrap_or("NOT in open orders".into())
    ));
    cancel(ctx, &mut step, first).await;
    tokio::time::sleep(SETTLE).await;

    step.note("resending: new order id, SAME order reference");
    let second = match place(ctx, &mut step, &contract, &order, Duration::from_secs(8)).await {
        Ok(id) => id,
        Err(e) => {
            step.note(e);
            return step.finish(false);
        }
    };
    tokio::time::sleep(SETTLE).await;
    let open = open_orders(&ctx.client).await.unwrap_or_default();
    let second_state = open.get(&second).map(|(s, _)| s.clone());
    match &second_state {
        Some(s) if is_working(s) => {
            step.note(format!(
                "BROKER ACCEPTED the duplicate reference: order {second} is {s:?}"
            ));
            step.note("=> IBKR does not refuse a repeated order reference; the engine must");
            cancel(ctx, &mut step, second).await;
        }
        Some(s) => step.note(format!(
            "broker answered the duplicate reference with order {second} {s:?}"
        )),
        None => step.note(format!(
            "duplicate reference: order {second} not in open orders (refused?)"
        )),
    }
    tokio::time::sleep(SETTLE).await;
    let after = open_orders(&ctx.client).await.unwrap_or_default();
    let none_left = [first, second]
        .iter()
        .all(|id| after.get(id).is_none_or(|(s, _)| !is_working(s)));
    step.note(format!("nothing left working from this step: {none_left}"));
    step.finish(first_seen.is_some() && second_state.is_some() && none_left)
}

async fn step_g(ctx: &Ctx) -> Step {
    let mut step = Step::new("g. news providers and 3 headlines for QQQ");
    let providers = match ctx.client.news_providers().await {
        Ok(p) => p,
        Err(e) => {
            step.note(format!("news_providers failed: {e}"));
            return step.finish(false);
        }
    };
    for p in &providers {
        step.note(format!("provider {} - {}", p.code, p.name));
    }
    if providers.is_empty() {
        step.note("no news providers on this account");
        return step.finish(false);
    }
    let conid = match ctx.client.contract_details(&stock("QQQ")).await {
        Ok(d) if !d.is_empty() => d[0].contract.contract_id,
        Ok(_) => {
            step.note("QQQ contract details empty");
            return step.finish(false);
        }
        Err(e) => {
            step.note(format!("contract_details failed: {e}"));
            return step.finish(false);
        }
    };
    step.note(format!("QQQ conid {conid}"));
    let codes: Vec<&str> = providers.iter().map(|p| p.code.as_str()).collect();
    let end = OffsetDateTime::now_utc();
    let start = end - time::Duration::days(30);
    let mut sub = match ctx
        .client
        .historical_news(conid, &codes, start, end, 3)
        .await
    {
        Ok(s) => s,
        Err(e) => {
            step.note(format!("historical_news failed: {e}"));
            return step.finish(false);
        }
    };
    let mut count = 0;
    let deadline = Instant::now() + Duration::from_secs(20);
    while let Some(item) = next_until!(sub, deadline) {
        match item {
            Ok(SubscriptionItem::Data(a)) => {
                count += 1;
                step.note(format!("{} [{}] {}", a.time, a.provider_code, a.headline));
                if count == 3 {
                    break;
                }
            }
            Ok(SubscriptionItem::Notice(n)) => step.note(format!("broker notice: {n}")),
            Err(e) => {
                step.note(format!("broker error: {e}"));
                break;
            }
        }
    }
    step.note(format!("headlines received: {count}"));
    step.finish(count == 3)
}

async fn step_h(ctx: &Ctx) -> Step {
    let mut step = Step::new("h. restart the Gateway container; the client reconnects by itself");
    let mut notices = match ctx.client.notice_stream() {
        Ok(n) => Some(n),
        Err(e) => {
            step.note(format!("notice_stream unavailable: {e}"));
            None
        }
    };
    step.note(format!(
        "before: is_connected={}",
        ctx.client.is_connected()
    ));
    let t0 = Instant::now();
    let out = tokio::process::Command::new("docker")
        .args(["restart", CONTAINER])
        .output()
        .await;
    match out {
        Ok(o) if o.status.success() => step.note(format!(
            "docker restart {CONTAINER}: ok after {:.0?}",
            t0.elapsed()
        )),
        Ok(o) => {
            step.note(format!(
                "docker restart failed: {}",
                String::from_utf8_lossy(&o.stderr).trim()
            ));
            return step.finish(false);
        }
        Err(e) => {
            step.note(format!("could not run docker: {e}"));
            return step.finish(false);
        }
    }

    // Watch the connection state and the notice stream until the client is
    // back, without creating a new client.
    let deadline = t0 + RECONNECT_TIMEOUT;
    let mut seen_down = false;
    let mut reconnect_notice = false;
    let mut last = ctx.client.is_connected();
    let mut back_at: Option<Instant> = None;
    while Instant::now() < deadline {
        match notices.as_mut() {
            Some(n) => match timeout(Duration::from_secs(2), n.next()).await {
                Ok(Some(notice)) => {
                    if notice.code == TRANSPORT_RECONNECT_CODE {
                        reconnect_notice = true;
                    }
                    step.note(format!("t+{:.0?} notice: {notice}", t0.elapsed()));
                }
                Ok(None) => {
                    step.note("notice stream ended");
                    notices = None;
                }
                Err(_) => {}
            },
            None => tokio::time::sleep(Duration::from_secs(2)).await,
        }
        let now = ctx.client.is_connected();
        if now != last {
            step.note(format!(
                "t+{:.0?} is_connected {last} -> {now}",
                t0.elapsed()
            ));
            last = now;
        }
        if !now {
            seen_down = true;
        }
        if (seen_down || reconnect_notice) && now {
            // Back up. Give the reconnect notice a few seconds to arrive.
            let at = *back_at.get_or_insert_with(Instant::now);
            if reconnect_notice || at.elapsed() > Duration::from_secs(10) {
                break;
            }
        }
    }
    let waited = timeout(
        deadline.saturating_duration_since(Instant::now()),
        ctx.client.wait_connected(),
    )
    .await;
    match waited {
        Ok(Ok(())) => step.note(format!("t+{:.0?} wait_connected: connected", t0.elapsed())),
        Ok(Err(e)) => {
            step.note(format!("wait_connected gave up: {e}"));
            return step.finish(false);
        }
        Err(_) => {
            step.note(format!("not reconnected within {RECONNECT_TIMEOUT:?}"));
            return step.finish(false);
        }
    }
    let accounts_ok = match ctx.client.managed_accounts().await {
        Ok(a) => {
            let ok = !a.is_empty() && a.iter().all(|x| x.starts_with("DU"));
            step.note(format!(
                "same client, after reconnect: accounts {:?} all DU: {ok}",
                a.iter().map(|x| mask(x)).collect::<Vec<_>>()
            ));
            ok
        }
        Err(e) => {
            step.note(format!("managed_accounts after reconnect failed: {e}"));
            false
        }
    };
    match ctx.client.server_time().await {
        Ok(t) => step.note(format!("server time after reconnect: {t}")),
        Err(e) => step.note(format!("server_time after reconnect failed: {e}")),
    }
    step.note(format!(
        "server version after reconnect: {}",
        ctx.client.server_version()
    ));
    step.note(format!("saw the drop: {seen_down}; reconnect notice (code {TRANSPORT_RECONNECT_CODE}): {reconnect_notice}"));
    step.finish((seen_down || reconnect_notice) && accounts_ok)
}

// ---------------------------------------------------------------- main

fn summary(steps: &[Step]) {
    println!("\n=== SUMMARY");
    for s in steps {
        println!("  {:<4} {}", if s.pass { "PASS" } else { "FAIL" }, s.name);
    }
}

async fn guarded<F: std::future::Future<Output = Step>>(name: &'static str, fut: F) -> Step {
    match timeout(STEP_TIMEOUT, fut).await {
        Ok(step) => step,
        Err(_) => {
            let mut step = Step::new(name);
            step.note(format!("timed out after {STEP_TIMEOUT:?}"));
            step.finish(false)
        }
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    println!(
        "P1 library test: ibapi 5.8.0 against IB Gateway paper at {ADDRESS}, client id {CLIENT_ID}"
    );
    println!("started {}", OffsetDateTime::now_utc());
    let orders_only = std::env::args().any(|a| a == "--orders-only");
    if orders_only {
        println!("--orders-only: steps a, d, e, f and cleanup; no restart");
    }

    let client = match timeout(
        Duration::from_secs(30),
        Client::builder()
            .address(ADDRESS)
            .client_id(CLIENT_ID)
            .reconnect_forever()
            .connect(),
    )
    .await
    {
        Ok(Ok(c)) => c,
        Ok(Err(e)) => {
            println!("\nFAIL a. connect: {e}");
            return ExitCode::FAILURE;
        }
        Err(_) => {
            println!("\nFAIL a. connect: no answer from {ADDRESS} within 30s");
            return ExitCode::FAILURE;
        }
    };

    let (a, account) = step_a(&client).await;
    let mut steps = vec![a];
    let Some(account) = account else {
        summary(&steps);
        return ExitCode::FAILURE;
    };
    let mut ctx = Ctx {
        client,
        account,
        tracked: Vec::new(),
    };

    if !orders_only {
        steps.push(guarded("b. net liquidation and cash", step_b(&ctx)).await);
        steps.push(guarded("c. 300 daily bars for QQQ", step_c(&ctx)).await);
    }
    steps.push(guarded("d. what-if market order", step_d(&mut ctx)).await);

    match last_close(&ctx.client, "QQQM").await {
        Ok((date, close)) => {
            println!("\nQQQM last daily close: {date} {close:.2}");
            steps.push(guarded("e. MOO with attached stop", step_e(&mut ctx, close)).await);
            steps.push(guarded("f. order reference resend", step_f(&mut ctx, close)).await);
        }
        Err(e) => {
            for name in ["e. MOO with attached stop", "f. order reference resend"] {
                let mut s = Step::new(name);
                s.note(format!("needs QQQM last close: {e}"));
                steps.push(s.finish(false));
            }
        }
    }
    if !orders_only {
        steps.push(guarded("g. news", step_g(&ctx)).await);
    }

    // Nothing of ours may be working across the restart.
    let clean_before_restart = cleanup(&ctx).await;
    let clean_ok = clean_before_restart.pass;
    steps.push(clean_before_restart);

    if orders_only {
        // No restart: the point is the session as it came up.
    } else if clean_ok {
        let h = match timeout(RECONNECT_TIMEOUT + STEP_TIMEOUT, step_h(&ctx)).await {
            Ok(s) => s,
            Err(_) => {
                let mut s = Step::new("h. restart and reconnect");
                s.note("timed out");
                s.finish(false)
            }
        };
        steps.push(h);
        steps.push(cleanup(&ctx).await);
    } else {
        let mut s = Step::new("h. restart and reconnect");
        s.note("skipped: orders from this run are still working");
        steps.push(s.finish(false));
    }

    summary(&steps);
    println!("finished {}", OffsetDateTime::now_utc());
    if steps.iter().all(|s| s.pass) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
