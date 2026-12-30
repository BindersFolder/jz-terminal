use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ibapi::orders::{ExecutionFilter, ExecutionSide, Order, OrderStatusKind, TimeInForce};
use ibapi::prelude::*;
use station_core::{Bar, Mode, Side, account_fits};
use tokio::sync::{mpsc, oneshot};
use tokio::time::{Instant, timeout, timeout_at};

#[cfg(test)]
mod exercise_scan;
mod history;
mod lines;
mod options;
pub use history::{
    BarSize, BarTime, OVER_365_DAYS, PROBE, Pair, Span, SpanUnit, TimedBar, days_refusal,
    history_refusal, span_refusal,
};
use lines::{Held, OnCompleted, OnOpenOrders, OnPositions, Read};
pub use options::{
    BrokerContract, ExecutionWithContract, OptionInfo, OptionOrderSpec, OrderWithContract,
    PositionWithContract, contract_of, exercise_code, option_contract,
};

#[derive(Debug, Clone)]
pub struct LinkConfig {
    pub address: String,
    pub client_id: i32,
    pub mode: Mode,
    pub env_paper_account: Option<String>,
    pub live_pin: Option<String>,
    pub request_timeout: Duration,
}

impl LinkConfig {
    pub fn from_env(env: &station_core::Env, mode: Mode) -> Self {
        let host = env.plain("IBKR_HOST").unwrap_or_else(|| "127.0.0.1".into());
        let port = port_of(mode);
        let client_id = env
            .plain("IBKR_CLIENT_ID")
            .and_then(|c| c.parse().ok())
            .unwrap_or(72);
        Self {
            address: format!("{host}:{port}"),
            client_id,
            mode,
            env_paper_account: env.plain("IBKR_PAPER_ACCOUNT"),
            live_pin: None,
            request_timeout: Duration::from_secs(30),
        }
    }
}

pub const fn port_of(mode: Mode) -> u16 {
    match mode {
        Mode::Paper => 4002,
        Mode::Live => 4001,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrokerError {
    NotConnected(String),
    AccountMismatch(String),
    Timeout(String),
    Broker(String),
    LinkClosed,
}

impl std::fmt::Display for BrokerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BrokerError::NotConnected(m) => write!(f, "not connected: {m}"),
            BrokerError::AccountMismatch(m) => write!(f, "account mismatch: {m}"),
            BrokerError::Timeout(m) => write!(f, "timed out: {m}"),
            BrokerError::Broker(m) => write!(f, "broker: {m}"),
            BrokerError::LinkClosed => write!(f, "broker link closed"),
        }
    }
}

impl std::error::Error for BrokerError {}

pub type BrokerResult<T> = Result<T, BrokerError>;

#[derive(Debug, Clone, PartialEq)]
pub struct BrokerPosition {
    pub symbol: String,
    pub shares: f64,
    pub average_cost: f64,
    pub sec_type: String,
    pub currency: String,
}

impl BrokerPosition {
    pub fn is_us_stock(&self) -> bool {
        self.sec_type == "STK" && self.currency == "USD"
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct OpenOrder {
    pub order_id: i32,
    pub parent_id: i32,
    pub order_ref: String,
    pub symbol: String,
    pub side: String,
    pub shares: f64,
    pub order_type: String,
    pub status: String,
    pub aux_price: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OpenLimit {
    pub order_id: i32,
    pub order_ref: String,
    pub status: String,
    pub limit_price: Option<f64>,
}

impl OpenLimit {
    pub fn is_working(&self) -> bool {
        matches!(
            self.status.as_str(),
            "ApiPending" | "PendingSubmit" | "PreSubmitted" | "Submitted" | "PendingCancel"
        )
    }
}

impl OpenOrder {
    pub fn is_working(&self) -> bool {
        matches!(
            self.status.as_str(),
            "ApiPending" | "PendingSubmit" | "PreSubmitted" | "Submitted" | "PendingCancel"
        )
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct BrokerExecution {
    pub exec_id: String,
    pub order_id: i32,
    pub order_ref: String,
    pub symbol: String,
    pub side: Side,
    pub shares: f64,
    pub price: f64,
    pub commission: Option<f64>,
    pub time: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MinuteBar {
    pub time: String,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Headline {
    pub time: String,
    pub unix: i64,
    pub provider: String,
    pub article_id: String,
    pub headline: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoryKind {
    Text,
    File,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Story {
    pub kind: StoryKind,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewsProvider {
    pub code: String,
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum OrderKind {
    MarketOnOpen,
    Limit(f64),
    ExtendedLimit(f64),
    Stop(f64),
}

#[derive(Debug, Clone, PartialEq)]
pub struct OrderSpec {
    pub symbol: String,
    pub side: Side,
    pub shares: u32,
    pub kind: OrderKind,
    pub order_ref: String,
    pub stop: Option<(f64, String)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Preview {
    pub status: String,
    pub commission: Option<f64>,
    pub initial_margin_change: Option<f64>,
    pub warning: String,
    pub reject_reason: String,
    pub notices: Vec<String>,
}

impl Preview {
    pub fn ok(&self) -> bool {
        self.reject_reason.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Placed {
    pub order_id: i32,
    pub stop_order_id: Option<i32>,
    pub status: String,
    pub detail: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct LinkStatus {
    pub connected: bool,
    pub account: Option<String>,
    pub last_problem: Option<String>,
    pub accounts: usize,
}

enum Request {
    Account(oneshot::Sender<BrokerResult<String>>),
    Positions(oneshot::Sender<BrokerResult<Vec<BrokerPosition>>>),
    OpenOrders(oneshot::Sender<BrokerResult<Vec<OpenOrder>>>),
    OpenLimits(oneshot::Sender<BrokerResult<Vec<OpenLimit>>>),
    Executions(oneshot::Sender<BrokerResult<Vec<BrokerExecution>>>),
    DailyBars(String, u32, oneshot::Sender<BrokerResult<Vec<Bar>>>),
    AdjustedBars(String, BarSpan, oneshot::Sender<BrokerResult<Vec<Bar>>>),
    MinuteBars(String, oneshot::Sender<BrokerResult<Vec<MinuteBar>>>),
    History(
        String,
        BarSize,
        Span,
        oneshot::Sender<BrokerResult<Vec<TimedBar>>>,
    ),
    News(
        String,
        Vec<String>,
        u8,
        u16,
        oneshot::Sender<BrokerResult<Vec<Headline>>>,
    ),
    NewsProviders(oneshot::Sender<BrokerResult<Vec<NewsProvider>>>),
    Scan(ScanAsk, oneshot::Sender<BrokerResult<Vec<ScanRow>>>),
    Preview(OrderSpec, oneshot::Sender<BrokerResult<Preview>>),
    Place(OrderSpec, oneshot::Sender<BrokerResult<Placed>>),
    Cancel(i32, oneshot::Sender<BrokerResult<String>>),
    Modify(Change, oneshot::Sender<BrokerResult<Placed>>),
    Completed(oneshot::Sender<BrokerResult<Vec<OpenOrder>>>),
    Search(String, oneshot::Sender<BrokerResult<Vec<SymbolMatch>>>),
    Details(
        String,
        String,
        oneshot::Sender<BrokerResult<Vec<ContractInfo>>>,
    ),
    Quote(String, oneshot::Sender<BrokerResult<Quote>>),
    PositionsFull(oneshot::Sender<BrokerResult<Vec<PositionWithContract>>>),
    OpenOrdersFull(oneshot::Sender<BrokerResult<Vec<OrderWithContract>>>),
    CompletedFull(oneshot::Sender<BrokerResult<Vec<OrderWithContract>>>),
    ExecutionsFull(oneshot::Sender<BrokerResult<Vec<ExecutionWithContract>>>),
    OptionDetails(
        Box<Contract>,
        oneshot::Sender<BrokerResult<Vec<OptionInfo>>>,
    ),
    OptionQuote(i32, oneshot::Sender<BrokerResult<Quote>>),
    OptionPreview(OptionOrderSpec, oneshot::Sender<BrokerResult<Preview>>),
    OptionPlace(OptionOrderSpec, oneshot::Sender<BrokerResult<Placed>>),
    Reset,
    NewsArticle(String, String, oneshot::Sender<BrokerResult<Story>>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub order_id: i32,
    pub parent_id: i32,
    pub spec: OrderSpec,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Line {
    Positions,
    OpenOrders,
    Completed,
}

impl Line {
    fn what(self) -> &'static str {
        match self {
            Line::Positions => "positions",
            Line::OpenOrders => "open orders",
            Line::Completed => "completed orders",
        }
    }
}

#[derive(Default)]
struct ReadLines {
    positions: tokio::sync::Mutex<()>,
    open_orders: tokio::sync::Mutex<()>,
    completed: tokio::sync::Mutex<()>,
    states: lines::States,
}

impl ReadLines {
    async fn one<T>(
        &self,
        line: Option<Line>,
        t: Duration,
        read: impl std::future::Future<Output = BrokerResult<T>>,
    ) -> BrokerResult<T> {
        match line {
            Some(Line::OpenOrders) => one_open_read(&self.open_orders, t, read).await,
            Some(l @ Line::Positions) => one_read(&self.positions, t, l.what(), read).await,
            Some(l @ Line::Completed) => one_read(&self.completed, t, l.what(), read).await,
            None => Err(BrokerError::Broker("a shared read without its line".into())),
        }
    }
}

impl Request {
    fn line(&self) -> Option<Line> {
        match self {
            Request::Positions(_) | Request::PositionsFull(_) => Some(Line::Positions),
            Request::OpenOrders(_) | Request::OpenLimits(_) | Request::OpenOrdersFull(_) => {
                Some(Line::OpenOrders)
            }
            Request::Completed(_) | Request::CompletedFull(_) => Some(Line::Completed),
            Request::Account(_)
            | Request::Executions(_)
            | Request::ExecutionsFull(_)
            | Request::DailyBars(..)
            | Request::AdjustedBars(..)
            | Request::MinuteBars(..)
            | Request::History(..)
            | Request::News(..)
            | Request::NewsProviders(_)
            | Request::Scan(..)
            | Request::Search(..)
            | Request::Details(..)
            | Request::Quote(..)
            | Request::OptionDetails(..)
            | Request::OptionQuote(..)
            | Request::Preview(..)
            | Request::Place(..)
            | Request::Cancel(..)
            | Request::Modify(..)
            | Request::OptionPreview(..)
            | Request::OptionPlace(..)
            | Request::NewsArticle(..)
            | Request::Reset => None,
        }
    }

    fn is_order_call(&self) -> bool {
        match self {
            Request::Preview(..)
            | Request::Place(..)
            | Request::Cancel(..)
            | Request::Modify(..)
            | Request::OptionPreview(..)
            | Request::OptionPlace(..) => true,
            Request::Account(_)
            | Request::Positions(_)
            | Request::OpenOrders(_)
            | Request::OpenLimits(_)
            | Request::Executions(_)
            | Request::DailyBars(..)
            | Request::AdjustedBars(..)
            | Request::MinuteBars(..)
            | Request::History(..)
            | Request::News(..)
            | Request::NewsProviders(_)
            | Request::Scan(..)
            | Request::Completed(_)
            | Request::Search(..)
            | Request::Details(..)
            | Request::Quote(..)
            | Request::PositionsFull(_)
            | Request::OpenOrdersFull(_)
            | Request::CompletedFull(_)
            | Request::ExecutionsFull(_)
            | Request::OptionDetails(..)
            | Request::OptionQuote(..)
            | Request::NewsArticle(..)
            | Request::Reset => false,
        }
    }

    fn refuse(self, e: BrokerError) {
        match self {
            Request::Account(r) | Request::Cancel(_, r) => drop(r.send(Err(e))),
            Request::Positions(r) => drop(r.send(Err(e))),
            Request::OpenOrders(r) => drop(r.send(Err(e))),
            Request::OpenLimits(r) => drop(r.send(Err(e))),
            Request::Executions(r) => drop(r.send(Err(e))),
            Request::DailyBars(_, _, r) | Request::AdjustedBars(_, _, r) => drop(r.send(Err(e))),
            Request::MinuteBars(_, r) => drop(r.send(Err(e))),
            Request::History(_, _, _, r) => drop(r.send(Err(e))),
            Request::News(_, _, _, _, r) => drop(r.send(Err(e))),
            Request::NewsProviders(r) => drop(r.send(Err(e))),
            Request::Scan(_, r) => drop(r.send(Err(e))),
            Request::Preview(_, r) => drop(r.send(Err(e))),
            Request::Place(_, r) | Request::Modify(_, r) => drop(r.send(Err(e))),
            Request::Completed(r) => drop(r.send(Err(e))),
            Request::Search(_, r) => drop(r.send(Err(e))),
            Request::Details(_, _, r) => drop(r.send(Err(e))),
            Request::Quote(_, r) => drop(r.send(Err(e))),
            Request::PositionsFull(r) => drop(r.send(Err(e))),
            Request::OpenOrdersFull(r) | Request::CompletedFull(r) => drop(r.send(Err(e))),
            Request::ExecutionsFull(r) => drop(r.send(Err(e))),
            Request::OptionDetails(_, r) => drop(r.send(Err(e))),
            Request::OptionQuote(_, r) => drop(r.send(Err(e))),
            Request::OptionPreview(_, r) => drop(r.send(Err(e))),
            Request::OptionPlace(_, r) => drop(r.send(Err(e))),
            Request::Reset => {}
            Request::NewsArticle(_, _, r) => drop(r.send(Err(e))),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SymbolMatch {
    pub symbol: String,
    pub sec_type: String,
    pub primary_exchange: String,
    pub currency: String,
    pub description: String,
    pub derivatives: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ContractInfo {
    pub symbol: String,
    pub sec_type: String,
    pub stock_type: String,
    pub long_name: String,
    pub primary_exchange: String,
    pub currency: String,
    pub category: String,
    pub order_types: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Quote {
    pub last: Option<f64>,
    pub bid: Option<f64>,
    pub ask: Option<f64>,
    pub close: Option<f64>,
    pub last_time: Option<i64>,
    pub data_type: Option<String>,
    pub notices: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BarSpan {
    Days(u32),
    Years(u32),
}

impl BarSpan {
    fn duration(self) -> ibapi::market_data::historical::Duration {
        match self {
            BarSpan::Days(d) => (d as i32).days(),
            BarSpan::Years(y) => (y as i32).years(),
        }
    }
}

#[derive(Clone)]
pub struct Broker {
    tx: mpsc::Sender<Request>,
    status: Arc<Mutex<LinkStatus>>,
}

pub struct OrderDesk {
    tx: mpsc::Sender<Request>,
}

async fn ask<T>(
    tx: &mpsc::Sender<Request>,
    make: impl FnOnce(oneshot::Sender<BrokerResult<T>>) -> Request,
) -> BrokerResult<T> {
    let (reply, rx) = oneshot::channel();
    tx.send(make(reply))
        .await
        .map_err(|_| BrokerError::LinkClosed)?;
    rx.await.map_err(|_| BrokerError::LinkClosed)?
}

impl Broker {
    pub fn reset(&self) {
        let _ = self.tx.try_send(Request::Reset);
    }

    pub fn status(&self) -> LinkStatus {
        self.status.lock().map(|s| s.clone()).unwrap_or_default()
    }
    pub async fn account(&self) -> BrokerResult<String> {
        ask(&self.tx, Request::Account).await
    }
    pub async fn positions(&self) -> BrokerResult<Vec<BrokerPosition>> {
        ask(&self.tx, Request::Positions).await
    }
    pub async fn open_orders(&self) -> BrokerResult<Vec<OpenOrder>> {
        ask(&self.tx, Request::OpenOrders).await
    }
    pub async fn open_order_limits(&self) -> BrokerResult<Vec<OpenLimit>> {
        ask(&self.tx, Request::OpenLimits).await
    }
    pub async fn executions(&self) -> BrokerResult<Vec<BrokerExecution>> {
        ask(&self.tx, Request::Executions).await
    }
    pub async fn completed_orders(&self) -> BrokerResult<Vec<OpenOrder>> {
        ask(&self.tx, Request::Completed).await
    }
    pub async fn daily_bars(&self, symbol: &str, days: u32) -> BrokerResult<Vec<Bar>> {
        ask(&self.tx, |r| {
            Request::DailyBars(symbol.to_string(), days, r)
        })
        .await
    }
    pub async fn adjusted_daily_bars(&self, symbol: &str, span: BarSpan) -> BrokerResult<Vec<Bar>> {
        ask(&self.tx, |r| {
            Request::AdjustedBars(symbol.to_string(), span, r)
        })
        .await
    }
    pub async fn minute_bars(&self, symbol: &str) -> BrokerResult<Vec<MinuteBar>> {
        ask(&self.tx, |r| Request::MinuteBars(symbol.to_string(), r)).await
    }
    pub async fn history_bars(
        &self,
        symbol: &str,
        size: BarSize,
        span: Span,
    ) -> BrokerResult<Vec<TimedBar>> {
        ask(&self.tx, |r| {
            Request::History(symbol.to_string(), size, span, r)
        })
        .await
    }
    pub async fn news(
        &self,
        symbol: &str,
        providers: &[String],
        count: u8,
        days: u16,
    ) -> BrokerResult<Vec<Headline>> {
        ask(&self.tx, |r| {
            Request::News(symbol.to_string(), providers.to_vec(), count, days, r)
        })
        .await
    }
    pub async fn news_providers(&self) -> BrokerResult<Vec<NewsProvider>> {
        ask(&self.tx, Request::NewsProviders).await
    }
    pub async fn news_article(&self, provider: &str, article_id: &str) -> BrokerResult<Story> {
        ask(&self.tx, |r| {
            Request::NewsArticle(provider.to_string(), article_id.to_string(), r)
        })
        .await
    }

    pub async fn scan(&self, a: ScanAsk) -> BrokerResult<Vec<ScanRow>> {
        ask(&self.tx, |r| Request::Scan(a, r)).await
    }
    pub async fn search(&self, pattern: &str) -> BrokerResult<Vec<SymbolMatch>> {
        ask(&self.tx, |r| Request::Search(pattern.to_string(), r)).await
    }
    pub async fn details(&self, symbol: &str, sec_type: &str) -> BrokerResult<Vec<ContractInfo>> {
        ask(&self.tx, |r| {
            Request::Details(symbol.to_string(), sec_type.to_string(), r)
        })
        .await
    }
    pub async fn quote(&self, symbol: &str) -> BrokerResult<Quote> {
        ask(&self.tx, |r| Request::Quote(symbol.to_string(), r)).await
    }

    pub async fn positions_with_contracts(&self) -> BrokerResult<Vec<PositionWithContract>> {
        ask(&self.tx, Request::PositionsFull).await
    }
    pub async fn open_orders_with_contracts(&self) -> BrokerResult<Vec<OrderWithContract>> {
        ask(&self.tx, Request::OpenOrdersFull).await
    }
    pub async fn completed_orders_with_contracts(&self) -> BrokerResult<Vec<OrderWithContract>> {
        ask(&self.tx, Request::CompletedFull).await
    }
    pub async fn executions_with_contracts(&self) -> BrokerResult<Vec<ExecutionWithContract>> {
        ask(&self.tx, Request::ExecutionsFull).await
    }
    pub async fn option_details(
        &self,
        underlying: &str,
        expiry: &str,
        strike: f64,
        right: &str,
    ) -> BrokerResult<Vec<OptionInfo>> {
        let ask_for =
            option_contract(underlying, expiry, strike, right).map_err(BrokerError::Broker)?;
        ask(&self.tx, |r| Request::OptionDetails(Box::new(ask_for), r)).await
    }
    pub async fn option_quote(&self, con_id: i32) -> BrokerResult<Quote> {
        if con_id <= 0 {
            return Err(BrokerError::Broker(format!(
                "con id {con_id} is not a contract"
            )));
        }
        ask(&self.tx, |r| Request::OptionQuote(con_id, r)).await
    }
}

impl OrderDesk {
    pub async fn preview_order(&self, spec: &OrderSpec) -> BrokerResult<Preview> {
        ask(&self.tx, |r| Request::Preview(spec.clone(), r)).await
    }
    pub async fn place_order(&self, spec: &OrderSpec) -> BrokerResult<Placed> {
        ask(&self.tx, |r| Request::Place(spec.clone(), r)).await
    }
    pub async fn cancel_order(&self, order_id: i32) -> BrokerResult<String> {
        ask(&self.tx, |r| Request::Cancel(order_id, r)).await
    }
    pub async fn modify_order(&self, change: &Change) -> BrokerResult<Placed> {
        ask(&self.tx, |r| Request::Modify(change.clone(), r)).await
    }
}

pub fn spawn_link(cfg: LinkConfig) -> (Broker, OrderDesk) {
    let (tx, rx) = mpsc::channel(64);
    let status = Arc::new(Mutex::new(LinkStatus::default()));
    tokio::spawn(run(cfg, rx, status.clone()));
    (
        Broker {
            tx: tx.clone(),
            status,
        },
        OrderDesk { tx },
    )
}

const RETRY: Duration = Duration::from_secs(15);

struct InFlight(Arc<AtomicUsize>);

impl InFlight {
    fn new(n: &Arc<AtomicUsize>) -> Self {
        n.fetch_add(1, SeqCst);
        Self(n.clone())
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        self.0.fetch_sub(1, SeqCst);
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Before {
    Serve,
    Fresh(Line),
    Refuse(Line),
}

fn before_serving(req: &Request, lines: &ReadLines, orders_in_flight: usize) -> Before {
    match req.line() {
        Some(line) if lines.poisoned(line) => {
            if orders_in_flight == 0 {
                Before::Fresh(line)
            } else {
                Before::Refuse(line)
            }
        }
        _ => Before::Serve,
    }
}

async fn shut(client: &mut Option<Arc<Client>>) {
    if let Some(old) = client.take() {
        let _ = timeout(Duration::from_secs(10), old.disconnect()).await;
    }
}

async fn run(cfg: LinkConfig, mut rx: mpsc::Receiver<Request>, status: Arc<Mutex<LinkStatus>>) {
    let cfg = Arc::new(cfg);
    let mut client: Option<Arc<Client>> = None;
    let mut lines = Arc::new(ReadLines::default());
    let mut orders = Arc::new(AtomicUsize::new(0));
    let mut waiting: Option<Request> = None;
    let mut retry_at = Instant::now();
    loop {
        if client.is_none() && Instant::now() >= retry_at {
            let attempt = timeout(
                Duration::from_secs(20),
                Client::builder()
                    .address(&cfg.address)
                    .client_id(cfg.client_id)
                    .reconnect_forever()
                    .connect(),
            )
            .await;
            match attempt {
                Ok(Ok(c)) => {
                    client = Some(Arc::new(c));
                    lines = Arc::new(ReadLines::default());
                    orders = Arc::new(AtomicUsize::new(0));
                    set(&status, |s| {
                        s.connected = true;
                        s.last_problem = None;
                    });
                }
                Ok(Err(e)) => {
                    let msg = format!("connect to {} failed: {e}", cfg.address);
                    set(&status, |s| {
                        s.connected = false;
                        s.last_problem = Some(msg);
                    });
                    retry_at = Instant::now() + RETRY;
                }
                Err(_) => {
                    let msg = format!("no answer from {} in 20 s", cfg.address);
                    set(&status, |s| {
                        s.connected = false;
                        s.last_problem = Some(msg);
                    });
                    retry_at = Instant::now() + RETRY;
                }
            }
        }
        let req = if let Some(r) = waiting.take() {
            r
        } else if client.is_none() {
            match timeout_at(retry_at, rx.recv()).await {
                Ok(Some(r)) => r,
                Ok(None) => return,
                Err(_) => continue,
            }
        } else {
            match rx.recv().await {
                Some(r) => r,
                None => return,
            }
        };
        if let Request::Reset = req {
            shut(&mut client).await;
            set(&status, |s| {
                s.connected = false;
                s.last_problem = Some("reset by the watchdog; connecting afresh".into());
            });
            retry_at = Instant::now();
            continue;
        }
        if client.is_some() {
            match before_serving(&req, &lines, orders.load(SeqCst)) {
                Before::Serve => {}
                Before::Refuse(line) => {
                    req.refuse(BrokerError::Broker(format!(
                        "{}: an earlier read's answer may still come on this connection; a fresh one waits until no order call is in flight",
                        line.what()
                    )));
                    continue;
                }
                Before::Fresh(line) => {
                    shut(&mut client).await;
                    set(&status, |s| {
                        s.connected = false;
                        s.last_problem =
                            Some(format!("a cut read of {}; connecting afresh", line.what()));
                    });
                    retry_at = Instant::now();
                    waiting = Some(req);
                    continue;
                }
            }
        }
        match &client {
            None => req.refuse(BrokerError::NotConnected(
                status
                    .lock()
                    .ok()
                    .and_then(|s| s.last_problem.clone())
                    .unwrap_or_default(),
            )),
            Some(c) => {
                let flight = req.is_order_call().then(|| InFlight::new(&orders));
                let (c, cfg, status, lines) =
                    (c.clone(), cfg.clone(), status.clone(), lines.clone());
                tokio::spawn(async move {
                    let _flight = flight;
                    serve(&c, &cfg, &status, &lines, req).await
                });
            }
        }
    }
}

fn set(status: &Arc<Mutex<LinkStatus>>, f: impl FnOnce(&mut LinkStatus)) {
    if let Ok(mut s) = status.lock() {
        f(&mut s);
    }
}

async fn verified_account(
    c: &Client,
    cfg: &LinkConfig,
    status: &Arc<Mutex<LinkStatus>>,
) -> BrokerResult<String> {
    if !c.is_connected() {
        set(status, |s| s.connected = false);
        return Err(BrokerError::NotConnected("reconnecting".into()));
    }
    let accounts = timeout(cfg.request_timeout, c.managed_accounts())
        .await
        .map_err(|_| BrokerError::Timeout("managed accounts".into()))?
        .map_err(|e| BrokerError::Broker(format!("managed accounts: {e}")))?;
    if accounts.is_empty() {
        return Err(BrokerError::AccountMismatch(
            "the Gateway reports no account".into(),
        ));
    }
    for a in &accounts {
        if let Err(why) = account_fits(
            cfg.mode,
            a,
            cfg.env_paper_account.as_deref(),
            cfg.live_pin.as_deref(),
        ) {
            set(status, |s| {
                s.account = None;
                s.last_problem = Some(why.clone());
            });
            return Err(BrokerError::AccountMismatch(why));
        }
    }
    let account = accounts[0].clone();
    set(status, |s| {
        s.connected = true;
        s.account = Some(station_core::live::mask(&account));
        s.last_problem = None;
        s.accounts = accounts.len();
    });
    Ok(account)
}

async fn serve(
    c: &Client,
    cfg: &LinkConfig,
    status: &Arc<Mutex<LinkStatus>>,
    lines: &ReadLines,
    req: Request,
) {
    let account = match verified_account(c, cfg, status).await {
        Ok(a) => a,
        Err(e) => return req.refuse(e),
    };
    let t = cfg.request_timeout;
    let line = req.line();
    match req {
        Request::Account(r) => drop(r.send(Ok(account))),
        Request::Positions(r) => {
            drop(r.send(lines.read(line, t, |h| positions(h, c, &account)).await))
        }
        Request::OpenOrders(r) => drop(r.send(lines.read(line, t, |h| open_orders(h, c)).await)),
        Request::OpenLimits(r) => drop(r.send(lines.read(line, t, |h| open_limits(h, c)).await)),
        Request::Executions(r) => drop(r.send(executions(c, t).await)),
        Request::DailyBars(s, d, r) => drop(
            r.send(
                daily_bars(
                    c,
                    &s,
                    (d as i32).days(),
                    HistoricalWhatToShow::Trades,
                    t * 4,
                )
                .await,
            ),
        ),
        Request::AdjustedBars(s, span, r) => drop(
            r.send(
                daily_bars(
                    c,
                    &s,
                    span.duration(),
                    HistoricalWhatToShow::AdjustedLast,
                    t * 4,
                )
                .await,
            ),
        ),
        Request::MinuteBars(s, r) => drop(r.send(minute_bars(c, &s, t * 4).await)),
        Request::History(s, size, span, r) => {
            drop(r.send(history::history_bars(c, &s, size, span, t * 4).await))
        }
        Request::News(s, codes, n, days, r) => drop(r.send(news(c, &s, &codes, n, days, t).await)),
        Request::NewsProviders(r) => drop(r.send(news_providers(c, t).await)),
        Request::Scan(a, r) => drop(r.send(scan(c, a, t).await)),
        Request::Preview(spec, r) => drop(r.send(preview(c, &account, &spec, t).await)),
        Request::Place(spec, r) => drop(r.send(place(c, &account, &spec, t).await)),
        Request::Cancel(id, r) => drop(r.send(cancel(c, id, t).await)),
        Request::Modify(ch, r) => drop(r.send(modify(c, &account, &ch, t).await)),
        Request::Completed(r) => {
            drop(r.send(lines.read(line, t, |h| completed_orders(h, c)).await))
        }
        Request::Search(p, r) => drop(r.send(search(c, &p, t).await)),
        Request::Details(sym, ty, r) => drop(r.send(details(c, &sym, &ty, t).await)),
        Request::Quote(sym, r) => drop(r.send(snapshot(c, &stock(&sym), "quote", true, t).await)),
        Request::PositionsFull(r) => drop(
            r.send(
                lines
                    .read(line, t, |h| options::positions_full(h, c, &account))
                    .await,
            ),
        ),
        Request::OpenOrdersFull(r) => drop(
            r.send(
                lines
                    .read(line, t, |h| options::open_orders_full(h, c))
                    .await,
            ),
        ),
        Request::CompletedFull(r) => drop(
            r.send(
                lines
                    .read(line, t, |h| options::completed_orders_full(h, c))
                    .await,
            ),
        ),
        Request::ExecutionsFull(r) => drop(r.send(options::executions_full(c, t).await)),
        Request::OptionDetails(k, r) => drop(r.send(options::option_details(c, &k, t).await)),
        Request::OptionQuote(id, r) => {
            drop(r.send(snapshot(c, &options::by_con_id(id), "option quote", false, t).await))
        }
        Request::OptionPreview(spec, r) => {
            drop(r.send(options::preview_option(c, &account, &spec, t).await))
        }
        Request::OptionPlace(spec, r) => {
            drop(r.send(options::place_option(c, &account, &spec, t).await))
        }
        Request::Reset => {}
        Request::NewsArticle(p, id, r) => drop(r.send(news_article(c, &p, &id, t).await)),
    }
}

fn sec_type_code(t: &ibapi::contracts::SecurityType) -> String {
    use ibapi::contracts::SecurityType as S;
    match t {
        S::Stock => "STK",
        S::Option => "OPT",
        S::Future => "FUT",
        S::ContinuousFuture => "CONTFUT",
        S::Index => "IND",
        S::FuturesOption => "FOP",
        S::ForexPair => "CASH",
        S::Spread => "BAG",
        S::Warrant => "WAR",
        S::Bond => "BOND",
        S::Commodity => "CMDTY",
        S::News => "NEWS",
        S::MutualFund => "FUND",
        S::Crypto => "CRYPTO",
        _ => "OTHER",
    }
    .to_string()
}

async fn search(c: &Client, pattern: &str, t: Duration) -> BrokerResult<Vec<SymbolMatch>> {
    let found = timeout(t, c.matching_symbols(pattern))
        .await
        .map_err(|_| BrokerError::Timeout("symbol search".into()))?
        .map_err(|e| berr("symbol search", e))?;
    Ok(found
        .into_iter()
        .map(|d| SymbolMatch {
            symbol: d.contract.symbol.to_string(),
            sec_type: sec_type_code(&d.contract.security_type),
            primary_exchange: d.contract.primary_exchange.to_string(),
            currency: d.contract.currency.to_string(),
            description: d.contract.description.clone(),
            derivatives: d.derivative_security_types,
        })
        .collect())
}

async fn details(
    c: &Client,
    symbol: &str,
    sec_type: &str,
    t: Duration,
) -> BrokerResult<Vec<ContractInfo>> {
    let contract = match sec_type {
        "" | "STK" => stock(symbol),
        "IND" => Contract::index(symbol),
        other => {
            return Err(BrokerError::Broker(format!(
                "details for {other} contracts are not read yet"
            )));
        }
    };
    let found = timeout(t, c.contract_details(&contract))
        .await
        .map_err(|_| BrokerError::Timeout("contract details".into()))?
        .map_err(|e| berr("contract details", e))?;
    Ok(found
        .into_iter()
        .map(|d| ContractInfo {
            symbol: d.contract.symbol.to_string(),
            sec_type: sec_type_code(&d.contract.security_type),
            stock_type: d.stock_type.clone(),
            long_name: d.long_name.clone(),
            primary_exchange: d.contract.primary_exchange.to_string(),
            currency: d.contract.currency.to_string(),
            category: d.category.clone(),
            order_types: d.order_types.clone(),
        })
        .collect())
}

/// One price snapshot; `what` names it in an error. Only with `last_time` is the time of the last
/// trade read.
async fn snapshot(
    c: &Client,
    contract: &Contract,
    what: &str,
    last_time: bool,
    t: Duration,
) -> BrokerResult<Quote> {
    use ibapi::market_data::MarketDataType as Mdt;
    use ibapi::market_data::realtime::TickTypes;
    let _ = timeout(t, c.switch_market_data_type(Mdt::DelayedFrozen)).await;
    let mut sub = timeout(t, c.market_data(contract).snapshot().subscribe())
        .await
        .map_err(|_| BrokerError::Timeout(what.into()))?
        .map_err(|e| berr(what, e))?;
    let mut q = Quote::default();
    let deadline = Instant::now() + t;
    loop {
        match timeout_at(deadline, sub.next()).await {
            Err(_) => {
                q.notices.push("the snapshot did not finish in time".into());
                break;
            }
            Ok(None) => break,
            Ok(Some(Ok(SubscriptionItem::Data(tick)))) => match tick {
                TickTypes::SnapshotEnd => break,
                TickTypes::MarketDataType(m) => {
                    q.data_type = Some(
                        match m {
                            Mdt::Realtime => "live",
                            Mdt::Frozen => "frozen (the last live values; the market is closed)",
                            Mdt::Delayed => "delayed (15 to 20 minutes)",
                            Mdt::DelayedFrozen => {
                                "delayed frozen (the last delayed values; the market is closed)"
                            }
                            _ => "unknown",
                        }
                        .to_string(),
                    )
                }
                TickTypes::Price(p) => apply_price(&mut q, p.tick_type, p.price),
                TickTypes::PriceSize(p) => apply_price(&mut q, p.price_tick_type, p.price),
                TickTypes::String(t) if last_time => {
                    use ibapi::contracts::tick_types::TickType as T;
                    if matches!(t.tick_type, T::LastTimestamp | T::DelayedLastTimestamp) {
                        q.last_time = t.value.trim().parse().ok();
                    }
                }
                _ => {}
            },
            Ok(Some(Ok(SubscriptionItem::Notice(n)))) => q.notices.push(n.to_string()),
            Ok(Some(Err(e))) => {
                q.notices.push(format!("{e}"));
                break;
            }
        }
    }
    Ok(q)
}

fn apply_price(q: &mut Quote, tick: ibapi::contracts::tick_types::TickType, price: f64) {
    use ibapi::contracts::tick_types::TickType as T;
    if !price.is_finite() || price <= 0.0 {
        return;
    }
    match tick {
        T::Last | T::DelayedLast => q.last = Some(price),
        T::Bid | T::DelayedBid => q.bid = Some(price),
        T::Ask | T::DelayedAsk => q.ask = Some(price),
        T::Close | T::DelayedClose => q.close = Some(price),
        _ => {}
    }
}

fn berr(what: &str, e: impl std::fmt::Display) -> BrokerError {
    BrokerError::Broker(format!("{what}: {e}"))
}

fn stock(symbol: &str) -> Contract {
    Contract::stock(symbol).build()
}

async fn positions(h: Held<OnPositions>, c: &Client, account: &str) -> Read<Vec<BrokerPosition>> {
    positions_held(&h, c, account, position_of).await
}

async fn positions_held<R>(
    h: &Held<OnPositions>,
    c: &Client,
    account: &str,
    row: impl Fn(&ibapi::accounts::Position) -> R,
) -> Read<Vec<R>> {
    let mut sub = match timeout_at(h.deadline(), c.positions()).await {
        Err(_) => {
            return Read::Cut(
                BrokerError::Timeout("positions: no answer in time".into()),
                None,
            );
        }
        Ok(Err(e)) => return Read::Cut(berr("positions", e), None),
        Ok(Ok(s)) => s,
    };
    match positions_to_end(&mut sub, account, h.left(), row).await {
        Ok(rows) => Read::Whole(rows),
        Err(e) => {
            let t = h.drain_time();
            let drain = async move { positions_to_end(&mut sub, "", t, |_| ()).await.is_ok() };
            Read::Cut(e, Some(Box::pin(drain)))
        }
    }
}

async fn orders_held<L: lines::Kind>(
    h: &Held<L>,
    what: &str,
    send: impl std::future::Future<
        Output = Result<ibapi::subscriptions::Subscription<Orders>, ibapi::Error>,
    >,
) -> Read<Vec<Orders>> {
    let mut sub = match timeout_at(h.deadline(), send).await {
        Err(_) => {
            return Read::Cut(
                BrokerError::Timeout(format!("{what}: no answer in time")),
                None,
            );
        }
        Ok(Err(e)) => return Read::Cut(berr(what, e), None),
        Ok(Ok(s)) => s,
    };
    match to_end(what, sub.collect_to_end_within(h.left())).await {
        Ok(items) => Read::Whole(items),
        Err(e) => {
            let t = h.drain_time();
            let drain = async move { sub.collect_to_end_within(t).await.is_ok() };
            Read::Cut(e, Some(Box::pin(drain)))
        }
    }
}

fn position_of(p: &ibapi::accounts::Position) -> BrokerPosition {
    BrokerPosition {
        symbol: p.contract.symbol.to_string(),
        shares: p.position,
        average_cost: p.average_cost,
        sec_type: sec_type_code(&p.contract.security_type),
        currency: p.contract.currency.to_string(),
    }
}

fn order_of(d: &ibapi::orders::OrderData) -> OpenOrder {
    OpenOrder {
        order_id: d.order_id,
        parent_id: d.order.parent_id,
        order_ref: d.order.order_ref.clone(),
        symbol: d.contract.symbol.to_string(),
        side: format!("{:?}", d.order.action).to_uppercase(),
        shares: d.order.total_quantity,
        order_type: d.order.order_type.clone(),
        status: format!("{:?}", d.order_state.status),
        aux_price: d.order.aux_price,
    }
}

fn execution_of(d: &ibapi::orders::ExecutionData) -> BrokerExecution {
    let e = &d.execution;
    BrokerExecution {
        exec_id: e.execution_id.clone(),
        order_id: e.order_id,
        order_ref: e.order_reference.clone(),
        symbol: d.contract.symbol.to_string(),
        side: match e.side {
            ExecutionSide::Bought => Side::Buy,
            _ => Side::Sell,
        },
        shares: e.shares,
        price: e.price,
        commission: None,
        time: e.time.clone(),
    }
}

type Frame<T> = Option<Result<SubscriptionItem<T>, ibapi::Error>>;

trait Frames<T> {
    fn next_frame(&mut self) -> impl std::future::Future<Output = Frame<T>> + Send;
}

impl Frames<PositionUpdate> for ibapi::subscriptions::Subscription<PositionUpdate> {
    async fn next_frame(&mut self) -> Frame<PositionUpdate> {
        self.next().await
    }
}

async fn positions_to_end<R>(
    sub: &mut impl Frames<PositionUpdate>,
    account: &str,
    t: Duration,
    row: impl Fn(&ibapi::accounts::Position) -> R,
) -> BrokerResult<Vec<R>> {
    let deadline = Instant::now() + t;
    let mut out = vec![];
    loop {
        match timeout_at(deadline, sub.next_frame()).await {
            Err(_) => return Err(BrokerError::Timeout("positions".into())),
            Ok(None) => return Err(BrokerError::Broker("positions: stream ended early".into())),
            Ok(Some(Ok(SubscriptionItem::Data(PositionUpdate::Position(p))))) => {
                if p.account == account {
                    out.push(row(&p));
                }
            }
            Ok(Some(Ok(SubscriptionItem::Data(PositionUpdate::PositionEnd)))) => break,
            Ok(Some(Ok(SubscriptionItem::Notice(n)))) if n.code == ibapi::SUBSCRIPTION_LAG_CODE => {
                return Err(BrokerError::Broker(format!(
                    "positions: frames were dropped ({n})"
                )));
            }
            Ok(Some(Ok(SubscriptionItem::Notice(_)))) => {}
            Ok(Some(Err(e))) => return Err(berr("positions", e)),
        }
    }
    Ok(out)
}

async fn one_open_read<T>(
    lock: &tokio::sync::Mutex<()>,
    t: Duration,
    read: impl std::future::Future<Output = BrokerResult<T>>,
) -> BrokerResult<T> {
    one_read(lock, t, Line::OpenOrders.what(), read).await
}

async fn one_read<T>(
    lock: &tokio::sync::Mutex<()>,
    t: Duration,
    what: &str,
    read: impl std::future::Future<Output = BrokerResult<T>>,
) -> BrokerResult<T> {
    let deadline = Instant::now() + t;
    let _line = timeout_at(deadline, lock.lock()).await.map_err(|_| {
        BrokerError::Timeout(format!("{what}: another read of all {what} held the line"))
    })?;
    timeout_at(deadline, read)
        .await
        .map_err(|_| BrokerError::Timeout(format!("{what}: no answer in time")))?
}

async fn open_orders(h: Held<OnOpenOrders>, c: &Client) -> Read<Vec<OpenOrder>> {
    orders_held(&h, "open orders", c.all_open_orders())
        .await
        .map(open_order_rows)
}

fn open_order_rows(items: Vec<Orders>) -> Vec<OpenOrder> {
    let mut out: Vec<OpenOrder> = vec![];
    for item in items {
        match item {
            Orders::OrderData(d) => {
                let row = order_of(&d);
                out.retain(|o| o.order_id != row.order_id);
                out.push(row);
            }
            Orders::OrderStatus(s) => {
                if let Some(o) = out.iter_mut().find(|o| o.order_id == s.order_id) {
                    o.status = format!("{:?}", s.status);
                }
            }
        }
    }
    out
}

async fn open_limits(h: Held<OnOpenOrders>, c: &Client) -> Read<Vec<OpenLimit>> {
    orders_held(&h, "open orders", c.all_open_orders())
        .await
        .map(open_limit_rows)
}

fn open_limit_rows(items: Vec<Orders>) -> Vec<OpenLimit> {
    let mut out: Vec<OpenLimit> = vec![];
    for item in items {
        match item {
            Orders::OrderData(d) => {
                out.retain(|o| o.order_id != d.order_id);
                out.push(OpenLimit {
                    order_id: d.order_id,
                    order_ref: d.order.order_ref.clone(),
                    status: format!("{:?}", d.order_state.status),
                    limit_price: d.order.limit_price,
                });
            }
            Orders::OrderStatus(s) => {
                if let Some(o) = out.iter_mut().find(|o| o.order_id == s.order_id) {
                    o.status = format!("{:?}", s.status);
                }
            }
        }
    }
    out
}

async fn to_end<T>(
    what: &str,
    collect: impl std::future::Future<Output = Result<Vec<T>, ibapi::Error>>,
) -> BrokerResult<Vec<T>> {
    collect.await.map_err(|e| read_err(what, e))
}

fn read_err(what: &str, e: ibapi::Error) -> BrokerError {
    match e {
        ibapi::Error::Timeout => BrokerError::Timeout(format!("{what}: no end marker in time")),
        e => berr(what, e),
    }
}

async fn executions(c: &Client, t: Duration) -> BrokerResult<Vec<BrokerExecution>> {
    let filter = ExecutionFilter::default();
    let mut sub = c
        .executions(filter)
        .await
        .map_err(|e| berr("executions", e))?;
    let items = sub
        .collect_to_end_within(t)
        .await
        .map_err(|e| read_err("executions", e))?;
    let mut out: Vec<BrokerExecution> = vec![];
    let mut commissions: Vec<(String, f64)> = vec![];
    for item in items {
        match item {
            ibapi::orders::Executions::ExecutionData(d) => out.push(execution_of(&d)),
            ibapi::orders::Executions::CommissionReport(r) => {
                commissions.push((r.execution_id, r.commission));
            }
        }
    }
    for e in &mut out {
        e.commission = commissions
            .iter()
            .find(|(id, _)| *id == e.exec_id)
            .map(|(_, c)| *c);
    }
    Ok(out)
}

async fn daily_bars(
    c: &Client,
    symbol: &str,
    duration: ibapi::market_data::historical::Duration,
    what: HistoricalWhatToShow,
    t: Duration,
) -> BrokerResult<Vec<Bar>> {
    let contract = stock(symbol);
    let fetch = c
        .historical_data(&contract, HistoricalBarSize::Day)
        .what_to_show(what)
        .trading_hours(TradingHours::Regular)
        .duration(duration)
        .fetch();
    let data = timeout(t, fetch)
        .await
        .map_err(|_| BrokerError::Timeout("daily bars".into()))?
        .map_err(|e| berr("daily bars", e))?;
    data.bars
        .iter()
        .map(|b| {
            let date = match b.date {
                ibapi::market_data::historical::BarTimestamp::Date(d) => d,
                ibapi::market_data::historical::BarTimestamp::DateTime(dt) => dt.date(),
            };
            let date = chrono::NaiveDate::from_ymd_opt(
                date.year(),
                date.month() as u32,
                date.day() as u32,
            )
            .ok_or_else(|| BrokerError::Broker("bad bar date".into()))?;
            Ok(Bar {
                date,
                open: b.open,
                high: b.high,
                low: b.low,
                close: b.close,
                volume: b.volume,
            })
        })
        .collect()
}

async fn minute_bars(c: &Client, symbol: &str, t: Duration) -> BrokerResult<Vec<MinuteBar>> {
    let contract = stock(symbol);
    let fetch = c
        .historical_data(&contract, HistoricalBarSize::Min)
        .what_to_show(HistoricalWhatToShow::Trades)
        .trading_hours(TradingHours::Regular)
        .duration(5.days())
        .fetch();
    let data = timeout(t, fetch)
        .await
        .map_err(|_| BrokerError::Timeout("1-minute bars".into()))?
        .map_err(|e| berr("1-minute bars", e))?;
    let day = |b: &ibapi::market_data::historical::Bar| match b.date {
        ibapi::market_data::historical::BarTimestamp::Date(d) => d,
        ibapi::market_data::historical::BarTimestamp::DateTime(t) => t.date(),
    };
    let last_day = data.bars.last().map(day);
    Ok(data
        .bars
        .iter()
        .filter(|b| Some(day(b)) == last_day)
        .map(|b| MinuteBar {
            time: b.date.to_string(),
            open: b.open,
            high: b.high,
            low: b.low,
            close: b.close,
            volume: b.volume,
        })
        .collect())
}

#[derive(Debug, Clone, PartialEq)]
pub struct ScanAsk {
    pub instrument: String,
    pub location: String,
    pub scan_code: String,
    pub filters: Vec<(String, String)>,
    pub rows: i32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ScanRow {
    pub rank: i32,
    pub symbol: String,
    pub sec_type: String,
    pub exchange: String,
    pub name: String,
}

async fn scan(c: &Client, a: ScanAsk, t: Duration) -> BrokerResult<Vec<ScanRow>> {
    let sub = ibapi::scanner::ScannerSubscription {
        number_of_rows: a.rows.clamp(1, 50),
        instrument: Some(a.instrument),
        location_code: Some(a.location),
        scan_code: Some(a.scan_code),
        ..Default::default()
    };
    let filters: Vec<ibapi::contracts::TagValue> = a
        .filters
        .into_iter()
        .map(|(tag, value)| ibapi::contracts::TagValue { tag, value })
        .collect();
    let s = timeout(t, c.scanner_subscription(&sub, &filters))
        .await
        .map_err(|_| BrokerError::Timeout("scanner".into()))?
        .map_err(|e| berr("scanner", e))?;
    run_scan(s, t).await
}

type ScanItem = Option<Result<SubscriptionItem<Vec<ibapi::scanner::ScannerData>>, ibapi::Error>>;

trait ScanFeed {
    async fn next_item(&mut self) -> ScanItem;
    async fn cancel_scan(&mut self);
}

impl ScanFeed for Subscription<Vec<ibapi::scanner::ScannerData>> {
    async fn next_item(&mut self) -> ScanItem {
        StreamExt::next(self).await
    }
    async fn cancel_scan(&mut self) {
        Subscription::cancel(self).await
    }
}

async fn run_scan<S: ScanFeed>(mut s: S, t: Duration) -> BrokerResult<Vec<ScanRow>> {
    let r = read_scan(&mut s, t).await;
    s.cancel_scan().await;
    r
}

async fn read_scan<S: ScanFeed>(s: &mut S, t: Duration) -> BrokerResult<Vec<ScanRow>> {
    let deadline = Instant::now() + t;
    let mut notices = vec![];
    loop {
        match timeout_at(deadline, s.next_item()).await {
            Err(_) => {
                return Err(BrokerError::Timeout(format!(
                    "scanner{}",
                    if notices.is_empty() {
                        String::new()
                    } else {
                        format!(" ({})", notices.join("; "))
                    }
                )));
            }
            Ok(None) => return Ok(vec![]),
            Ok(Some(Ok(SubscriptionItem::Data(rows)))) => {
                return Ok(rows
                    .into_iter()
                    .map(|r| ScanRow {
                        rank: r.rank,
                        symbol: r.contract_details.contract.symbol.to_string(),
                        sec_type: r.contract_details.contract.security_type.to_string(),
                        exchange: r.contract_details.contract.primary_exchange.to_string(),
                        name: r.contract_details.long_name.clone(),
                    })
                    .collect());
            }
            Ok(Some(Ok(SubscriptionItem::Notice(n)))) => {
                notices.push(format!("[{}] {}", n.code, n.message));
                if notices.len() > 5 {
                    return Err(BrokerError::Broker(format!(
                        "scanner: {}",
                        notices.join("; ")
                    )));
                }
            }
            Ok(Some(Err(e))) => return Err(berr("scanner", e)),
        }
    }
}

async fn news_providers(c: &Client, t: Duration) -> BrokerResult<Vec<NewsProvider>> {
    let providers = timeout(t, c.news_providers())
        .await
        .map_err(|_| BrokerError::Timeout("news providers".into()))?
        .map_err(|e| berr("news providers", e))?;
    Ok(providers
        .into_iter()
        .map(|p| NewsProvider {
            code: p.code,
            name: p.name,
        })
        .collect())
}

async fn news_article(
    c: &Client,
    provider: &str,
    article_id: &str,
    t: Duration,
) -> BrokerResult<Story> {
    let a = timeout(t, c.news_article(provider, article_id))
        .await
        .map_err(|_| BrokerError::Timeout("news story".into()))?
        .map_err(|e| berr("news story", e))?;
    Ok(Story {
        kind: match a.article_type {
            ibapi::news::ArticleType::Text => StoryKind::Text,
            ibapi::news::ArticleType::Binary => StoryKind::File,
        },
        body: a.article_text,
    })
}

async fn news(
    c: &Client,
    symbol: &str,
    codes: &[String],
    count: u8,
    days: u16,
    t: Duration,
) -> BrokerResult<Vec<Headline>> {
    if codes.is_empty() {
        return Err(BrokerError::Broker("no news providers asked".into()));
    }
    let details = timeout(t, c.contract_details(&stock(symbol)))
        .await
        .map_err(|_| BrokerError::Timeout("contract details".into()))?
        .map_err(|e| berr("contract details", e))?;
    let conid = details
        .first()
        .map(|d| d.contract.contract_id)
        .ok_or_else(|| BrokerError::Broker(format!("no contract for {symbol}")))?;
    let end = time::OffsetDateTime::now_utc();
    let start = end - time::Duration::days(i64::from(days.max(1)));
    let codes: Vec<&str> = codes.iter().map(String::as_str).collect();
    let mut sub = timeout(t, c.historical_news(conid, &codes, start, end, count))
        .await
        .map_err(|_| BrokerError::Timeout("news".into()))?
        .map_err(|e| berr("news", e))?;
    let deadline = Instant::now() + t;
    let mut out = vec![];
    while out.len() < count as usize {
        match timeout_at(deadline, sub.next()).await {
            Err(_) => {
                return Err(BrokerError::Timeout(format!(
                    "news for {symbol} (after {} headlines)",
                    out.len()
                )));
            }
            Ok(None) => break,
            Ok(Some(Ok(SubscriptionItem::Data(a)))) => out.push(Headline {
                time: a.time.to_string(),
                unix: a.time.unix_timestamp(),
                provider: a.provider_code,
                article_id: a.article_id,
                headline: a.headline,
            }),
            Ok(Some(Ok(SubscriptionItem::Notice(_)))) => {}
            Ok(Some(Err(e))) => return Err(berr("news", e)),
        }
    }
    Ok(out)
}

fn action(side: Side) -> Action {
    match side {
        Side::Buy => Action::Buy,
        Side::Sell => Action::Sell,
    }
}

fn parent_order(account: &str, spec: &OrderSpec) -> Order {
    let mut o = Order {
        action: action(spec.side),
        total_quantity: spec.shares as f64,
        account: account.to_string(),
        order_ref: spec.order_ref.clone(),
        transmit: spec.stop.is_none(),
        ..Order::default()
    };
    match spec.kind {
        OrderKind::MarketOnOpen => {
            o.order_type = "MKT".into();
            o.tif = TimeInForce::OnOpen;
        }
        OrderKind::Limit(p) => {
            o.order_type = "LMT".into();
            o.limit_price = Some(p);
            o.tif = TimeInForce::Day;
        }
        OrderKind::ExtendedLimit(p) => {
            o.order_type = "LMT".into();
            o.limit_price = Some(p);
            o.tif = TimeInForce::Day;
            o.outside_rth = true;
        }
        OrderKind::Stop(p) => {
            o.order_type = "STP".into();
            o.aux_price = Some(p);
            o.tif = TimeInForce::GoodTillCanceled;
        }
    }
    o
}

fn status_word(s: &OrderStatusKind) -> &'static str {
    match s {
        OrderStatusKind::Filled => "filled",
        OrderStatusKind::Cancelled | OrderStatusKind::ApiCancelled | OrderStatusKind::Inactive => {
            "rejected"
        }
        _ => "working",
    }
}

async fn preview(
    c: &Client,
    account: &str,
    spec: &OrderSpec,
    t: Duration,
) -> BrokerResult<Preview> {
    let mut order = parent_order(account, spec);
    order.what_if = true;
    order.transmit = true;
    let id = c.next_order_id();
    let mut sub = c
        .place_order(id, &stock(&spec.symbol), &order)
        .await
        .map_err(|e| berr("what-if", e))?;
    let deadline = Instant::now() + t;
    let mut notices = vec![];
    loop {
        match timeout_at(deadline, sub.next()).await {
            Err(_) => return Err(BrokerError::Timeout("what-if".into())),
            Ok(None) => return Err(BrokerError::Broker("what-if: no answer".into())),
            Ok(Some(Ok(SubscriptionItem::Data(PlaceOrder::OpenOrder(d))))) => {
                let st = d.order_state;
                return Ok(Preview {
                    status: format!("{:?}", st.status),
                    commission: st.commission,
                    initial_margin_change: st.initial_margin_change,
                    warning: st.warning_text,
                    reject_reason: st.reject_reason,
                    notices,
                });
            }
            Ok(Some(Ok(SubscriptionItem::Notice(n)))) => notices.push(n.to_string()),
            Ok(Some(Ok(SubscriptionItem::Data(_)))) => {}
            Ok(Some(Err(e))) => return Err(berr("what-if", e)),
        }
    }
}

async fn first_status(
    sub: &mut ibapi::subscriptions::Subscription<PlaceOrder>,
    id: i32,
    deadline: Instant,
) -> BrokerResult<(String, String)> {
    loop {
        match timeout_at(deadline, sub.next()).await {
            Err(_) => return Err(BrokerError::Timeout(format!("order {id}: no status"))),
            Ok(None) => return Err(BrokerError::Timeout(format!("order {id}: stream ended"))),
            Ok(Some(Ok(SubscriptionItem::Data(PlaceOrder::OrderStatus(s)))))
                if s.order_id == id =>
            {
                return Ok((status_word(&s.status).into(), format!("{:?}", s.status)));
            }
            Ok(Some(Ok(SubscriptionItem::Data(PlaceOrder::OpenOrder(d))))) if d.order_id == id => {
                let st = &d.order_state;
                if !st.reject_reason.is_empty() {
                    return Ok(("rejected".into(), st.reject_reason.clone()));
                }
                return Ok((status_word(&st.status).into(), format!("{:?}", st.status)));
            }
            Ok(Some(Ok(SubscriptionItem::Notice(n)))) => {
                let text = n.to_string();
                if n.is_cancellation() || text.contains("rejected") || text.contains("Read-Only") {
                    return Ok(("rejected".into(), text));
                }
            }
            Ok(Some(Ok(SubscriptionItem::Data(_)))) => {}
            Ok(Some(Err(ibapi::Error::Notice(n)))) => {
                return Ok(("rejected".into(), n.to_string()));
            }
            Ok(Some(Err(e))) => return Err(BrokerError::Timeout(format!("order {id}: {e}"))),
        }
    }
}

async fn place(c: &Client, account: &str, spec: &OrderSpec, t: Duration) -> BrokerResult<Placed> {
    if spec.shares == 0 {
        return Err(BrokerError::Broker("zero shares".into()));
    }
    let contract = stock(&spec.symbol);
    let parent = parent_order(account, spec);
    let id = c.next_order_id();
    let mut parent_sub = c
        .place_order(id, &contract, &parent)
        .await
        .map_err(|e| berr("place", e))?;
    let deadline = Instant::now() + t;
    let Some((stop_price, stop_ref)) = &spec.stop else {
        let (status, detail) = first_status(&mut parent_sub, id, deadline).await?;
        return Ok(Placed {
            order_id: id,
            stop_order_id: None,
            status,
            detail,
        });
    };
    let child = Order {
        action: action(spec.side.opposite()),
        total_quantity: spec.shares as f64,
        order_type: "STP".into(),
        aux_price: Some(*stop_price),
        parent_id: id,
        tif: TimeInForce::GoodTillCanceled,
        account: account.to_string(),
        order_ref: stop_ref.clone(),
        transmit: true,
        ..Order::default()
    };
    let child_id = c.next_order_id();
    let mut child_sub = c
        .place_order(child_id, &contract, &child)
        .await
        .map_err(|e| berr("place stop", e))?;
    let (status, detail) = first_status(&mut parent_sub, id, deadline).await?;
    let (child_status, child_detail) = first_status(&mut child_sub, child_id, deadline).await?;
    Ok(Placed {
        order_id: id,
        stop_order_id: Some(child_id),
        status,
        detail: format!("{detail}; stop {child_status} {child_detail}"),
    })
}

async fn modify(c: &Client, account: &str, ch: &Change, t: Duration) -> BrokerResult<Placed> {
    let mut order = parent_order(account, &ch.spec);
    order.parent_id = ch.parent_id;
    order.transmit = true;
    let mut sub = c
        .place_order(ch.order_id, &stock(&ch.spec.symbol), &order)
        .await
        .map_err(|e| berr("modify", e))?;
    let (status, detail) = first_status(&mut sub, ch.order_id, Instant::now() + t).await?;
    Ok(Placed {
        order_id: ch.order_id,
        stop_order_id: None,
        status,
        detail,
    })
}

async fn completed_orders(h: Held<OnCompleted>, c: &Client) -> Read<Vec<OpenOrder>> {
    orders_held(&h, "completed orders", c.completed_orders(true))
        .await
        .map(|items| {
            items
                .into_iter()
                .filter_map(|i| match i {
                    Orders::OrderData(d) => Some(order_of(&d)),
                    Orders::OrderStatus(_) => None,
                })
                .collect()
        })
}

async fn cancel(c: &Client, id: i32, t: Duration) -> BrokerResult<String> {
    let mut sub = c
        .cancel_order(id, "")
        .await
        .map_err(|e| berr("cancel", e))?;
    let deadline = Instant::now() + t;
    loop {
        match timeout_at(deadline, sub.next()).await {
            Err(_) => return Err(BrokerError::Timeout(format!("cancel {id}"))),
            Ok(None) => return Ok("cancel sent".into()),
            Ok(Some(Ok(SubscriptionItem::Data(ibapi::orders::CancelOrder::OrderStatus(s))))) => {
                if matches!(
                    s.status,
                    OrderStatusKind::Cancelled | OrderStatusKind::ApiCancelled
                ) {
                    return Ok("cancelled".into());
                }
                if s.status == OrderStatusKind::Filled {
                    return Ok("filled".into());
                }
            }
            Ok(Some(Ok(SubscriptionItem::Notice(n)))) => {
                if n.is_cancellation() {
                    return Ok("cancelled".into());
                }
                return Err(BrokerError::Broker(format!("cancel {id}: {n}")));
            }
            Ok(Some(Err(e))) => return Err(berr("cancel", e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_env_text_crosses_the_ports() {
        for text in [
            "",
            "IBKR_PAPER_PORT=4001\nIBKR_LIVE_PORT=4002\n",
            "IBKR_PAPER_PORT=4002\nIBKR_LIVE_PORT=4001\n",
            "IBKR_HOST=127.0.0.1\nIBKR_PAPER_PORT=4001\n",
        ] {
            let env = station_core::Env::from_text(text);
            let p = LinkConfig::from_env(&env, Mode::Paper);
            let l = LinkConfig::from_env(&env, Mode::Live);
            assert!(p.address.ends_with(":4002"), "{text}: {}", p.address);
            assert!(l.address.ends_with(":4001"), "{text}: {}", l.address);
        }
    }

    #[test]
    fn config_defaults_to_paper_port() {
        let env = station_core::Env::from_text("");
        let c = LinkConfig::from_env(&env, Mode::Paper);
        assert_eq!(c.address, "127.0.0.1:4002");
        assert_eq!(
            LinkConfig::from_env(&env, Mode::Live).address,
            "127.0.0.1:4001"
        );
    }

    #[test]
    fn moo_and_limit_orders_are_built_right() {
        let spec = OrderSpec {
            symbol: "QQQM".into(),
            side: Side::Buy,
            shares: 3,
            kind: OrderKind::MarketOnOpen,
            order_ref: "r".into(),
            stop: Some((200.0, "r-STOP".into())),
        };
        let o = parent_order("DU1", &spec);
        assert_eq!(
            (o.order_type.as_str(), o.tif.clone()),
            ("MKT", TimeInForce::OnOpen)
        );
        assert!(!o.transmit, "a parent waits for its stop");
        let lim = OrderSpec {
            kind: OrderKind::Limit(10.5),
            stop: None,
            ..spec
        };
        let o = parent_order("DU1", &lim);
        assert_eq!(o.limit_price, Some(10.5));
        assert!(o.transmit);
        assert_eq!(o.total_quantity, 3.0);
        assert!(!o.outside_rth, "a regular limit stays inside the session");
        let ext = OrderSpec {
            kind: OrderKind::ExtendedLimit(4.25),
            ..lim
        };
        let o = parent_order("DU1", &ext);
        assert_eq!(
            (o.order_type.as_str(), o.tif.clone(), o.limit_price),
            ("LMT", TimeInForce::Day, Some(4.25))
        );
        assert!(o.outside_rth);
        assert_eq!(stock(&ext.symbol).exchange.to_string(), "SMART");
    }

    #[tokio::test]
    async fn one_open_orders_read_at_a_time() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        let lock = Arc::new(tokio::sync::Mutex::new(()));
        let (now, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let read = |n: usize| {
            let (lock, now, most) = (lock.clone(), now.clone(), most.clone());
            tokio::spawn(async move {
                one_open_read(&lock, Duration::from_secs(5), async {
                    let in_now = now.fetch_add(1, SeqCst) + 1;
                    most.fetch_max(in_now, SeqCst);
                    tokio::time::sleep(Duration::from_millis(30)).await;
                    now.fetch_sub(1, SeqCst);
                    Ok(vec![n])
                })
                .await
            })
        };
        let (a, b, c) = (read(1), read(2), read(3));
        assert_eq!(a.await.unwrap().unwrap(), vec![1]);
        assert_eq!(b.await.unwrap().unwrap(), vec![2]);
        assert_eq!(c.await.unwrap().unwrap(), vec![3]);
        assert_eq!(most.load(SeqCst), 1, "two reads overlapped");
        let held = lock.clone().lock_owned().await;
        let reads = AtomicUsize::new(0);
        let out = one_open_read(&lock, Duration::from_millis(20), async {
            reads.fetch_add(1, SeqCst);
            Ok(vec![0usize])
        })
        .await;
        assert!(matches!(out, Err(BrokerError::Timeout(_))), "{out:?}");
        assert_eq!(reads.load(SeqCst), 0);
        drop(held);
        let out = one_open_read(&lock, Duration::from_millis(20), async { Ok(vec![9usize]) }).await;
        assert_eq!(out.unwrap(), vec![9]);
    }

    fn every_request() -> Vec<Request> {
        let spec = OrderSpec {
            symbol: "SPY".into(),
            side: Side::Buy,
            shares: 1,
            kind: OrderKind::Limit(1.0),
            order_ref: "r".into(),
            stop: None,
        };
        let change = Change {
            order_id: 1,
            parent_id: 0,
            spec: spec.clone(),
        };
        let option_spec = OptionOrderSpec {
            con_id: 1,
            side: Side::Buy,
            contracts: 1,
            limit: 1.0,
            order_ref: "meopt-20261202-1-BUY-1".into(),
        };
        let (a, _) = oneshot::channel();
        let (b, _) = oneshot::channel();
        vec![
            Request::Account(oneshot::channel().0),
            Request::Positions(oneshot::channel().0),
            Request::OpenOrders(oneshot::channel().0),
            Request::OpenLimits(oneshot::channel().0),
            Request::Executions(oneshot::channel().0),
            Request::DailyBars("SPY".into(), 5, a),
            Request::AdjustedBars("SPY".into(), BarSpan::Days(5), b),
            Request::MinuteBars("SPY".into(), oneshot::channel().0),
            Request::History(
                "SPY".into(),
                BarSize::M1,
                Span::of(1, SpanUnit::Days),
                oneshot::channel().0,
            ),
            Request::News("SPY".into(), vec![], 1, 1, oneshot::channel().0),
            Request::NewsProviders(oneshot::channel().0),
            Request::Scan(
                ScanAsk {
                    instrument: String::new(),
                    location: String::new(),
                    scan_code: String::new(),
                    filters: vec![],
                    rows: 1,
                },
                oneshot::channel().0,
            ),
            Request::Preview(spec.clone(), oneshot::channel().0),
            Request::Place(spec, oneshot::channel().0),
            Request::Cancel(1, oneshot::channel().0),
            Request::Modify(change, oneshot::channel().0),
            Request::Completed(oneshot::channel().0),
            Request::Search("SPY".into(), oneshot::channel().0),
            Request::Details("SPY".into(), "STK".into(), oneshot::channel().0),
            Request::Quote("SPY".into(), oneshot::channel().0),
            Request::PositionsFull(oneshot::channel().0),
            Request::OpenOrdersFull(oneshot::channel().0),
            Request::CompletedFull(oneshot::channel().0),
            Request::ExecutionsFull(oneshot::channel().0),
            Request::OptionDetails(Box::default(), oneshot::channel().0),
            Request::OptionQuote(1, oneshot::channel().0),
            Request::OptionPreview(option_spec.clone(), oneshot::channel().0),
            Request::OptionPlace(option_spec, oneshot::channel().0),
            Request::Reset,
            Request::NewsArticle("BRFG".into(), "1".into(), oneshot::channel().0),
        ]
    }

    #[test]
    fn each_shared_read_has_its_line_and_no_order_call_has_one() {
        let lines: Vec<(&str, Option<Line>)> = every_request()
            .iter()
            .map(|r| {
                let name = match r {
                    Request::Positions(_) => "Positions",
                    Request::PositionsFull(_) => "PositionsFull",
                    Request::OpenOrders(_) => "OpenOrders",
                    Request::OpenLimits(_) => "OpenLimits",
                    Request::OpenOrdersFull(_) => "OpenOrdersFull",
                    Request::Completed(_) => "Completed",
                    Request::CompletedFull(_) => "CompletedFull",
                    Request::Preview(..) => "Preview",
                    Request::Place(..) => "Place",
                    Request::Cancel(..) => "Cancel",
                    Request::Modify(..) => "Modify",
                    Request::OptionPreview(..) => "OptionPreview",
                    Request::OptionPlace(..) => "OptionPlace",
                    _ => "other",
                };
                (name, r.line())
            })
            .collect();
        assert_eq!(lines.len(), 30);
        for (name, line) in &lines {
            let want = match *name {
                "Positions" | "PositionsFull" => Some(Line::Positions),
                "OpenOrders" | "OpenLimits" | "OpenOrdersFull" => Some(Line::OpenOrders),
                "Completed" | "CompletedFull" => Some(Line::Completed),
                _ => None,
            };
            assert_eq!(*line, want, "{name}");
        }
        for order_call in [
            "Preview",
            "Place",
            "Cancel",
            "Modify",
            "OptionPreview",
            "OptionPlace",
        ] {
            assert!(lines.iter().any(|(n, l)| *n == order_call && l.is_none()));
        }
    }

    #[tokio::test]
    async fn one_read_at_a_time_per_line() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        let lines = Arc::new(ReadLines::default());
        for line in [Line::Positions, Line::OpenOrders, Line::Completed] {
            let (now, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
            let read = |n: usize| {
                let (lines, now, most) = (lines.clone(), now.clone(), most.clone());
                tokio::spawn(async move {
                    lines
                        .one(Some(line), Duration::from_secs(5), async {
                            let in_now = now.fetch_add(1, SeqCst) + 1;
                            most.fetch_max(in_now, SeqCst);
                            tokio::time::sleep(Duration::from_millis(30)).await;
                            now.fetch_sub(1, SeqCst);
                            Ok(n)
                        })
                        .await
                })
            };
            let all = [read(1), read(2), read(3)];
            for (n, h) in all.into_iter().enumerate() {
                assert_eq!(h.await.unwrap().unwrap(), n + 1);
            }
            assert_eq!(most.load(SeqCst), 1, "{line:?}: two reads overlapped");
        }
        let held = lines.positions.lock().await;
        for line in [Line::OpenOrders, Line::Completed] {
            let out = lines
                .one(Some(line), Duration::from_millis(50), async { Ok(1) })
                .await;
            assert_eq!(out.unwrap(), 1, "{line:?}");
        }
        let out = lines
            .one(Some(Line::Positions), Duration::from_millis(20), async {
                Ok(1)
            })
            .await;
        assert!(
            matches!(&out, Err(BrokerError::Timeout(m)) if m.starts_with("positions:")),
            "{out:?}"
        );
        drop(held);
        let reads = AtomicUsize::new(0);
        let out = lines
            .one(None, Duration::from_secs(1), async {
                reads.fetch_add(1, SeqCst);
                Ok(1)
            })
            .await;
        assert!(matches!(out, Err(BrokerError::Broker(_))), "{out:?}");
        assert_eq!(reads.load(SeqCst), 0);
    }

    #[tokio::test]
    async fn a_read_that_never_answers_fails_in_time_and_frees_the_line() {
        let lines = Arc::new(ReadLines::default());
        let t = Duration::from_millis(200);
        for line in [Line::Positions, Line::OpenOrders, Line::Completed] {
            let began = Instant::now();
            let out: BrokerResult<Vec<u8>> = lines.one(Some(line), t, std::future::pending()).await;
            let took = began.elapsed();
            assert!(
                matches!(&out, Err(BrokerError::Timeout(m)) if m.starts_with(line.what())),
                "{out:?}"
            );
            assert!(took >= t && took < t * 3, "{line:?}: {took:?}");
            assert!(lines.positions.try_lock().is_ok());
            assert!(lines.open_orders.try_lock().is_ok());
            assert!(lines.completed.try_lock().is_ok());
        }
        let holder = {
            let lines = lines.clone();
            tokio::spawn(async move {
                lines
                    .one(
                        Some(Line::Positions),
                        Duration::from_secs(1),
                        std::future::pending::<BrokerResult<()>>(),
                    )
                    .await
            })
        };
        tokio::time::sleep(Duration::from_millis(20)).await;
        let began = Instant::now();
        let out = lines.one(Some(Line::Positions), t, async { Ok(()) }).await;
        assert!(matches!(out, Err(BrokerError::Timeout(_))), "{out:?}");
        assert!(began.elapsed() < t * 3);
        let held = holder.await.unwrap();
        assert!(matches!(held, Err(BrokerError::Timeout(_))), "{held:?}");
        let out = lines.one(Some(Line::Positions), t, async { Ok(7) }).await;
        assert_eq!(out.unwrap(), 7);
    }

    struct StandIn(std::collections::VecDeque<Frame<PositionUpdate>>);

    impl Frames<PositionUpdate> for StandIn {
        async fn next_frame(&mut self) -> Frame<PositionUpdate> {
            match self.0.pop_front() {
                Some(f) => f,
                None => std::future::pending().await,
            }
        }
    }

    fn held(account: &str, symbol: &str, shares: f64) -> Frame<PositionUpdate> {
        Some(Ok(SubscriptionItem::Data(PositionUpdate::Position(
            ibapi::accounts::Position {
                account: account.into(),
                contract: Contract {
                    symbol: symbol.into(),
                    security_type: ibapi::contracts::SecurityType::Stock,
                    currency: "USD".into(),
                    ..Default::default()
                },
                position: shares,
                average_cost: 10.0,
            },
        ))))
    }

    fn notice(code: i32) -> Frame<PositionUpdate> {
        Some(Ok(SubscriptionItem::Notice(ibapi::Notice {
            request_id: None,
            code,
            message: "stand-in".into(),
            error_time: None,
            advanced_order_reject_json: String::new(),
        })))
    }

    fn end() -> Frame<PositionUpdate> {
        Some(Ok(SubscriptionItem::Data(PositionUpdate::PositionEnd)))
    }

    async fn read_stand_in(
        frames: Vec<Frame<PositionUpdate>>,
    ) -> BrokerResult<Vec<BrokerPosition>> {
        positions_to_end(
            &mut StandIn(frames.into()),
            "DU1",
            Duration::from_millis(100),
            position_of,
        )
        .await
    }

    #[tokio::test]
    async fn a_cut_positions_read_is_an_error_never_a_short_list() {
        let whole = read_stand_in(vec![
            held("DU1", "SPY", 7.0),
            held("DU2", "QQQ", 3.0),
            notice(2104),
            held("DU1", "TLT", 2.0),
            end(),
        ])
        .await
        .unwrap();
        assert_eq!(
            whole
                .iter()
                .map(|p| (p.symbol.as_str(), p.shares, p.sec_type.as_str()))
                .collect::<Vec<_>>(),
            vec![("SPY", 7.0, "STK"), ("TLT", 2.0, "STK")]
        );
        let cuts: [(&str, Vec<Frame<PositionUpdate>>); 4] = [
            ("ended", vec![held("DU1", "SPY", 7.0), None]),
            (
                "error",
                vec![
                    held("DU1", "SPY", 7.0),
                    Some(Err(ibapi::Error::ConnectionReset)),
                ],
            ),
            (
                "fell behind",
                vec![
                    held("DU1", "SPY", 7.0),
                    notice(ibapi::SUBSCRIPTION_LAG_CODE),
                    end(),
                ],
            ),
            ("no end in time", vec![held("DU1", "SPY", 7.0)]),
        ];
        for (how, frames) in cuts {
            let out = read_stand_in(frames).await;
            assert!(out.is_err(), "{how}: {out:?}");
        }
        assert!(matches!(
            read_stand_in(vec![held("DU1", "SPY", 7.0)]).await,
            Err(BrokerError::Timeout(_))
        ));
    }

    #[tokio::test]
    async fn a_cut_orders_read_is_an_error_never_a_short_list() {
        let lag = ibapi::Notice {
            request_id: None,
            code: ibapi::SUBSCRIPTION_LAG_CODE,
            message: "stand-in".into(),
            error_time: None,
            advanced_order_reject_json: String::new(),
        };
        for what in ["open orders", "completed orders"] {
            for e in [
                ibapi::Error::Timeout,
                ibapi::Error::UnexpectedEndOfStream,
                ibapi::Error::ConnectionReset,
                ibapi::Error::Notice(lag.clone()),
            ] {
                let out = to_end(what, async { Err::<Vec<u32>, _>(e) }).await;
                assert!(
                    matches!(&out, Err(BrokerError::Timeout(m) | BrokerError::Broker(m)) if m.starts_with(what)),
                    "{out:?}"
                );
            }
            assert_eq!(
                to_end(what, async { Ok(vec![1u32, 2, 3]) }).await.unwrap(),
                vec![1, 2, 3]
            );
        }
        let lines = ReadLines::default();
        for line in [Line::OpenOrders, Line::Completed] {
            let out = lines
                .one(
                    Some(line),
                    Duration::from_millis(50),
                    to_end(
                        line.what(),
                        std::future::pending::<Result<Vec<u32>, ibapi::Error>>(),
                    ),
                )
                .await;
            assert!(matches!(out, Err(BrokerError::Timeout(_))), "{out:?}");
        }
    }

    #[tokio::test]
    async fn order_calls_are_counted_while_served() {
        let calls: Vec<bool> = every_request().iter().map(|r| r.is_order_call()).collect();
        assert_eq!(calls.iter().filter(|c| **c).count(), 6);
        for r in every_request() {
            let named = matches!(
                r,
                Request::Preview(..)
                    | Request::Place(..)
                    | Request::Cancel(..)
                    | Request::Modify(..)
                    | Request::OptionPreview(..)
                    | Request::OptionPlace(..)
            );
            assert_eq!(r.is_order_call(), named);
            if named {
                assert_eq!(r.line(), None);
            }
        }
        let n = Arc::new(AtomicUsize::new(0));
        let a = InFlight::new(&n);
        let b = InFlight::new(&n);
        assert_eq!(n.load(SeqCst), 2);
        drop(a);
        let task = tokio::spawn(async move {
            let _b = b;
            panic!("stand-in order call fails");
        });
        assert!(task.await.is_err());
        assert_eq!(n.load(SeqCst), 0);
    }

    #[tokio::test]
    async fn a_poisoned_line_is_read_on_a_fresh_connection_only_with_no_order_call_in_flight() {
        let lines = ReadLines::default();
        let reqs = every_request();
        for r in &reqs {
            assert_eq!(before_serving(r, &lines, 0), Before::Serve);
            assert_eq!(before_serving(r, &lines, 3), Before::Serve);
        }
        let out = lines
            .read(
                Some(Line::Positions),
                Duration::from_millis(50),
                |_: Held<OnPositions>| async {
                    Read::<u8>::Cut(BrokerError::Timeout("stand-in send".into()), None)
                },
            )
            .await;
        assert!(out.is_err());
        for r in &reqs {
            let want = |fresh: bool| match r.line() {
                Some(Line::Positions) if fresh => Before::Fresh(Line::Positions),
                Some(Line::Positions) => Before::Refuse(Line::Positions),
                _ => Before::Serve,
            };
            assert_eq!(before_serving(r, &lines, 0), want(true));
            assert_eq!(before_serving(r, &lines, 1), want(false));
        }
    }

    #[tokio::test]
    async fn refuses_when_nothing_listens() {
        let cfg = LinkConfig {
            address: "127.0.0.1:1".into(),
            client_id: 99,
            mode: Mode::Paper,
            env_paper_account: None,
            live_pin: None,
            request_timeout: Duration::from_secs(2),
        };
        let (b, _desk) = spawn_link(cfg);
        assert!(matches!(
            b.account().await,
            Err(BrokerError::NotConnected(_))
        ));
        assert!(!b.status().connected);
    }

    struct FakeFeed {
        items: std::collections::VecDeque<ScanItem>,
        hang: bool,
        cancels: Arc<AtomicUsize>,
    }

    impl ScanFeed for FakeFeed {
        async fn next_item(&mut self) -> ScanItem {
            if let Some(i) = self.items.pop_front() {
                return i;
            }
            if self.hang {
                std::future::pending::<()>().await;
            }
            None
        }
        async fn cancel_scan(&mut self) {
            self.cancels.fetch_add(1, SeqCst);
        }
    }

    fn fake(items: Vec<ScanItem>, hang: bool) -> (FakeFeed, Arc<AtomicUsize>) {
        let cancels = Arc::new(AtomicUsize::new(0));
        (
            FakeFeed {
                items: items.into(),
                hang,
                cancels: cancels.clone(),
            },
            cancels,
        )
    }

    #[tokio::test]
    async fn the_scanner_subscription_is_cancelled_on_every_exit() {
        let row = ibapi::scanner::ScannerData::default();
        let (f, n) = fake(vec![Some(Ok(SubscriptionItem::Data(vec![row])))], false);
        let r = run_scan(f, Duration::from_secs(1)).await.unwrap();
        assert_eq!(r.len(), 1);
        assert_eq!(n.load(SeqCst), 1);

        let (f, n) = fake(vec![Some(Err(ibapi::Error::Cancelled))], false);
        assert!(run_scan(f, Duration::from_secs(1)).await.is_err());
        assert_eq!(n.load(SeqCst), 1);

        let (f, n) = fake(vec![], true);
        let r = run_scan(f, Duration::from_millis(50)).await;
        assert!(matches!(r, Err(BrokerError::Timeout(_))));
        assert_eq!(n.load(SeqCst), 1);
    }
}
