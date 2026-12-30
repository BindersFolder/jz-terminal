pub mod calendar;
pub mod exits;
pub mod guard;
pub mod live_gateway;
pub mod luld;
pub mod modes;
pub mod options;
pub mod own;
pub mod reconcile;
pub mod seal;
pub mod sessions;

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use alerts::{APPROVAL_REQUEST, Messenger};
use anyhow::{Context, Result};
use broker::{
    Broker, BrokerError, BrokerExecution, BrokerPosition, BrokerResult, Change, LinkConfig,
    OpenOrder, OrderDesk, OrderKind, OrderSpec, Placed, Preview,
};
use chrono::{DateTime, Utc};
use station_core::{
    Autonomy, Exclusions, LiveSwitch, Mode, Settings, Side, SkipReason, SystemSettings,
};
use store::{Fill, FillOutcome, Insert, NewOrder, Store};

pub trait OrderPort: Send + Sync {
    fn account(&self) -> impl Future<Output = BrokerResult<String>> + Send;
    fn preview_order(&self, spec: &OrderSpec)
    -> impl Future<Output = BrokerResult<Preview>> + Send;
    fn place_order(&self, spec: &OrderSpec) -> impl Future<Output = BrokerResult<Placed>> + Send;
    fn cancel_order(&self, order_id: i32) -> impl Future<Output = BrokerResult<String>> + Send;
    fn modify_order(&self, change: &Change) -> impl Future<Output = BrokerResult<Placed>> + Send;
    fn open_orders(&self) -> impl Future<Output = BrokerResult<Vec<OpenOrder>>> + Send;
    fn completed_orders(&self) -> impl Future<Output = BrokerResult<Vec<OpenOrder>>> + Send;
    fn executions(&self) -> impl Future<Output = BrokerResult<Vec<BrokerExecution>>> + Send;
    fn positions(&self) -> impl Future<Output = BrokerResult<Vec<BrokerPosition>>> + Send;
    fn daily_bars(
        &self,
        symbol: &str,
        days: u32,
    ) -> impl Future<Output = BrokerResult<Vec<station_core::Bar>>> + Send;
    fn adjusted_daily_bars(
        &self,
        symbol: &str,
        duration: broker::BarSpan,
    ) -> impl Future<Output = BrokerResult<Vec<station_core::Bar>>> + Send;
    fn reset(&self) {}
    fn accounts_reported(&self) -> usize {
        1
    }
    fn search(
        &self,
        _pattern: &str,
    ) -> impl Future<Output = BrokerResult<Vec<broker::SymbolMatch>>> + Send {
        async { Err(BrokerError::Broker("no symbol search on this port".into())) }
    }
    fn details(
        &self,
        _symbol: &str,
        _sec_type: &str,
    ) -> impl Future<Output = BrokerResult<Vec<broker::ContractInfo>>> + Send {
        async {
            Err(BrokerError::Broker(
                "no contract details on this port".into(),
            ))
        }
    }
    fn quote(&self, _symbol: &str) -> impl Future<Output = BrokerResult<broker::Quote>> + Send {
        async { Err(BrokerError::Broker("no quotes on this port".into())) }
    }
    fn open_order_limits(
        &self,
    ) -> impl Future<Output = BrokerResult<Vec<broker::OpenLimit>>> + Send {
        async {
            Err(BrokerError::Broker(
                "no limit prices read on this port".into(),
            ))
        }
    }
    fn history_bars(
        &self,
        _symbol: &str,
        _size: broker::BarSize,
        _span: broker::Span,
    ) -> impl Future<Output = BrokerResult<Vec<broker::TimedBar>>> + Send {
        async { Err(BrokerError::Broker("no history bars on this port".into())) }
    }
    fn news_providers(
        &self,
    ) -> impl Future<Output = BrokerResult<Vec<broker::NewsProvider>>> + Send {
        async { Err(BrokerError::Broker("no news on this port".into())) }
    }
    fn scan(
        &self,
        _a: broker::ScanAsk,
    ) -> impl Future<Output = BrokerResult<Vec<broker::ScanRow>>> + Send {
        async { Err(BrokerError::Broker("no scanner on this port".into())) }
    }
    fn news(
        &self,
        _symbol: &str,
        _providers: &[String],
        _count: u8,
        _days: u16,
    ) -> impl Future<Output = BrokerResult<Vec<broker::Headline>>> + Send {
        async { Err(BrokerError::Broker("no news on this port".into())) }
    }
    fn executions_full(
        &self,
    ) -> impl Future<Output = BrokerResult<Vec<broker::ExecutionWithContract>>> + Send {
        async {
            self.executions()
                .await
                .map(|v| v.into_iter().map(options::stock_execution).collect())
        }
    }
    fn positions_full(
        &self,
    ) -> impl Future<Output = BrokerResult<Vec<broker::PositionWithContract>>> + Send {
        async {
            self.positions()
                .await
                .map(|v| v.into_iter().map(options::stock_position).collect())
        }
    }
    fn option_details(
        &self,
        _underlying: &str,
        _expiry: &str,
        _strike: f64,
        _right: &str,
    ) -> impl Future<Output = BrokerResult<Vec<broker::OptionInfo>>> + Send {
        async { Err(BrokerError::Broker("no option details on this port".into())) }
    }
    fn option_quote(
        &self,
        _con_id: i32,
    ) -> impl Future<Output = BrokerResult<broker::Quote>> + Send {
        async { Err(BrokerError::Broker("no option quotes on this port".into())) }
    }
    fn preview_option_order(
        &self,
        _spec: &broker::OptionOrderSpec,
    ) -> impl Future<Output = BrokerResult<Preview>> + Send {
        async { Err(BrokerError::Broker("no option orders on this port".into())) }
    }
    fn place_option_order(
        &self,
        _spec: &broker::OptionOrderSpec,
    ) -> impl Future<Output = BrokerResult<Placed>> + Send {
        async { Err(BrokerError::Broker("no option orders on this port".into())) }
    }
    fn cancel_option_order(
        &self,
        _order_id: i32,
    ) -> impl Future<Output = BrokerResult<String>> + Send {
        async { Err(BrokerError::Broker("no option orders on this port".into())) }
    }
    fn news_article(
        &self,
        _provider: &str,
        _article_id: &str,
    ) -> impl Future<Output = BrokerResult<broker::Story>> + Send {
        async { Err(BrokerError::Broker("no story read on this port".into())) }
    }
}

impl<T: OrderPort> OrderPort for Arc<T> {
    async fn executions_full(&self) -> BrokerResult<Vec<broker::ExecutionWithContract>> {
        (**self).executions_full().await
    }
    async fn positions_full(&self) -> BrokerResult<Vec<broker::PositionWithContract>> {
        (**self).positions_full().await
    }
    async fn option_details(
        &self,
        underlying: &str,
        expiry: &str,
        strike: f64,
        right: &str,
    ) -> BrokerResult<Vec<broker::OptionInfo>> {
        (**self)
            .option_details(underlying, expiry, strike, right)
            .await
    }
    async fn option_quote(&self, con_id: i32) -> BrokerResult<broker::Quote> {
        (**self).option_quote(con_id).await
    }
    async fn preview_option_order(&self, spec: &broker::OptionOrderSpec) -> BrokerResult<Preview> {
        (**self).preview_option_order(spec).await
    }
    async fn place_option_order(&self, spec: &broker::OptionOrderSpec) -> BrokerResult<Placed> {
        (**self).place_option_order(spec).await
    }
    async fn cancel_option_order(&self, order_id: i32) -> BrokerResult<String> {
        (**self).cancel_option_order(order_id).await
    }
    async fn account(&self) -> BrokerResult<String> {
        (**self).account().await
    }
    fn accounts_reported(&self) -> usize {
        (**self).accounts_reported()
    }
    async fn preview_order(&self, spec: &OrderSpec) -> BrokerResult<Preview> {
        (**self).preview_order(spec).await
    }
    async fn place_order(&self, spec: &OrderSpec) -> BrokerResult<Placed> {
        (**self).place_order(spec).await
    }
    async fn cancel_order(&self, order_id: i32) -> BrokerResult<String> {
        (**self).cancel_order(order_id).await
    }
    async fn modify_order(&self, change: &Change) -> BrokerResult<Placed> {
        (**self).modify_order(change).await
    }
    async fn open_orders(&self) -> BrokerResult<Vec<OpenOrder>> {
        (**self).open_orders().await
    }
    async fn completed_orders(&self) -> BrokerResult<Vec<OpenOrder>> {
        (**self).completed_orders().await
    }
    async fn executions(&self) -> BrokerResult<Vec<BrokerExecution>> {
        (**self).executions().await
    }
    async fn positions(&self) -> BrokerResult<Vec<BrokerPosition>> {
        (**self).positions().await
    }
    async fn daily_bars(&self, symbol: &str, days: u32) -> BrokerResult<Vec<station_core::Bar>> {
        (**self).daily_bars(symbol, days).await
    }
    async fn adjusted_daily_bars(
        &self,
        symbol: &str,
        span: broker::BarSpan,
    ) -> BrokerResult<Vec<station_core::Bar>> {
        (**self).adjusted_daily_bars(symbol, span).await
    }
    fn reset(&self) {
        (**self).reset()
    }
    async fn search(&self, pattern: &str) -> BrokerResult<Vec<broker::SymbolMatch>> {
        (**self).search(pattern).await
    }
    async fn details(
        &self,
        symbol: &str,
        sec_type: &str,
    ) -> BrokerResult<Vec<broker::ContractInfo>> {
        (**self).details(symbol, sec_type).await
    }
    async fn quote(&self, symbol: &str) -> BrokerResult<broker::Quote> {
        (**self).quote(symbol).await
    }
    async fn open_order_limits(&self) -> BrokerResult<Vec<broker::OpenLimit>> {
        (**self).open_order_limits().await
    }
    async fn history_bars(
        &self,
        symbol: &str,
        size: broker::BarSize,
        span: broker::Span,
    ) -> BrokerResult<Vec<broker::TimedBar>> {
        (**self).history_bars(symbol, size, span).await
    }
    async fn news_providers(&self) -> BrokerResult<Vec<broker::NewsProvider>> {
        (**self).news_providers().await
    }
    async fn scan(&self, a: broker::ScanAsk) -> BrokerResult<Vec<broker::ScanRow>> {
        (**self).scan(a).await
    }
    async fn news(
        &self,
        symbol: &str,
        providers: &[String],
        count: u8,
        days: u16,
    ) -> BrokerResult<Vec<broker::Headline>> {
        (**self).news(symbol, providers, count, days).await
    }
    async fn news_article(&self, provider: &str, article_id: &str) -> BrokerResult<broker::Story> {
        (**self).news_article(provider, article_id).await
    }
}

pub struct LinkPort {
    pub broker: Broker,
    desk: OrderDesk,
}

impl OrderPort for LinkPort {
    async fn account(&self) -> BrokerResult<String> {
        self.broker.account().await
    }
    fn accounts_reported(&self) -> usize {
        self.broker.status().accounts
    }
    async fn preview_order(&self, spec: &OrderSpec) -> BrokerResult<Preview> {
        self.desk.preview_order(spec).await
    }
    async fn place_order(&self, spec: &OrderSpec) -> BrokerResult<Placed> {
        self.desk.place_order(spec).await
    }
    async fn cancel_order(&self, order_id: i32) -> BrokerResult<String> {
        self.desk.cancel_order(order_id).await
    }
    async fn modify_order(&self, change: &Change) -> BrokerResult<Placed> {
        self.desk.modify_order(change).await
    }
    async fn open_orders(&self) -> BrokerResult<Vec<OpenOrder>> {
        self.broker.open_orders().await
    }
    async fn completed_orders(&self) -> BrokerResult<Vec<OpenOrder>> {
        self.broker.completed_orders().await
    }
    async fn executions(&self) -> BrokerResult<Vec<BrokerExecution>> {
        self.broker.executions().await
    }
    async fn positions(&self) -> BrokerResult<Vec<BrokerPosition>> {
        self.broker.positions().await
    }
    async fn daily_bars(&self, symbol: &str, days: u32) -> BrokerResult<Vec<station_core::Bar>> {
        self.broker.daily_bars(symbol, days).await
    }
    async fn adjusted_daily_bars(
        &self,
        symbol: &str,
        span: broker::BarSpan,
    ) -> BrokerResult<Vec<station_core::Bar>> {
        self.broker.adjusted_daily_bars(symbol, span).await
    }
    fn reset(&self) {
        self.broker.reset()
    }
    async fn search(&self, pattern: &str) -> BrokerResult<Vec<broker::SymbolMatch>> {
        self.broker.search(pattern).await
    }
    async fn details(
        &self,
        symbol: &str,
        sec_type: &str,
    ) -> BrokerResult<Vec<broker::ContractInfo>> {
        self.broker.details(symbol, sec_type).await
    }
    async fn quote(&self, symbol: &str) -> BrokerResult<broker::Quote> {
        self.broker.quote(symbol).await
    }
    async fn open_order_limits(&self) -> BrokerResult<Vec<broker::OpenLimit>> {
        self.broker.open_order_limits().await
    }
    async fn history_bars(
        &self,
        symbol: &str,
        size: broker::BarSize,
        span: broker::Span,
    ) -> BrokerResult<Vec<broker::TimedBar>> {
        self.broker.history_bars(symbol, size, span).await
    }
    async fn news_providers(&self) -> BrokerResult<Vec<broker::NewsProvider>> {
        self.broker.news_providers().await
    }
    async fn scan(&self, a: broker::ScanAsk) -> BrokerResult<Vec<broker::ScanRow>> {
        self.broker.scan(a).await
    }
    async fn news(
        &self,
        symbol: &str,
        providers: &[String],
        count: u8,
        days: u16,
    ) -> BrokerResult<Vec<broker::Headline>> {
        self.broker.news(symbol, providers, count, days).await
    }
    async fn executions_full(&self) -> BrokerResult<Vec<broker::ExecutionWithContract>> {
        self.broker.executions_with_contracts().await
    }
    async fn positions_full(&self) -> BrokerResult<Vec<broker::PositionWithContract>> {
        self.broker.positions_with_contracts().await
    }
    async fn option_details(
        &self,
        underlying: &str,
        expiry: &str,
        strike: f64,
        right: &str,
    ) -> BrokerResult<Vec<broker::OptionInfo>> {
        self.broker
            .option_details(underlying, expiry, strike, right)
            .await
    }
    async fn option_quote(&self, con_id: i32) -> BrokerResult<broker::Quote> {
        self.broker.option_quote(con_id).await
    }
    async fn preview_option_order(&self, spec: &broker::OptionOrderSpec) -> BrokerResult<Preview> {
        self.desk.preview_option_order(spec).await
    }
    async fn place_option_order(&self, spec: &broker::OptionOrderSpec) -> BrokerResult<Placed> {
        self.desk.place_option_order(spec).await
    }
    async fn cancel_option_order(&self, order_id: i32) -> BrokerResult<String> {
        self.desk.cancel_option_order(order_id).await
    }
    async fn news_article(&self, provider: &str, article_id: &str) -> BrokerResult<broker::Story> {
        self.broker.news_article(provider, article_id).await
    }
}

pub type StartedPort = LinkPort;

pub const SCREEN_READ_BACK_MAX: std::time::Duration = std::time::Duration::from_secs(45);

pub fn start_link(cfg: LinkConfig) -> LinkPort {
    let (broker, desk) = broker::spawn_link(cfg);
    LinkPort { broker, desk }
}

pub const READ_LINK_OFFSET: i32 = 3;

pub const GATEWAY_STARTER_OFFSET: i32 = 100;

pub const CLIENT_OFFSETS: [i32; 4] = [0, 1, READ_LINK_OFFSET, GATEWAY_STARTER_OFFSET];

pub fn paper_read_link(env: &station_core::Env) -> (Broker, i32) {
    read_only_link(env, READ_LINK_OFFSET)
}

/// The once-a-day alert key's day: New York's, from 4:00 am (never the UTC
/// date, which turns over at 7 or 8 pm).
fn alert_day(now: DateTime<Utc>) -> String {
    calendar::scanner_day(now).to_string()
}

fn read_only_link(env: &station_core::Env, offset: i32) -> (Broker, i32) {
    let mut cfg = LinkConfig::from_env(env, Mode::Paper);
    cfg.client_id += offset;
    let id = cfg.client_id;
    let (broker, desk) = broker::spawn_link(cfg);
    drop(desk);
    (broker, id)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Intent {
    pub strategy: String,
    pub version: String,
    pub symbol: String,
    pub side: Side,
    pub shares: u32,
    pub kind: OrderKind,
    pub est_price: f64,
    pub stop: Option<f64>,
    pub sleeve: bool,
    pub slot: Option<f64>,
}

impl Intent {
    pub fn value(&self) -> f64 {
        self.shares as f64 * self.est_price
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Sent {
        order_ref: String,
        broker_order_id: i32,
        status: String,
    },
    Skipped {
        order_ref: String,
        reason: SkipReason,
        detail: String,
        passing: bool,
    },
    Unknown {
        order_ref: String,
        detail: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Previewed {
    Passed {
        order_ref: String,
        preview: Preview,
        est_cost: f64,
        notices: Vec<String>,
    },
    Refused {
        reason: SkipReason,
        detail: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct ManualFill {
    pub exec_id: String,
    pub order_ref: String,
    pub outcome: FillOutcome,
    pub reconcile: Option<Vec<String>>,
    pub halts: Vec<String>,
}

pub fn stop_ref(strategy: &str, session_day: chrono::NaiveDate, symbol: &str) -> String {
    format!(
        "{strategy}-{}-{}-STOP",
        session_day.format("%Y%m%d"),
        symbol.to_ascii_uppercase()
    )
}

pub fn order_ref(
    strategy: &str,
    session_day: chrono::NaiveDate,
    symbol: &str,
    side: Side,
) -> String {
    format!(
        "{strategy}-{}-{}-{}",
        session_day.format("%Y%m%d"),
        symbol.to_ascii_uppercase(),
        side.as_str()
    )
}

pub const ME: &str = "me";

pub const OWN_PER_DAY: u32 = 50;

pub fn own_ref(session_day: chrono::NaiveDate, symbol: &str, side: Side, n: u32) -> String {
    let base = order_ref(ME, session_day, symbol, side);
    if n <= 1 { base } else { format!("{base}-{n}") }
}

fn own_only(key: &BookKey, i: &Intent) -> Result<()> {
    if key.strategy != ME || i.strategy != ME {
        anyhow::bail!(
            "only the {ME} book's ticket numbers its orders ({} key, {} order)",
            key.strategy,
            i.strategy
        );
    }
    if matches!(i.kind, OrderKind::Stop(_)) {
        anyhow::bail!("a stop on its own is not sent from the ticket");
    }
    Ok(())
}

fn own_cap_words(i: &Intent) -> String {
    format!(
        "{OWN_PER_DAY} orders of {} {} today already: the most a day in one symbol and side",
        i.side,
        i.symbol.to_ascii_uppercase()
    )
}

fn own_unclear_words(list: &[(String, String)]) -> String {
    let each: Vec<String> = list.iter().map(|(r, s)| format!("{r}, {s}")).collect();
    format!(
        "An earlier order of this symbol and side today has no clear answer: look at Orders ({}).",
        each.join("; ")
    )
}

pub const UNSEEN: &str = "Preview again: the earlier order's warning was not shown.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OwnTick {
    No,
    Any,
    Shown(Vec<String>),
}

impl From<bool> for OwnTick {
    fn from(ticked: bool) -> Self {
        if ticked { OwnTick::Any } else { OwnTick::No }
    }
}

pub fn describe(i: &Intent, mode: Mode) -> String {
    let what = match i.kind {
        OrderKind::MarketOnOpen => "market on open".to_string(),
        OrderKind::Limit(p) => format!("limit ${p:.2}"),
        OrderKind::ExtendedLimit(p) => format!("limit ${p:.2}, extended hours"),
        OrderKind::Stop(p) => format!("stop ${p:.2}, good till cancelled"),
    };
    let stop = i
        .stop
        .map(|s| format!(", stop ${s:.2}"))
        .unwrap_or_default();
    format!(
        "{} ({mode}): {} {:.4} shares of {} = about ${:.2} ({what}{stop})",
        i.strategy,
        i.side,
        i.shares as f64,
        i.symbol,
        i.value()
    )
}

pub type Clock = Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>;

const RESTOP_PENDING: &str = "restop_pending";
const RESTOP_DONE: &str = "restop_done";
const SWITCH_SALE: &str = "switch_sale";
pub const SWITCH_DONE_BY: &str = "the switch";
const SWITCH_SALE_DONE: &str = "switch_sale_done";

const SLOT_SLACK: f64 = 1.0;

pub fn other(m: Mode) -> Mode {
    match m {
        Mode::Paper => Mode::Live,
        Mode::Live => Mode::Paper,
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Holding {
    pub positions: Vec<(String, f64)>,
    pub working: Vec<String>,
    pub problems: Vec<String>,
}

impl Holding {
    pub fn is_empty(&self) -> bool {
        self.positions.is_empty() && self.working.is_empty() && self.problems.is_empty()
    }

    pub fn shares(&self) -> String {
        self.positions
            .iter()
            .map(|(s, n)| format!("{n} {s}"))
            .collect::<Vec<_>>()
            .join(", ")
    }

    pub fn words(&self, mode: Mode) -> String {
        let mut out = vec![];
        if !self.positions.is_empty() {
            out.push(format!("holds {} in {mode}", self.shares()));
        }
        if !self.working.is_empty() {
            out.push(format!(
                "{} working: {}",
                if self.working.len() == 1 {
                    "an order".to_string()
                } else {
                    format!("{} orders", self.working.len())
                },
                self.working.join(", ")
            ));
        }
        out.extend(self.problems.iter().cloned());
        out.join("; ")
    }
}

#[derive(Debug)]
pub struct BookKey {
    strategy: String,
}

impl BookKey {
    pub fn strategy(&self) -> &str {
        &self.strategy
    }
}

pub struct Engine<P: OrderPort, M: Messenger> {
    root: PathBuf,
    pub store: Arc<Store>,
    port: P,
    messenger: M,
    system: std::sync::RwLock<SystemSettings>,
    mode: Mode,
    clock: Clock,
    /// How long an order may be missing from every broker record before
    /// `sync` calls it gone (a send in flight is not yet listed anywhere).
    pub gone_after: chrono::Duration,
    pub commission_after: chrono::Duration,
    claimed: std::sync::Mutex<std::collections::BTreeSet<String>>,
    marks: std::sync::Mutex<std::collections::BTreeMap<String, f64>>,
    last_reconcile: std::sync::Mutex<Vec<String>>,
    last_others: std::sync::Mutex<reconcile::OthersHeld>,
    read_back: tokio::sync::Mutex<()>,
    own_send: tokio::sync::Mutex<()>,
    runs_waiting: std::sync::atomic::AtomicUsize,
    last_read_back: std::sync::Mutex<Option<LastReadBack>>,
    unbooked: std::sync::Mutex<Option<std::collections::BTreeSet<String>>>,
    pub confirm_after: std::time::Duration,
    #[allow(clippy::type_complexity)]
    last_link: std::sync::Mutex<Option<(DateTime<Utc>, Result<String, String>)>>,
    reconcile_previews: std::sync::Mutex<std::collections::BTreeMap<String, reconcile::Previewed>>,
    own_steps: std::sync::Mutex<std::collections::BTreeSet<String>>,
    option_previews: std::sync::Mutex<std::collections::BTreeMap<String, options::PreviewRecord>>,
    seal_check: tokio::sync::Mutex<()>,
    option_fix: std::sync::Mutex<()>,
    last_option_compare: std::sync::Mutex<Vec<String>>,
    option_seen: std::sync::Mutex<std::collections::BTreeMap<i64, String>>,
}

type LastReadBack = (std::time::Instant, String, Result<(), String>, String);

pub const MIN_FREE_FOR_ENTRY: u64 = 256 * 1024 * 1024;

pub fn free_bytes(path: &std::path::Path) -> Result<u64> {
    let v = rustix::fs::statvfs(path)?;
    Ok(v.f_bavail.saturating_mul(v.f_frsize))
}

#[derive(Debug, Clone, PartialEq)]
pub struct ReadBack {
    pub at: Option<String>,
    pub problem: Option<String>,
    pub ran_now: bool,
}

struct Checked {
    spec: OrderSpec,
    preview: Preview,
    allowance: Option<i64>,
    notices: Vec<String>,
}

struct Refusal(SkipReason, String, bool);

fn refuse<T>(r: SkipReason, d: impl Into<String>) -> Result<T, Refusal> {
    Err(Refusal(r, d.into(), false))
}

fn refuse_passing<T>(r: SkipReason, d: impl Into<String>) -> Result<T, Refusal> {
    Err(Refusal(r, d.into(), true))
}

fn no_answer(e: &BrokerError) -> bool {
    matches!(
        e,
        BrokerError::Timeout(_) | BrokerError::NotConnected(_) | BrokerError::LinkClosed
    )
}

pub fn load_settings(root: &Path, store: &Store) -> Result<(Settings, Option<String>)> {
    let last = store.last_good("config/system.yaml")?;
    let (s, why) = Settings::load_or_last_good(root, last.as_ref().map(|x| x.0.as_str()))?;
    let system = match &why {
        None => {
            if let Ok(t) = std::fs::read_to_string(root.join("config/system.yaml")) {
                let _ = store.save_last_good("config/system.yaml", &t);
            }
            None
        }
        Some(e) => Some(format!(
            "config/system.yaml cannot be read ({e}); the last copy that read cleanly, saved {}, is in use until it is fixed",
            last.map(|x| x.1).unwrap_or_default()
        )),
    };
    let research = station_core::ResearchSettings::read(root).err();
    let research = research.map(|e| {
        format!("config/research.yaml cannot be read ({e:#}); no research starts until it is fixed")
    });
    let said: Vec<String> = [system, research].into_iter().flatten().collect();
    Ok((s, (!said.is_empty()).then(|| said.join("; "))))
}

fn effective_settings(
    root: &std::path::Path,
    store: &Store,
    file: &SystemSettings,
) -> Result<(SystemSettings, Vec<String>)> {
    let old = station_core::ScreenOverrides::path(root);
    let leftover = if old.exists() {
        match station_core::ScreenOverrides::load_file(root) {
            Ok(o) => Some(o),
            Err(e) => {
                eprintln!(
                    "config/limits.yaml is there but does not read ({e:#}); not moved into the store, and not used"
                );
                None
            }
        }
    } else {
        None
    };
    if let Some(o) = leftover {
        let mut seeded = file.clone();
        o.apply(&mut seeded);
        let rows = station_core::ScreenOverrides::rows_of(&seeded);
        let have: std::collections::BTreeSet<String> =
            store.limit_settings()?.into_iter().map(|r| r.0).collect();
        let rows: Vec<_> = rows.into_iter().filter(|r| !have.contains(&r.0)).collect();
        store.seed_limit_settings(&rows, "config/limits.yaml (moved into the store by Fix 6)")?;
        std::fs::rename(&old, old.with_extension("yaml.moved-into-store"))?;
    }
    let sealed_before = store.seal()?.is_some();
    let seeded = store.seed_limit_settings(
        &station_core::ScreenOverrides::rows_of(file),
        "config/system.yaml (first start of this strategy's row)",
    )?;
    if !seeded.is_empty() && sealed_before {
        seal::reseal(
            root,
            store,
            "a strategy's first row, seeded from config/system.yaml",
        )?;
    }
    let rows = store.limit_settings()?;
    let mut over = station_core::ScreenOverrides::from_rows(
        rows.iter().map(|r| (r.0.as_str(), r.1.as_str())),
    )?;
    // Live autonomy: only from the signed mode rows (modes.rs); the file's
    // live line is never taken.
    let (modes, _) = modes::read(root, store)?;
    over.autonomy_live = modes
        .iter()
        .map(|(k, r)| (k.clone(), r.live_autonomy))
        .collect();
    let mut s = file.clone();
    over.apply(&mut s);
    let said = if sealed_before { seeded } else { vec![] };
    Ok((s, said))
}

impl<P: OrderPort, M: Messenger> Engine<P, M> {
    pub fn new(
        settings: &Settings,
        switch: &LiveSwitch,
        store: Arc<Store>,
        port: P,
        messenger: M,
        clock: Clock,
    ) -> Result<Self> {
        if switch.mode == Mode::Paper {
            store.seed_books(Mode::Paper, &settings.system.paper_money)?;
        }
        let (system, seeded) = effective_settings(&settings.root, &store, &settings.system)?;
        let engine = Self {
            root: settings.root.clone(),
            store,
            port,
            messenger,
            system: std::sync::RwLock::new(system),
            mode: switch.mode,
            clock,
            gone_after: chrono::Duration::minutes(2),
            commission_after: chrono::Duration::minutes(10),
            claimed: Default::default(),
            marks: Default::default(),
            last_reconcile: Default::default(),
            last_others: Default::default(),
            read_back: tokio::sync::Mutex::new(()),
            own_send: tokio::sync::Mutex::new(()),
            runs_waiting: Default::default(),
            last_read_back: Default::default(),
            unbooked: Default::default(),
            confirm_after: std::time::Duration::from_secs(5),
            last_link: Default::default(),
            reconcile_previews: Default::default(),
            own_steps: Default::default(),
            option_previews: Default::default(),
            seal_check: tokio::sync::Mutex::new(()),
            option_fix: std::sync::Mutex::new(()),
            last_option_compare: Default::default(),
            option_seen: Default::default(),
        };
        if let Some(m) = &switch.mismatch {
            engine.alert("system", &format!("Live switch mismatch: {m}"));
        }
        engine.say_seeded(&seeded);
        Ok(engine)
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn strategy_mode(&self, strategy: &str) -> Result<Mode> {
        let (rows, bad) = modes::read(&self.root, &self.store)?;
        for (b, why) in bad {
            let day = alert_day((self.clock)());
            let (kind, text) = match why {
                modes::Why::Unsigned => (
                    "mode_unsigned",
                    format!(
                        "{b}'s mode row in the store does not carry the program's signature (written around the program, or a new seal key): it is paper and on alerts until set again on the screen"
                    ),
                ),
                modes::Why::Older => (
                    "mode_older",
                    format!(
                        "{b}'s mode row in the store is not the one last set (an older copy of the store was put back?): it is paper and on alerts until you set it again on Strategies"
                    ),
                ),
            };
            if self.note_once(&b, kind, &format!("{b}-{day}"), &text)? {
                self.alert(&b, &text);
            }
        }
        Ok(modes::mode_of(&rows, strategy))
    }

    pub fn check_live_marks(&self) -> Option<String> {
        let _ = modes::upgrade_marks(&self.root);
        let problem = modes::marks_problem(&self.root, &self.store)?;
        let fixed = modes::repair_marks(&self.root).ok().flatten();
        let text = match &fixed {
            Some(how) => format!("{problem} ({how})."),
            None => format!("{problem}."),
        };
        let day = alert_day((self.clock)());
        if self
            .note_once("system", "live_marks", &format!("{day}-{problem}"), &text)
            .unwrap_or(false)
        {
            self.alert("system", &format!("LIVE MODES: {text}"));
        }
        Some(text)
    }

    pub async fn own_trade(&self, strategy: &str, symbol: &str, by: &str) -> Result<String> {
        if self.mode != Mode::Live {
            anyhow::bail!("only on the live side: your own trades are in the live account");
        }
        let sym = symbol.trim().to_ascii_uppercase();
        let _one = self.action_lock().await?;
        self.sync_held_until(Some(std::time::Instant::now() + SCREEN_READ_BACK_MAX))
            .await
            .context("the broker could not be read back first; nothing changed")?;
        let held = self.port.positions().await.map_err(|e| {
            anyhow::anyhow!("the broker's positions could not be read ({e}); nothing changed")
        })?;
        let account = reconcile::fund_shares_in(&held, &sym);
        let base = self.store.live_baseline()?.context(
            "your own shares were never read (no first live read-back yet); nothing changed",
        )?;
        let own = base.get(&sym).copied().unwrap_or(0.0);
        let books: f64 = self
            .store
            .all_positions(Mode::Live)?
            .iter()
            .filter(|(_, s, _)| *s == sym)
            .map(|(_, _, sh)| sh)
            .sum();
        let gap = account - own - books;
        if gap.abs() < 1e-6 {
            anyhow::bail!(
                "the live books and the broker agree in {sym} (the account {account}, your own {own}, the books {books}): nothing to change"
            );
        }
        if let Some(why) = self.unread_in(&sym).await? {
            anyhow::bail!("{why}; nothing changed");
        }
        let new = own + gap;
        if new < -1e-6 {
            anyhow::bail!(
                "that would make your own {sym} {new}: below zero, so the {} shares gone are a book's, not yours. Book it on Missed fill (LIVE) or check your IBKR app; nothing changed",
                -gap
            );
        }
        let words = format!(
            "your own {sym} in the live account: {own} to {new} ({} {} in your IBKR app; that was my own trade, from {strategy}'s live book)",
            if gap > 0.0 { "you bought" } else { "you sold" },
            gap.abs()
        );
        let was_halted = !self.store.halts(Some(strategy), Mode::Live)?.is_empty();
        self.store
            .set_own_shares(&sym, new, by, &format!("{own}"), &words)?;
        if let Err(e) = self
            .sync_held_until(Some(std::time::Instant::now() + SCREEN_READ_BACK_MAX))
            .await
        {
            return Ok(format!(
                "{words}. The read-back after it could not run ({e:#}); the halt clears at the next one if they agree"
            ));
        }
        let still: Vec<String> = self
            .store
            .halts(Some(strategy), Mode::Live)?
            .iter()
            .map(|h| h.detail.clone())
            .collect();
        let differs: Vec<String> = self
            .last_reconcile()
            .into_iter()
            .filter(|m| m.starts_with(&format!("{sym}:")))
            .collect();
        Ok(if !still.is_empty() {
            format!("{words}. {strategy} is still halted: {}", still.join("; "))
        } else if was_halted {
            format!("{words}. {strategy} is no longer halted.")
        } else if differs.is_empty() {
            format!("{words}. The books and the broker agree in {sym}.")
        } else {
            format!("{words}. Still differs: {}", differs.join("; "))
        })
    }

    async fn unread_in(&self, sym: &str) -> Result<Option<String>> {
        for o in self
            .store
            .orders_with_status(self.mode, &["gone", "unknown", "filled", "sending"])?
        {
            if o.symbol != sym {
                continue;
            }
            let booked: f64 = self
                .store
                .fills(self.mode, &o.order_ref)?
                .iter()
                .map(|f| f.shares)
                .sum();
            if booked + 1e-9 < o.shares {
                return Ok(Some(format!(
                    "{}'s {} ({}) may have a fill not read: book it on Missed fill (LIVE) first",
                    o.strategy, o.order_ref, o.status
                )));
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
                return Ok(Some(format!(
                    "a fill in {sym} ({}) waits for its commission: look again in a minute",
                    e.order_ref
                )));
            }
        }
        Ok(None)
    }

    pub fn mode_rows(&self) -> Result<std::collections::BTreeMap<String, modes::ModeRow>> {
        Ok(modes::read(&self.root, &self.store)?.0)
    }

    pub fn set_strategy_mode(&self, strategy: &str, mode: Mode, by: &str) -> Result<String> {
        let rows = self.mode_rows()?;
        let before = modes::mode_of(&rows, strategy);
        let live_aut = match (mode, strategy) {
            (Mode::Live, "me") => Autonomy::Auto,
            (Mode::Live, _) => Autonomy::Alerts,
            _ => modes::live_autonomy_of(&rows, strategy),
        };
        let at = store::now();
        let sig = modes::sign(&self.root, strategy, mode, live_aut, &at)?;
        if mode == Mode::Live {
            let mut m = std::collections::BTreeMap::new();
            m.insert(strategy.to_string(), 0.0);
            self.store.seed_books(Mode::Live, &m)?;
        }
        let words = format!(
            "{strategy}: {mode}{}",
            if mode == Mode::Live {
                format!(", live autonomy {}", live_aut.as_str())
            } else {
                String::new()
            }
        );
        self.store.set_mode_row(
            strategy,
            mode,
            live_aut.as_str(),
            &sig,
            &at,
            by,
            &format!("mode.{strategy}"),
            before.as_str(),
            &words,
        )?;
        modes::mark(&self.root, strategy, &sig)?;
        self.reload(&self.system())?;
        Ok(words)
    }

    pub fn set_live_book_money(&self, strategy: &str, money: f64, by: &str) -> Result<(f64, f64)> {
        if !money.is_finite() || money < 0.0 {
            anyhow::bail!("money: $0 or more");
        }
        self.store.set_book_money(strategy, Mode::Live, money, by)
    }

    pub fn set_live_autonomy(&self, strategy: &str, a: Autonomy, by: &str) -> Result<String> {
        if a == Autonomy::Approve {
            anyhow::bail!("approve is not ready: nothing reads a YES yet");
        }
        let rows = self.mode_rows()?;
        let mode = modes::mode_of(&rows, strategy);
        let before = modes::live_autonomy_of(&rows, strategy);
        if before == a {
            return Ok(String::new());
        }
        let at = store::now();
        let sig = modes::sign(&self.root, strategy, mode, a, &at)?;
        let words = format!(
            "{strategy} live autonomy: {} to {}",
            before.as_str(),
            a.as_str()
        );
        self.store.set_mode_row(
            strategy,
            mode,
            a.as_str(),
            &sig,
            &at,
            by,
            &format!("autonomy_live.{strategy}"),
            before.as_str(),
            &words,
        )?;
        modes::mark(&self.root, strategy, &sig)?;
        self.reload(&self.system())?;
        Ok(words)
    }

    fn system(&self) -> SystemSettings {
        self.system.read().expect("system").clone()
    }

    pub fn reload(&self, fresh: &SystemSettings) -> Result<()> {
        let (eff, seeded) = effective_settings(&self.root, &self.store, fresh)?;
        {
            let mut s = self.system.write().expect("system");
            s.limits = eff.limits;
            s.autonomy = eff.autonomy;
        }
        self.say_seeded(&seeded);
        Ok(())
    }

    fn say_seeded(&self, seeded: &[String]) {
        if seeded.is_empty() {
            return;
        }
        let rows = self.store.limit_settings().unwrap_or_default();
        let words: Vec<String> = seeded
            .iter()
            .map(|k| {
                let v = rows
                    .iter()
                    .find(|r| &r.0 == k)
                    .map(|r| r.1.clone())
                    .unwrap_or_default();
                format!("{k} = {v}")
            })
            .collect();
        self.alert(
            "system",
            &format!(
                "New in the store, from config/system.yaml (a strategy seen for the first time): {}. Change them on the Limits page.",
                words.join("; ")
            ),
        );
    }

    pub fn reseal(&self, why: &str) -> Result<()> {
        seal::reseal(&self.root, &self.store, why)
    }

    pub async fn check_store_seal(&self) -> Result<Option<String>> {
        let _one = self.seal_check.lock().await;
        let mut found = seal::check(&self.root, &self.store)?;
        if matches!(found, seal::Check::Outside(_)) {
            // A writer of the program reseals just after it writes: look
            // again before calling it a change from outside.
            tokio::time::sleep(self.confirm_after.min(std::time::Duration::from_secs(3))).await;
            found = seal::check(&self.root, &self.store)?;
        }
        match found {
            seal::Check::Same => Ok(None),
            seal::Check::Adopted { fresh_store } => {
                let sealed_before = !self
                    .store
                    .query_json(
                        "SELECT id FROM changes WHERE what IN ('store_seal', 'store_outside_change') LIMIT 1",
                        &[],
                    )?
                    .is_empty();
                if sealed_before {
                    let text = "The store's seal key (data/seal.key) and its seal were both gone, though this store was sealed before: the limits, autonomy and password could not be checked against anything. They were taken as found and sealed again; check them on the Limits page and Setup.".to_string();
                    self.alert("system", &text);
                    let _ = self.store.insert_note(
                        "system",
                        self.mode,
                        "store_outside_change",
                        "",
                        &text,
                    );
                    self.store.insert_change(
                        "store_outside_change",
                        "",
                        &text,
                        "the program (store check)",
                    )?;
                    self.reseal("after the seal key and the seal were both removed")?;
                    return Ok(Some(text));
                }
                self.reseal("first seal of the store")?;
                self.store.insert_change(
                    "store_seal",
                    "",
                    "the store's limits, autonomy and password are sealed as they are now; a change made around the program will be said",
                    "the program (store check)",
                )?;
                if fresh_store {
                    let text = "The store has no seal, but this machine has had one: data/station.db looks new or restored from a copy. Its limits, autonomy and password were taken as found; check them on the Limits page and Setup.".to_string();
                    self.alert("system", &text);
                    let _ = self.store.insert_note(
                        "system",
                        self.mode,
                        "store_outside_change",
                        "",
                        &text,
                    );
                    return Ok(Some(text));
                }
                Ok(None)
            }
            seal::Check::KeyLost(diff) => {
                let text = format!(
                    "The store's seal key (data/seal.key) was missing and was made again, so the seal could not be checked. {} Check the Limits page and Setup.",
                    if diff.is_empty() {
                        "Nothing differs from the last sealed copy.".to_string()
                    } else {
                        format!("Different from the last sealed copy: {}.", diff.join("; "))
                    }
                );
                self.alert("system", &text);
                let _ =
                    self.store
                        .insert_note("system", self.mode, "store_outside_change", "", &text);
                self.store.insert_change(
                    "store_outside_change",
                    "",
                    &text,
                    "the program (store check)",
                )?;
                self.reseal("after the seal key was made again")?;
                Ok(Some(text))
            }
            seal::Check::Outside(diff) => {
                let text = format!(
                    "The store was changed around the program (not on the Limits page or Setup): {}. In effect now; change it back on the Limits page or Setup if it was not you.",
                    diff.join("; ")
                );
                self.alert("system", &text);
                let _ =
                    self.store
                        .insert_note("system", self.mode, "store_outside_change", "", &text);
                self.store.insert_change(
                    "store_outside_change",
                    "",
                    &text,
                    "the program (store check)",
                )?;
                self.reseal("after an outside change was said")?;
                Ok(Some(text))
            }
        }
    }

    pub fn settings_now(&self) -> SystemSettings {
        self.system()
    }

    pub fn file_differences(&self, file: &SystemSettings) -> Vec<String> {
        let now = self.system();
        let mut out = vec![];
        for (k, l) in &file.limits {
            if let Some(n) = now.limits.get(k)
                && n != l
            {
                out.push(format!(
                    "config/system.yaml says {k} ${} per order, ${} per day; in effect: ${} and ${} (set on the Limits page; a file edit does not change them)",
                    l.per_order, l.per_day, n.per_order, n.per_day
                ));
            }
        }
        for (k, a) in &file.autonomy {
            let n = now.autonomy_for(k, Mode::Paper);
            if n != a.paper && now.autonomy.contains_key(k) {
                out.push(format!(
                    "config/system.yaml says {k} paper {}; in effect: {} (set on the Limits page; a file edit does not change it)",
                    a.paper.as_str(),
                    n.as_str()
                ));
            }
        }
        out
    }

    pub fn change_limits(
        &self,
        limits: &std::collections::BTreeMap<String, station_core::Limits>,
        autonomy_paper: &std::collections::BTreeMap<String, Autonomy>,
        by: &str,
    ) -> Result<Vec<String>> {
        let before = self.system();
        let mut rows = vec![];
        let mut words = vec![];
        for (k, l) in limits {
            if !(l.per_order.is_finite() && l.per_day.is_finite())
                || l.per_order <= 0.0
                || l.per_day <= 0.0
                || l.per_order > l.per_day
            {
                anyhow::bail!(
                    "{k}: limits must be above $0, the per-order one not over the per-day one"
                );
            }
            let old = before.limits.get(k);
            if old == Some(l) {
                continue;
            }
            let was = old
                .map(|o| format!("{k}: ${} per order, ${} per day", o.per_order, o.per_day))
                .unwrap_or_else(|| format!("{k}: none"));
            let now = format!("{k}: ${} per order, ${} per day", l.per_order, l.per_day);
            rows.push((
                format!("limits.{k}"),
                serde_json::to_string(l)?,
                "limits".to_string(),
                was,
                now.clone(),
            ));
            words.push(now);
        }
        for (k, a) in autonomy_paper {
            if *a == Autonomy::Approve {
                anyhow::bail!(
                    "{k}: approve cannot be picked yet: nothing reads a Telegram YES until the live Gateway step, so every entry would wait for ever"
                );
            }
            let old = before.autonomy_for(k, Mode::Paper);
            if old == *a {
                continue;
            }
            let now = format!("{k} paper: {}", a.as_str());
            rows.push((
                format!("autonomy_paper.{k}"),
                serde_json::to_string(a)?,
                "autonomy".to_string(),
                format!("{k} paper: {}", old.as_str()),
                now.clone(),
            ));
            words.push(now);
        }
        if !rows.is_empty() {
            self.store.set_limit_settings(&rows, by)?;
            self.reseal("a change on the Limits page")?;
            self.reload(&before)?;
        }
        Ok(words)
    }

    pub fn exclusions(&self) -> Result<(Exclusions, Option<String>)> {
        match Exclusions::load_text(&self.root) {
            Ok((x, text)) => {
                let _ = self.store.save_last_good("config/exclusions.yaml", &text);
                Ok((x, None))
            }
            Err(e) => {
                let Some((text, at)) = self.store.last_good("config/exclusions.yaml")? else {
                    return Err(e);
                };
                let x = Exclusions::parse(&text)?;
                let why = format!(
                    "config/exclusions.yaml cannot be read ({e:#}); the last copy that read cleanly, saved {at}, is in use until it is fixed"
                );
                let day = alert_day((self.clock)());
                if self
                    .note_once(
                        "system",
                        "settings_fallback",
                        &format!("exclusions-{day}-{e}"),
                        &why,
                    )
                    .unwrap_or(false)
                {
                    self.alert("system", &why);
                }
                Ok((x, Some(why)))
            }
        }
    }

    pub fn set_book_money(&self, key: &BookKey, money: f64, by: &str) -> Result<(f64, f64)> {
        if !(money.is_finite() && money > 0.0) {
            anyhow::bail!("the book's money must be above $0");
        }
        self.store
            .set_book_money(&key.strategy, self.mode, money, by)
    }

    pub fn now(&self) -> chrono::DateTime<chrono::Utc> {
        (self.clock)()
    }

    pub fn add_allowance(
        &self,
        strategy: &str,
        symbol: &str,
        how: &str,
        by: &str,
    ) -> Result<(i64, String, String)> {
        let sym = symbol.trim().to_ascii_uppercase();
        let (x, _) = self.exclusions()?;
        let Some(item) = x.blocking(&sym) else {
            anyhow::bail!("{sym} is on no exclusion list that is on now; nothing to allow");
        };
        let ends = calendar::allowance_end((self.clock)())
            .context("no trading calendar for the next session")?;
        let ends_s = ends.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let name = item.name.clone();
        let id = self.store.add_allowance(
            strategy,
            self.mode,
            &sym,
            &ends_s,
            (self.clock)(),
            (
                "allowance",
                "",
                &format!(
                    "{strategy} may trade {sym} once in {} (on \"{name}\"), until {}: {how} (allowance id {{id}})",
                    self.mode,
                    calendar::ny(ends).0
                ),
                by,
            ),
        )?;
        Ok((id, name, ends_s))
    }

    pub fn revoke_allowance(&self, id: i64, why: &str, by: &str) -> Result<bool> {
        self.store.revoke_allowance(id, why, by)
    }

    pub fn accounts_reported(&self) -> usize {
        self.port.accounts_reported()
    }

    pub async fn link_ok(&self) -> Result<String, String> {
        let r = self.port.account().await.map_err(|e| e.to_string());
        *self.last_link.lock().expect("last_link") = Some(((self.clock)(), r.clone()));
        r
    }

    pub fn last_link(&self) -> Option<(DateTime<Utc>, Result<String, String>)> {
        self.last_link.lock().expect("last_link").clone()
    }

    pub fn reset_link(&self) {
        self.port.reset()
    }

    pub async fn connect_check(&self) -> Result<(usize, usize)> {
        self.sync().await
    }

    #[cfg(any(test, feature = "paper-tests"))]
    pub fn port(&self) -> &P {
        &self.port
    }

    pub fn last_reconcile(&self) -> Vec<String> {
        self.last_reconcile.lock().expect("reconcile").clone()
    }

    pub fn read_back_at(&self) -> Option<String> {
        self.last_read_back
            .lock()
            .expect("read back")
            .as_ref()
            .map(|x| x.1.clone())
    }

    pub fn last_others(&self) -> Vec<(String, String)> {
        self.last_others
            .lock()
            .expect("others")
            .iter()
            .map(|(s, o)| (s.clone(), reconcile::others_line(self.mode, s, o)))
            .collect()
    }

    pub fn claim(&self, strategy: &str) -> Result<BookKey> {
        let mut c = self.claimed.lock().expect("claimed");
        if !c.insert(strategy.to_string()) {
            anyhow::bail!("the {strategy} book's key was already handed out");
        }
        Ok(BookKey {
            strategy: strategy.to_string(),
        })
    }

    pub fn set_marks(&self, marks: &std::collections::BTreeMap<String, f64>) {
        let mut m = self.marks.lock().expect("marks");
        for (k, v) in marks {
            if v.is_finite() && *v > 0.0 {
                m.insert(k.to_ascii_uppercase(), *v);
            }
        }
    }

    fn sleeve_borrowing(&self, strategy: &str) -> Option<(f64, Vec<String>)> {
        match self.system().borrow.get(strategy)? {
            station_core::Borrow::SleeveSlots => {
                let system = self.system();
                let b = system.bot1.as_ref()?;
                let tickers = b
                    .sleeves
                    .iter()
                    .filter(|s| s.enabled)
                    .map(|s| {
                        b.trade_as
                            .get(&s.ticker)
                            .unwrap_or(&s.ticker)
                            .to_ascii_uppercase()
                    })
                    .collect();
                Some((b.slot?, tickers))
            }
        }
    }

    fn mark(&self, symbol: &str) -> Option<f64> {
        self.marks
            .lock()
            .expect("marks")
            .get(&symbol.to_ascii_uppercase())
            .copied()
    }

    pub async fn daily_bars(
        &self,
        symbol: &str,
        days: u32,
        purpose: &str,
    ) -> Result<Vec<station_core::Bar>> {
        let bars = self.port.daily_bars(symbol, days).await;
        let line = serde_json::json!({
            "at": Utc::now().to_rfc3339(),
            "source": "ibkr",
            "symbol": symbol,
            "days": days,
            "purpose": purpose,
            "first": bars.as_ref().ok().and_then(|b| b.first()).map(|b| b.date.to_string()),
            "last": bars.as_ref().ok().and_then(|b| b.last()).map(|b| b.date.to_string()),
            "bars": bars.as_ref().map(|b| b.len()).unwrap_or(0),
            "error": bars.as_ref().err().map(|e| e.to_string()),
        });
        let dir = self.root.join("logs").join(self.mode.to_string());
        std::fs::create_dir_all(&dir)?;
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("bars_log.jsonl"))?;
        writeln!(f, "{line}")?;
        Ok(bars?)
    }

    pub async fn adjusted_daily_bars(
        &self,
        symbol: &str,
        span: broker::BarSpan,
        purpose: &str,
    ) -> Result<Vec<station_core::Bar>> {
        let bars = self.port.adjusted_daily_bars(symbol, span).await;
        self.log_bars(
            symbol,
            &format!("{span:?}"),
            "ibkr adjusted_last",
            purpose,
            &bars,
        )?;
        Ok(bars?)
    }

    pub async fn history_bars(
        &self,
        symbol: &str,
        size: broker::BarSize,
        span: broker::Span,
        purpose: &str,
    ) -> Result<Vec<broker::TimedBar>> {
        let bars = self.port.history_bars(symbol, size, span).await;
        let at = |b: &broker::TimedBar| match b.at {
            broker::BarTime::Day(d) => d.to_string(),
            broker::BarTime::At(t) => DateTime::from_timestamp(t, 0)
                .map(|t| t.to_rfc3339())
                .unwrap_or_else(|| t.to_string()),
        };
        let line = serde_json::json!({
            "at": Utc::now().to_rfc3339(),
            "source": "ibkr",
            "symbol": symbol,
            "size": size.sent(),
            "span": span.sent(),
            "purpose": purpose,
            "first": bars.as_ref().ok().and_then(|b| b.first()).map(at),
            "last": bars.as_ref().ok().and_then(|b| b.last()).map(at),
            "bars": bars.as_ref().map(|b| b.len()).unwrap_or(0),
            "error": bars.as_ref().err().map(|e| e.to_string()),
        });
        let dir = self.root.join("logs").join(self.mode.to_string());
        std::fs::create_dir_all(&dir)?;
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("bars_log.jsonl"))?;
        writeln!(f, "{line}")?;
        Ok(bars?)
    }

    fn log_bars(
        &self,
        symbol: &str,
        span: &str,
        source: &str,
        purpose: &str,
        bars: &BrokerResult<Vec<station_core::Bar>>,
    ) -> Result<()> {
        let line = serde_json::json!({
            "at": Utc::now().to_rfc3339(),
            "source": source,
            "symbol": symbol,
            "span": span,
            "purpose": purpose,
            "first": bars.as_ref().ok().and_then(|b| b.first()).map(|b| b.date.to_string()),
            "last": bars.as_ref().ok().and_then(|b| b.last()).map(|b| b.date.to_string()),
            "bars": bars.as_ref().map(|b| b.len()).unwrap_or(0),
            "error": bars.as_ref().err().map(|e| e.to_string()),
        });
        let dir = self.root.join("logs").join(self.mode.to_string());
        std::fs::create_dir_all(&dir)?;
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("bars_log.jsonl"))?;
        writeln!(f, "{line}")?;
        Ok(())
    }

    fn alert(&self, strategy: &str, text: &str) {
        if let Err(e) = self.messenger.send(text) {
            let _ = self.store.insert_note(
                strategy,
                self.mode,
                "alert_not_sent",
                "",
                &format!("{text} [not sent: {e}]"),
            );
        } else {
            let _ = self
                .store
                .insert_note(strategy, self.mode, "alert", "", text);
        }
    }

    pub async fn submit(&self, key: &BookKey, i: &Intent) -> Result<Outcome> {
        self.submit_with(key, i, false, false).await
    }

    pub async fn submit_own(
        &self,
        key: &BookKey,
        i: &Intent,
        unclear_ok: impl Into<OwnTick>,
    ) -> Result<Outcome> {
        own_only(key, i)?;
        let tick = unclear_ok.into();
        let _one = self.own_send.lock().await;
        let unclear = self.own_unclear_list(&i.symbol, i.side)?;
        if !unclear.is_empty() {
            let refused = match &tick {
                OwnTick::No => Some(own_unclear_words(&unclear)),
                OwnTick::Any => None,
                OwnTick::Shown(seen) => unclear
                    .iter()
                    .any(|(r, _)| !seen.contains(r))
                    .then(|| format!("{UNSEEN} {}", own_unclear_words(&unclear))),
            };
            if let Some(detail) = refused {
                return self.own_refused(i, SkipReason::WorkingOrder, detail);
            }
        }
        self.submit_with(key, i, false, true).await
    }

    pub async fn preview_own(&self, key: &BookKey, i: &Intent) -> Result<Previewed> {
        own_only(key, i)?;
        let now = (self.clock)();
        let day = calendar::session_day(now);
        let (r, n) = match day {
            Some(d) => match self.next_own(d, &i.symbol, i.side)? {
                Some(x) => x,
                None => {
                    return Ok(Previewed::Refused {
                        reason: SkipReason::WorkingOrder,
                        detail: own_cap_words(i),
                    });
                }
            },
            None => (format!("{ME}-nodate-{}-{}", i.symbol, i.side), 1),
        };
        Ok(
            match self.checks(i, &r, now, day, true, false, None, true).await {
                Ok(c) => {
                    let mut notices = c.notices;
                    if n > 1 {
                        notices.push(format!(
                            "This order's reference is {r}: your order {n} of {} {} today.",
                            i.side,
                            i.symbol.to_ascii_uppercase()
                        ));
                    }
                    notices.extend(self.own_working_words(i)?);
                    if let Some(u) = self.own_unclear(&i.symbol, i.side)? {
                        notices.push(u);
                    }
                    Previewed::Passed {
                        order_ref: r,
                        preview: c.preview,
                        est_cost: station_core::CostModel::ibkr_pro()
                            .cost(i.shares as f64, i.est_price),
                        notices,
                    }
                }
                Err(Refusal(reason, detail, _)) => Previewed::Refused { reason, detail },
            },
        )
    }

    fn next_own(
        &self,
        d: chrono::NaiveDate,
        symbol: &str,
        side: Side,
    ) -> Result<Option<(String, u32)>> {
        for n in 1..=OWN_PER_DAY {
            let r = own_ref(d, symbol, side, n);
            if self.store.order_by_ref(self.mode, &r)?.is_none() {
                return Ok(Some((r, n)));
            }
        }
        Ok(None)
    }

    pub fn own_unclear(&self, symbol: &str, side: Side) -> Result<Option<String>> {
        let list = self.own_unclear_list(symbol, side)?;
        Ok((!list.is_empty()).then(|| own_unclear_words(&list)))
    }

    pub fn own_unclear_refs(&self, symbol: &str, side: Side) -> Result<Vec<String>> {
        Ok(self
            .own_unclear_list(symbol, side)?
            .into_iter()
            .map(|(r, _)| r)
            .collect())
    }

    fn own_unclear_list(&self, symbol: &str, side: Side) -> Result<Vec<(String, String)>> {
        let Some(d) = calendar::session_day((self.clock)()) else {
            return Ok(vec![]);
        };
        let mut out = vec![];
        for n in 1..=OWN_PER_DAY {
            let r = own_ref(d, symbol, side, n);
            match self.store.order_by_ref(self.mode, &r)? {
                Some(o) if o.strategy == ME && (o.status == "unknown" || o.status == "sending") => {
                    out.push((r, o.status));
                }
                Some(_) => {}
                None => break,
            }
        }
        Ok(out)
    }

    fn own_working_words(&self, i: &Intent) -> Result<Vec<String>> {
        let sym = i.symbol.to_ascii_uppercase();
        let working: Vec<_> = self
            .store
            .orders_with_status(self.mode, &["working"])?
            .into_iter()
            .filter(|o| {
                o.strategy == ME && o.symbol == sym && o.side == i.side && o.order_type != "STP"
            })
            .collect();
        if working.is_empty() {
            return Ok(vec![]);
        }
        let words: Vec<String> = working
            .iter()
            .map(|o| {
                let how = match (o.order_type.as_str(), o.limit_price) {
                    ("LMT", Some(p)) => format!("LIMIT {p:.2}"),
                    ("MOO", _) => "MARKET ON OPEN".to_string(),
                    (t, _) => t.to_string(),
                };
                format!("{} {} {} {how}", o.side, o.shares, o.symbol)
            })
            .collect();
        let nth = match working.len() + 1 {
            2 => "a second order".to_string(),
            3 => "a third order".to_string(),
            n => format!("order {n} working at once"),
        };
        Ok(vec![format!(
            "You already have {} working: this is {nth}.",
            words.join(" and ")
        )])
    }

    fn own_refused(&self, i: &Intent, reason: SkipReason, detail: String) -> Result<Outcome> {
        let r = match calendar::session_day((self.clock)()) {
            Some(d) => match self.next_own(d, &i.symbol, i.side)? {
                Some((r, _)) => r,
                None => own_ref(d, &i.symbol, i.side, OWN_PER_DAY + 1),
            },
            None => format!("{ME}-nodate-{}-{}", i.symbol, i.side),
        };
        self.store.insert_skip(&store::Skip {
            strategy: i.strategy.clone(),
            mode: self.mode,
            version: i.version.clone(),
            order_ref: r.clone(),
            symbol: i.symbol.clone(),
            side: i.side,
            shares: i.shares as f64,
            reason,
            detail: detail.clone(),
        })?;
        Ok(Outcome::Skipped {
            order_ref: r,
            reason,
            detail,
            passing: false,
        })
    }

    pub async fn submit_switch_sale(&self, key: &BookKey, i: &Intent) -> Result<Outcome> {
        let w = self.waiting_switches()?.remove(&i.strategy);
        if !w.as_ref().is_some_and(|w| other(w.to) == self.mode) {
            anyhow::bail!(
                "no switch of {} away from {} waits: only such a switch sells its book",
                i.strategy,
                self.mode
            );
        }
        let held = self.store.position(&i.strategy, self.mode, &i.symbol)?;
        let tied = self
            .store
            .working_sell_shares(&i.strategy, self.mode, &i.symbol)?;
        if i.side != Side::Sell
            || matches!(i.kind, OrderKind::Stop(_))
            || i.shares == 0
            || (i.shares as f64) > held - tied
        {
            anyhow::bail!(
                "only a sale of what the {} {} book holds ({held} {}, {tied} in working sells)",
                i.strategy,
                self.mode,
                i.symbol
            );
        }
        let _one = self.read_back.lock().await;
        self.sync_held()
            .await
            .context("the broker could not be read back first; nothing sent")?;
        if let Some(detail) = self.broker_count(i).await? {
            let r = match calendar::session_day((self.clock)()) {
                Some(d) => order_ref(&i.strategy, d, &i.symbol, i.side),
                None => format!("{}-nodate-{}-{}", i.strategy, i.symbol, i.side),
            };
            self.store.insert_skip(&store::Skip {
                strategy: i.strategy.clone(),
                mode: self.mode,
                version: i.version.clone(),
                order_ref: r.clone(),
                symbol: i.symbol.clone(),
                side: i.side,
                shares: i.shares as f64,
                reason: SkipReason::BooksMismatch,
                detail: detail.clone(),
            })?;
            let why = format!(
                "the sale of {} {} was not sent: {detail}",
                i.shares, i.symbol
            );
            let _ = self.store.set_mode_switch_why(&i.strategy, &why);
            let note = serde_json::json!({"symbol": i.symbol, "skipped": detail}).to_string();
            let _ = self
                .store
                .insert_note(&i.strategy, self.mode, SWITCH_SALE, &r, &note);
            let _ =
                self.store
                    .insert_note(&i.strategy, self.mode, SWITCH_SALE_DONE, &r, "not sent");
            self.alert(&i.strategy, &format!("{}: switch waits. {why}", i.strategy));
            return Ok(Outcome::Skipped {
                order_ref: r,
                reason: SkipReason::BooksMismatch,
                detail,
                passing: false,
            });
        }
        let mut stop = self
            .store
            .working_stops(&i.strategy, self.mode, &i.symbol)?
            .iter()
            .find_map(|s| s.stop_price.map(|p| (p, s.stop_frac, s.order_ref.clone())));
        let out = self.submit_with(key, i, true, false).await;
        let sent = match &out {
            Ok(Outcome::Sent { order_ref, .. }) | Ok(Outcome::Unknown { order_ref, .. }) => {
                Some((order_ref.clone(), None))
            }
            Ok(Outcome::Skipped {
                order_ref, detail, ..
            }) => Some((order_ref.clone(), Some(detail.clone()))),
            Err(_) => None,
        };
        if let Some((r, skipped)) = sent {
            if stop.is_none() {
                stop = self
                    .store
                    .notes(SWITCH_SALE, Some(&r))
                    .unwrap_or_default()
                    .iter()
                    .rev()
                    .filter(|n| n.mode == self.mode)
                    .find_map(|n| {
                        let v: serde_json::Value = serde_json::from_str(&n.text).ok()?;
                        Some((
                            v["price"].as_f64()?,
                            v["frac"].as_f64(),
                            v["stop_ref"].as_str()?.to_string(),
                        ))
                    });
            }
            let note = serde_json::json!({
                "symbol": i.symbol, "version": i.version,
                "price": stop.as_ref().map(|x| x.0), "frac": stop.as_ref().and_then(|x| x.1),
                "stop_ref": stop.as_ref().map(|x| x.2.clone()),
                "skipped": skipped,
            })
            .to_string();
            let _ = self
                .store
                .insert_note(&i.strategy, self.mode, SWITCH_SALE, &r, &note);
            if skipped.is_some() && stop.is_none() {
                let _ = self.store.insert_note(
                    &i.strategy,
                    self.mode,
                    SWITCH_SALE_DONE,
                    &r,
                    "not sent",
                );
            }
        }
        out
    }

    pub async fn recheck_switch_sales(&self) -> Result<Vec<String>> {
        let mut refs = std::collections::BTreeSet::new();
        for n in self.store.notes(SWITCH_SALE, None)? {
            if n.mode != self.mode {
                continue;
            }
            if let Some(o) = self.store.order_by_ref(self.mode, &n.r#ref)?
                && o.is_working()
                && o.side == Side::Sell
                && o.order_type != "STP"
            {
                refs.insert(o.order_ref);
            }
        }
        if refs.is_empty() {
            return Ok(vec![]);
        }
        let _one = self.read_back.lock().await;
        let read = match self.sync_held().await {
            Ok(_) => self.port.positions().await.map_err(|e| format!("{e}")),
            Err(e) => Err(format!("{e:#}")),
        };
        let own = match self.mode {
            Mode::Live => self.store.live_baseline()?,
            Mode::Paper => Some(Default::default()),
        };
        let mut out = vec![];
        for r in refs {
            let Some(o) = self.store.order_by_ref(self.mode, &r)? else {
                continue;
            };
            if !o.is_working() {
                continue;
            }
            let (held, own) = match (&read, &own) {
                (Ok(h), Some(own)) => (h, own),
                (Err(e), _) => {
                    let words = format!(
                        "{}: its switch's sale {r} could not be checked before the open ({e}); it stays",
                        o.strategy
                    );
                    self.alert(&o.strategy, &words);
                    out.push(words);
                    continue;
                }
                (_, None) => {
                    let words = format!(
                        "{}: its switch's sale {r} could not be checked before the open (your own shares were never read); it stays",
                        o.strategy
                    );
                    self.alert(&o.strategy, &words);
                    out.push(words);
                    continue;
                }
            };
            let sym = &o.symbol;
            let account = reconcile::fund_shares_in(held, sym);
            let others: f64 = self
                .store
                .all_positions(self.mode)?
                .iter()
                .filter(|(st, s, _)| s == sym && *st != o.strategy)
                .map(|(_, _, sh)| sh)
                .sum();
            let for_book = account - own.get(sym).copied().unwrap_or(0.0) - others;
            let book = self.store.position(&o.strategy, self.mode, sym)?;
            if (for_book - book).abs() <= 1e-6 {
                continue;
            }
            let why = format!("the broker now holds {for_book} {sym} for the book, not {book}");
            let words = match self.cancel_any(&r).await {
                Ok(a) if a == "cancelled" => {
                    format!(
                        "{}: its switch's sale {r} is cancelled before the open: {why}",
                        o.strategy
                    )
                }
                Ok(a) => format!(
                    "{}: its switch's sale {r} could not be cancelled before the open ({a}): {why}",
                    o.strategy
                ),
                Err(e) => format!(
                    "{}: its switch's sale {r} could not be cancelled before the open ({e:#}): {why}",
                    o.strategy
                ),
            };
            let _ = self.store.set_mode_switch_why(&o.strategy, &words);
            self.alert(&o.strategy, &words);
            out.push(words);
        }
        Ok(out)
    }

    async fn switch_stops(&self) {
        let Ok(notes) = self.store.notes(SWITCH_SALE, None) else {
            return;
        };
        for n in notes.into_iter().filter(|n| n.mode == self.mode) {
            let settled = self
                .store
                .notes(SWITCH_SALE_DONE, Some(&n.r#ref))
                .unwrap_or_default()
                .iter()
                .any(|d| d.mode == self.mode && d.id > n.id);
            if settled {
                continue;
            }
            let v: serde_json::Value = serde_json::from_str(&n.text).unwrap_or_default();
            let symbol = v["symbol"].as_str().unwrap_or_default().to_string();
            let (status, working) = match self.store.order_by_ref(self.mode, &n.r#ref) {
                Ok(Some(o)) => (o.status.clone(), o.is_working()),
                Ok(None) if v["skipped"].is_string() => {
                    let stays = v["stop_ref"]
                        .as_str()
                        .and_then(|r| self.store.order_by_ref(self.mode, r).ok().flatten())
                        .is_some_and(|st| st.is_working());
                    if stays {
                        let old = chrono::DateTime::parse_from_rfc3339(&n.created_at)
                            .map(|t| {
                                Utc::now().signed_duration_since(t.with_timezone(&Utc))
                                    > self.gone_after
                            })
                            .unwrap_or(true);
                        if old {
                            let _ = self.store.insert_note(
                                &n.strategy,
                                self.mode,
                                SWITCH_SALE_DONE,
                                &n.r#ref,
                                "not sent; its stop stayed",
                            );
                        }
                        continue;
                    }
                    ("not sent".to_string(), false)
                }
                _ => continue,
            };
            let done = |text: &str| {
                let _ = self.store.insert_note(
                    &n.strategy,
                    self.mode,
                    SWITCH_SALE_DONE,
                    &n.r#ref,
                    text,
                );
            };
            if working {
                continue;
            }
            if status == "filled" {
                done("filled");
                continue;
            }
            let Some(price) = v["price"].as_f64() else {
                done("it had no stop");
                continue;
            };
            let held = self
                .store
                .position(&n.strategy, self.mode, &symbol)
                .unwrap_or(0.0);
            let selling = self
                .store
                .working_sell_shares(&n.strategy, self.mode, &symbol)
                .unwrap_or(0.0);
            let stopped: f64 = self
                .store
                .working_stops(&n.strategy, self.mode, &symbol)
                .unwrap_or_default()
                .iter()
                .map(|x| x.shares)
                .sum();
            let left = (held - selling - stopped).floor();
            if left < 1.0 {
                done("nothing left without a stop");
                continue;
            }
            let no_stop = |why: &str| {
                let text = format!(
                    "NO STOP on {left} {symbol} of {}: the switch's sale {} ended {} and its stop at ${price:.2} was cancelled for it. {why} Tried again at each read-back.",
                    n.strategy, n.r#ref, status
                );
                if self
                    .note_once(&n.strategy, "no_stop", &n.r#ref, &text)
                    .unwrap_or(false)
                {
                    self.alert(&n.strategy, &text);
                }
            };
            if status != "rejected" && status != "cancelled" && status != "not sent" {
                no_stop(
                    "The broker no longer lists it and no fill was read: if it filled, book it on Missed fill; the stop is not put back from the book alone.",
                );
                continue;
            }
            let probe = Intent {
                strategy: n.strategy.clone(),
                version: v["version"].as_str().unwrap_or_default().to_string(),
                symbol: symbol.clone(),
                side: Side::Sell,
                shares: left as u32,
                kind: OrderKind::Stop(price),
                est_price: price,
                stop: None,
                sleeve: false,
                slot: None,
            };
            match self.broker_count(&probe).await {
                Ok(None) => {
                    if self
                        .restop(
                            &n.strategy,
                            &probe.version,
                            &symbol,
                            price,
                            v["frac"].as_f64(),
                            "after the switch's sale ended unfilled",
                            true,
                        )
                        .await
                    {
                        done("stop put back");
                    } else {
                        no_stop("The stop could not be put back.");
                    }
                }
                Ok(Some(why)) => no_stop(&format!("Not put back: {why}.")),
                Err(e) => no_stop(&format!("Not put back: {e:#}.")),
            }
        }
    }

    async fn broker_count(&self, i: &Intent) -> Result<Option<String>> {
        let sym = &i.symbol;
        for o in self.store.orders_with_status(self.mode, &["filled"])? {
            if o.strategy != i.strategy || &o.symbol != sym || o.side != Side::Sell {
                continue;
            }
            let booked: f64 = self
                .store
                .fills(self.mode, &o.order_ref)?
                .iter()
                .map(|f| f.shares)
                .sum();
            if booked + 1e-9 < o.shares {
                return Ok(Some(format!(
                    "the earlier sell {} shows filled at the broker with {booked} of its {} {sym} booked: its fill was not read. Book it on Missed fill ({}) first; nothing is sold until then",
                    o.order_ref,
                    o.shares,
                    self.mode.as_str().to_ascii_uppercase()
                )));
            }
        }
        let no = |what: &str, e: BrokerError| {
            Some(format!(
                "the broker's {what} could not be read ({e}); the switch's sale goes only when the broker's count for the book can be read"
            ))
        };
        let execs = match self.port.executions().await {
            Ok(x) => x,
            Err(e) => return Ok(no("fills", e)),
        };
        for e in execs.iter().filter(|e| &e.symbol == sym) {
            if self.store.order_by_ref(self.mode, &e.order_ref)?.is_some()
                && self
                    .store
                    .fills(self.mode, &e.order_ref)?
                    .iter()
                    .all(|f| f.exec_id != e.exec_id)
            {
                return Ok(Some(format!(
                    "a fill in {sym} ({}) is not booked yet (its commission may not have come); look again in a minute",
                    e.order_ref
                )));
            }
        }
        let held = match self.port.positions().await {
            Ok(x) => x,
            Err(e) => return Ok(no("positions", e)),
        };
        let own: f64 = if self.mode == Mode::Live {
            match self.store.live_baseline()? {
                Some(b) => b.get(sym).copied().unwrap_or(0.0),
                None => {
                    return Ok(Some(
                        "your own shares in the live account were never read (no first live read-back yet); nothing is sold"
                            .into(),
                    ));
                }
            }
        } else {
            0.0
        };
        let account = reconcile::fund_shares_in(&held, sym);
        let others: f64 = self
            .store
            .all_positions(self.mode)?
            .iter()
            .filter(|(st, s, _)| s == sym && *st != i.strategy)
            .map(|(_, _, sh)| sh)
            .sum();
        let for_book = account - own - others;
        let book = self.store.position(&i.strategy, self.mode, sym)?;
        if (for_book - book).abs() > 1e-6 {
            return Ok(Some(format!(
                "the {} {} book holds {book} {sym}; the broker holds {for_book} for it (the account {account}, less your own {own}, less other books' {others}). They differ, so nothing is sold: book a missed fill on Missed fill, or check your IBKR app",
                i.strategy, self.mode
            )));
        }
        let tied = self
            .store
            .working_sell_shares(&i.strategy, self.mode, sym)?;
        if (i.shares as f64) > book.min(for_book) - tied + 1e-9 {
            return Ok(Some(format!(
                "sells {} {sym}, more than the {} the book and the broker both hold less {tied} in working sells",
                i.shares,
                book.min(for_book)
            )));
        }
        Ok(None)
    }

    pub fn waiting_switches(&self) -> Result<std::collections::BTreeMap<String, modes::Waiting>> {
        let (ok, bad) = modes::read_switches(&self.root, &self.store)?;
        for b in bad {
            let day = alert_day((self.clock)());
            let text = format!(
                "{b}'s waiting paper/live switch in the store is not the one the program saved (written around it, or an older store put back): it is not acted on. Switch it again on Strategies if you still want it"
            );
            if self.note_once(&b, "switch_not_taken", &format!("{b}-{day}"), &text)? {
                self.alert(&b, &text);
            }
        }
        Ok(ok)
    }

    pub fn holding(&self, strategy: &str, mode: Mode) -> Result<Holding> {
        let mut positions: Vec<(String, f64)> = self
            .store
            .positions(strategy, mode)?
            .into_iter()
            .map(|p| (p.symbol, p.shares))
            .collect();
        for p in self.store.option_positions(strategy, mode)? {
            if p.contracts > 0.0 {
                let k = &p.contract;
                positions.push((
                    format!(
                        "{} {} {} {} contracts",
                        k.underlying, k.expiry, k.strike, k.right
                    ),
                    p.contracts,
                ));
            }
        }
        let mut working: Vec<String> = self
            .store
            .orders_with_status(mode, store::WORKING)?
            .into_iter()
            .filter(|o| o.strategy == strategy)
            .map(|o| format!("{} {} {} {}", o.order_type, o.side, o.shares, o.symbol))
            .collect();
        for o in self
            .store
            .option_orders_with_status(mode, &["sending", "working", "unknown"])?
        {
            if o.strategy == strategy {
                let k = &o.contract;
                working.push(format!(
                    "{} {} {} contracts {} {} {} {}",
                    o.order_type, o.side, o.contracts, k.underlying, k.expiry, k.strike, k.right
                ));
            }
        }
        let mut problems = vec![];
        for h in self.store.option_halts(Some(strategy), mode)? {
            problems.push(format!("options halted since {}: {}", h.since, h.detail));
        }
        let since = self.recent_since();
        for o in self.store.orders_with_status(mode, &["filled"])? {
            if o.strategy != strategy || o.session_day < since {
                continue;
            }
            let booked: f64 = self
                .store
                .fills(mode, &o.order_ref)?
                .iter()
                .map(|f| f.shares)
                .sum();
            if booked + 1e-9 < o.shares {
                problems.push(format!(
                    "{} filled at the broker with {booked} of its {} {} booked: book it on Missed fill ({})",
                    o.order_ref,
                    o.shares,
                    o.symbol,
                    mode.as_str().to_ascii_uppercase()
                ));
            }
        }
        for h in self.store.halts(Some(strategy), mode)? {
            problems.push(format!("halted since {}: {}", h.since, h.detail));
        }
        Ok(Holding {
            positions,
            working,
            problems,
        })
    }

    pub fn request_mode(&self, strategy: &str, to: Mode, by: &str) -> Result<String> {
        let now_mode = self.strategy_mode(strategy)?;
        if let Some(w) = self.waiting_switches()?.remove(strategy) {
            if w.to == to {
                return Ok(format!("{strategy}: already switching to {to} ({})", w.why));
            }
            return self.cancel_switch(strategy, by);
        }
        if now_mode == to {
            let (_, bad) = modes::read(&self.root, &self.store)?;
            if bad.iter().any(|b| b.0 == strategy) {
                return self.set_strategy_mode(strategy, to, by);
            }
            return Ok(format!("{strategy}: already {to}"));
        }
        let h = self.holding(strategy, now_mode)?;
        let ask = self.asks_broker_first(strategy, now_mode)?;
        if h.is_empty() && !ask {
            return self.set_strategy_mode(strategy, to, by);
        }
        let at = store::now();
        let sig = modes::sign_switch(&self.root, strategy, to, &at)?;
        let (why, words) = if h.is_empty() {
            let why = format!("its {now_mode} book reads empty; the broker is asked first");
            let words = format!(
                "{strategy}: switching to {to} once a {now_mode} read-back finds the broker agrees its book is empty"
            );
            (why, words)
        } else {
            let why = h.words(now_mode);
            let words = format!(
                "{strategy}: switching to {to} once its {now_mode} book holds nothing ({why})"
            );
            (why, words)
        };
        self.store
            .set_mode_switch(strategy, to, &sig, &at, by, &why, &words)?;
        modes::mark(&self.root, &modes::switch_key(strategy), &sig)?;
        Ok(words)
    }

    pub fn asks_broker_first(&self, strategy: &str, mode: Mode) -> Result<bool> {
        Ok(!self
            .store
            .query_json(
                "SELECT 1 FROM orders WHERE strategy = ?1 AND mode = ?2 \
                 UNION ALL SELECT 1 FROM option_orders WHERE strategy = ?1 AND mode = ?2 LIMIT 1",
                &[&strategy, &mode.as_str()],
            )?
            .is_empty())
    }

    pub fn cancel_switch(&self, strategy: &str, by: &str) -> Result<String> {
        let Some(w) = self.waiting_switches()?.remove(strategy) else {
            if self
                .store
                .mode_switch_rows()?
                .iter()
                .any(|r| r.0 == strategy)
            {
                let words = format!(
                    "{strategy}: the waiting switch that was not taken is removed; nothing changes"
                );
                self.store.clear_mode_switch(strategy, by, &words)?;
                let _ = modes::unmark(&self.root, &modes::switch_key(strategy));
                return Ok(words);
            }
            anyhow::bail!("no switch of {strategy} waits");
        };
        let from = other(w.to);
        let selling: Vec<String> = self
            .store
            .orders_with_status(from, store::WORKING)?
            .into_iter()
            .filter(|o| o.strategy == strategy && o.side == Side::Sell && o.order_type != "STP")
            .map(|o| format!("{} {}", o.shares, o.symbol))
            .collect();
        let mut words = format!(
            "{strategy}: the switch to {} is cancelled; it stays {from}",
            w.to
        );
        if !selling.is_empty() {
            words.push_str(&format!(
                ". Its sale of {} is already at IBKR and still goes at the open; its rules buy back at their next signal",
                selling.join(", ")
            ));
        }
        self.store.clear_mode_switch(strategy, by, &words)?;
        let _ = modes::unmark(&self.root, &modes::switch_key(strategy));
        Ok(words)
    }

    fn finish_switches(&self) {
        let Ok(ws) = self.waiting_switches() else {
            return;
        };
        for (s, w) in ws {
            let from = other(w.to);
            if from != self.mode {
                continue;
            }
            let mut why = vec![];
            let mut problem = false;
            match self.holding(&s, from) {
                Ok(h) => {
                    problem = !h.problems.is_empty();
                    if !h.is_empty() {
                        why.push(h.words(from));
                    }
                }
                Err(e) => why.push(format!("its book could not be read ({e:#})")),
            }
            if let Some(n) = self
                .store
                .notes(SWITCH_SALE, None)
                .unwrap_or_default()
                .into_iter()
                .rfind(|n| n.mode == from && n.strategy == s && n.created_at >= w.set_at)
            {
                let v: serde_json::Value = serde_json::from_str(&n.text).unwrap_or_default();
                if let Some(d) = v["skipped"].as_str() {
                    problem = true;
                    why.push(format!(
                        "the last sale was not sent ({d}); it is tried again at the next open"
                    ));
                } else if let Ok(Some(o)) = self.store.order_by_ref(from, &n.r#ref)
                    && (o.status == "rejected" || o.status == "cancelled")
                    && self
                        .store
                        .position(&s, from, &o.symbol)
                        .is_ok_and(|x| x > 1e-9)
                {
                    problem = true;
                    why.push(format!(
                        "the sale {} was {} at IBKR; it goes again at the next open",
                        n.r#ref, o.status
                    ));
                }
            }
            let day = w.set_at.get(..10).unwrap_or_default().to_string();
            let mine: Vec<store::OrderRow> = self
                .store
                .orders_with_status(from, &["gone"])
                .unwrap_or_default()
                .into_iter()
                .filter(|o| o.strategy == s && o.session_day >= day)
                .collect();
            for o in &mine {
                problem = true;
                why.push(format!(
                    "{} is gone at the broker with no fill read: if it filled, book it on Missed fill ({}); if it did not, cancel the switch and switch again",
                    o.order_ref,
                    from.as_str().to_ascii_uppercase()
                ));
            }
            let symbols: std::collections::BTreeSet<String> = self
                .store
                .query_json(
                    "SELECT DISTINCT symbol FROM orders WHERE strategy = ?1 AND mode = ?2",
                    &[&s.as_str(), &from.as_str()],
                )
                .unwrap_or_default()
                .iter()
                .filter_map(|r| r["symbol"].as_str().map(str::to_string))
                .collect();
            for m in self.last_reconcile() {
                if symbols.iter().any(|x| m.starts_with(&format!("{x}:"))) {
                    problem = true;
                    why.push(format!("the books and the broker differ: {m}"));
                }
            }
            if s == ME {
                for m in self.last_option_compare() {
                    problem = true;
                    why.push(format!("the books and the broker differ: {m}"));
                }
            }
            if why.is_empty() {
                match self.set_strategy_mode(
                    &s,
                    w.to,
                    &format!("{SWITCH_DONE_BY} {} confirmed at {}", w.set_by, w.set_at),
                ) {
                    Ok(words) => {
                        let done = format!(
                            "{s} is now {}: its {from} book is empty and its fills are read ({words}). It trades {} from its next run.",
                            w.to, w.to
                        );
                        let _ = self.store.clear_mode_switch(&s, "the program", &done);
                        let _ = modes::unmark(&self.root, &modes::switch_key(&s));
                        self.alert(&s, &done);
                        continue;
                    }
                    Err(e) => {
                        problem = true;
                        why.push(format!(
                            "the new mode could not be written ({e:#}); tried again at the next read-back"
                        ));
                    }
                }
            }
            let why = why.join("; ");
            if why != w.why {
                let _ = self.store.set_mode_switch_why(&s, &why);
                if problem {
                    self.alert(
                        &s,
                        &format!("{s}: the switch to {} still waits: {why}", w.to),
                    );
                }
            }
        }
    }

    async fn submit_with(
        &self,
        key: &BookKey,
        i: &Intent,
        switch_sale: bool,
        numbered: bool,
    ) -> Result<Outcome> {
        if key.strategy != i.strategy {
            anyhow::bail!("the {} key cannot send for {}", key.strategy, i.strategy);
        }
        if numbered {
            own_only(key, i)?;
        }
        let now = (self.clock)();
        let day = calendar::session_day(now);
        let is_stop = matches!(i.kind, OrderKind::Stop(_));
        let r = match day {
            Some(d) if numbered => match self.next_own(d, &i.symbol, i.side)? {
                Some((r, _)) => r,
                None => return self.own_refused(i, SkipReason::WorkingOrder, own_cap_words(i)),
            },
            Some(d) if is_stop => {
                let base = stop_ref(&i.strategy, d, &i.symbol);
                let mut r = base.clone();
                let mut n = 2;
                while self.store.order_by_ref(self.mode, &r)?.is_some() {
                    r = format!("{base}-{n}");
                    n += 1;
                }
                r
            }
            Some(d) => order_ref(&i.strategy, d, &i.symbol, i.side),
            None => format!("{}-nodate-{}-{}", i.strategy, i.symbol, i.side),
        };
        let mut restop: Option<(f64, Option<f64>)> = None;
        let mut allowance = None;
        let checked = match self
            .checks(i, &r, now, day, false, switch_sale, None, numbered)
            .await
            .map(|c| {
                allowance = c.allowance;
                c.spec
            }) {
            Ok(spec) if i.side == Side::Sell && !is_stop => {
                let stops = self
                    .store
                    .working_stops(&i.strategy, self.mode, &i.symbol)
                    .unwrap_or_default();
                restop = stops
                    .iter()
                    .find_map(|s| s.stop_price.map(|p| (p, s.stop_frac)));
                self.clear_stops(&i.strategy, &i.symbol).await.map(|_| spec)
            }
            other => other,
        };
        match checked {
            Err(Refusal(reason, detail, passing)) => {
                self.store.insert_skip(&store::Skip {
                    strategy: i.strategy.clone(),
                    mode: self.mode,
                    version: i.version.clone(),
                    order_ref: r.clone(),
                    symbol: i.symbol.clone(),
                    side: i.side,
                    shares: i.shares as f64,
                    reason,
                    detail: detail.clone(),
                })?;
                Ok(Outcome::Skipped {
                    order_ref: r,
                    reason,
                    detail,
                    passing,
                })
            }
            Ok(spec) => {
                let out = self
                    .send(i, spec, day.expect("checked"), now, allowance)
                    .await;
                if let Some((price, frac)) = restop {
                    match &out {
                        Ok(Outcome::Sent { .. }) | Ok(Outcome::Skipped { .. }) => {
                            if !self
                                .restop(
                                    &i.strategy,
                                    &i.version,
                                    &i.symbol,
                                    price,
                                    frac,
                                    "after the exit",
                                    switch_sale,
                                )
                                .await
                                && !switch_sale
                            {
                                self.restop_later(i, &r, price, frac);
                            }
                        }
                        Ok(Outcome::Unknown { .. }) | Err(_) if switch_sale => {
                            self.alert(
                                &i.strategy,
                                &format!(
                                    "{r}: the switch's sale has no answer and its stop at ${price:.2} was cancelled first. No stop goes back while the sale may be at IBKR; once the broker shows it unfilled and its own count agrees, the stop goes back, and the switch waits until then."
                                ),
                            );
                        }
                        Ok(Outcome::Unknown { .. }) | Err(_) => {
                            self.restop_later(i, &r, price, frac);
                        }
                    }
                }
                out
            }
        }
    }

    fn restop_later(&self, exit: &Intent, exit_ref: &str, price: f64, frac: Option<f64>) {
        let (strategy, symbol) = (exit.strategy.as_str(), exit.symbol.as_str());
        let text = serde_json::json!({"symbol": symbol, "version": exit.version, "price": price, "frac": frac}).to_string();
        let saved = self
            .store
            .insert_note(strategy, self.mode, RESTOP_PENDING, exit_ref, &text);
        self.alert(
            strategy,
            &format!(
                "{exit_ref}: the exit's answer is unknown and its stop was cancelled first. {}",
                if saved.is_ok() {
                    format!("A stop at ${price:.2} goes back on the shares left as soon as the exit is resolved.")
                } else {
                    format!("The note to put the stop back could not be saved: {symbol} may have NO stop at ${price:.2}. Check it at the broker.")
                }
            ),
        );
    }

    async fn stops_after_unknown_exits(&self) -> Result<()> {
        for n in self.store.notes(RESTOP_PENDING, None)? {
            if n.mode != self.mode || self.restop_settled(&n)? {
                continue;
            }
            if self
                .store
                .order_by_ref(self.mode, &n.r#ref)?
                .is_some_and(|o| o.is_working())
            {
                continue;
            }
            let v: serde_json::Value = serde_json::from_str(&n.text)?;
            let (Some(symbol), Some(price)) = (v["symbol"].as_str(), v["price"].as_f64()) else {
                continue;
            };
            let version = v["version"].as_str().unwrap_or_default();
            if self
                .restop(
                    &n.strategy,
                    version,
                    symbol,
                    price,
                    v["frac"].as_f64(),
                    "once the exit was resolved",
                    false,
                )
                .await
            {
                self.store.insert_note(
                    &n.strategy,
                    self.mode,
                    RESTOP_DONE,
                    &n.r#ref,
                    &n.id.to_string(),
                )?;
            }
        }
        Ok(())
    }

    fn restop_settled(&self, n: &store::Note) -> Result<bool> {
        Ok(self
            .store
            .notes(RESTOP_DONE, Some(&n.r#ref))?
            .iter()
            .any(|d| d.mode == n.mode))
    }

    #[allow(clippy::too_many_arguments)]
    async fn restop(
        &self,
        strategy: &str,
        version: &str,
        symbol: &str,
        price: f64,
        frac: Option<f64>,
        when: &str,
        yes: bool,
    ) -> bool {
        let held = self
            .store
            .position(strategy, self.mode, symbol)
            .unwrap_or(0.0);
        let selling = self
            .store
            .working_sell_shares(strategy, self.mode, symbol)
            .unwrap_or(0.0);
        let stopped: f64 = self
            .store
            .working_stops(strategy, self.mode, symbol)
            .unwrap_or_default()
            .iter()
            .map(|o| o.shares)
            .sum();
        let left = (held - selling - stopped).floor();
        if left < 1.0 {
            return true;
        }
        let stop = Intent {
            strategy: strategy.to_string(),
            version: version.to_string(),
            symbol: symbol.to_string(),
            shares: left as u32,
            side: Side::Sell,
            kind: OrderKind::Stop(price),
            est_price: price,
            stop: None,
            sleeve: false,
            slot: None,
        };
        let (placed, text) = match Box::pin(self.submit_with(
            &BookKey {
                strategy: strategy.to_string(),
            },
            &stop,
            yes,
            false,
        ))
        .await
        {
            Ok(Outcome::Sent {
                order_ref, status, ..
            }) if yes && status == "rejected" => (
                false,
                format!(
                    "{symbol}: the stop for the {left} shares left {when} was rejected ({order_ref})"
                ),
            ),
            Ok(Outcome::Sent { order_ref, .. }) => {
                if let Some(f) = frac {
                    let _ = self.store.set_stop_frac(self.mode, &order_ref, f);
                }
                (
                    true,
                    format!(
                        "{symbol}: a new stop at ${price:.2} for the {left} shares left {when}"
                    ),
                )
            }
            Ok(Outcome::Unknown { .. }) => (
                true,
                format!(
                    "{symbol}: the stop for the {left} shares left {when} was sent, answer unknown; the read-back resolves it"
                ),
            ),
            Ok(other) => (
                false,
                format!(
                    "{symbol}: the stop for the {left} shares left {when} was not placed: {other:?}"
                ),
            ),
            Err(e) => (
                false,
                format!("{symbol}: the stop for the {left} shares left {when} failed: {e:#}"),
            ),
        };
        self.alert(strategy, &text);
        placed
    }

    pub async fn preview(&self, key: &BookKey, i: &Intent) -> Result<Previewed> {
        self.preview_with(key, i).await
    }

    async fn preview_with(&self, key: &BookKey, i: &Intent) -> Result<Previewed> {
        if key.strategy != i.strategy {
            anyhow::bail!("the {} key cannot preview for {}", key.strategy, i.strategy);
        }
        let now = (self.clock)();
        let day = calendar::session_day(now);
        let r = match day {
            Some(d) => order_ref(&i.strategy, d, &i.symbol, i.side),
            None => format!("{}-nodate-{}-{}", i.strategy, i.symbol, i.side),
        };
        Ok(
            match self.checks(i, &r, now, day, true, false, None, false).await {
                Ok(c) => Previewed::Passed {
                    order_ref: r,
                    preview: c.preview,
                    est_cost: station_core::CostModel::ibkr_pro()
                        .cost(i.shares as f64, i.est_price),
                    notices: c.notices,
                },
                Err(Refusal(reason, detail, _)) => Previewed::Refused { reason, detail },
            },
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn book_manual_fill(
        &self,
        order_ref: &str,
        shares: f64,
        price: f64,
        commission: f64,
        filled_at: &str,
        again: bool,
        statement_ref: Option<&str>,
        by: &str,
    ) -> Result<ManualFill> {
        let _one = self.read_back.lock().await;
        let candidates = self.store.manual_fill_candidates(self.mode)?;
        let Some(order) = candidates.into_iter().find(|o| o.order_ref == order_ref) else {
            match self.store.order_by_ref(self.mode, order_ref)? {
                None => anyhow::bail!("no order {order_ref} in the {} store", self.mode),
                Some(o) => anyhow::bail!(
                    "{order_ref} is not an order a fill can be booked for by hand ({} {}, {} of {} shares booked): only one the Missed-fill page lists",
                    o.order_type,
                    o.status,
                    self.store
                        .fills(self.mode, order_ref)?
                        .iter()
                        .map(|f| f.shares)
                        .sum::<f64>(),
                    o.shares
                ),
            }
        };
        if !(shares.is_finite() && shares > 0.0 && shares.fract() == 0.0) {
            anyhow::bail!("shares must be a whole number above zero");
        }
        if !(price.is_finite() && price > 0.0) {
            anyhow::bail!("price must be above zero");
        }
        if !(commission.is_finite() && commission >= 0.0) {
            anyhow::bail!("commission must be zero or more");
        }
        let value = shares * price;
        if commission > (value * 0.01).max(1.0) + 1e-9 {
            anyhow::bail!(
                "a commission of ${commission:.2} is more than IBKR charges on ${value:.2} (at most 1% of the value, or $1.00)"
            );
        }
        match order.limit_price {
            Some(l) if order.side == Side::Buy && price > l + 1e-9 => anyhow::bail!(
                "{order_ref} was a buy limited to ${l:.2}; it cannot have filled at ${price:.4}"
            ),
            Some(l) if order.side == Side::Sell && price < l - 1e-9 => anyhow::bail!(
                "{order_ref} was a sell limited to ${l:.2}; it cannot have filled at ${price:.4}"
            ),
            _ => {}
        }
        if order.est_price > 0.0 && ((price / order.est_price) - 1.0).abs() > 0.30 {
            anyhow::bail!(
                "${price:.4} is more than 30% from the ${:.2} {order_ref} was sized at; check the statement (a fill that far off cannot be booked here)",
                order.est_price
            );
        }
        let at = chrono::DateTime::parse_from_rfc3339(filled_at)
            .map_err(|_| anyhow::anyhow!("the fill time must be a full date and time"))?
            .with_timezone(&Utc);
        if at > (self.clock)() {
            anyhow::bail!("the fill time is in the future");
        }
        if calendar::ny(at).0.to_string() < order.sent_day {
            anyhow::bail!(
                "the fill time is before {order_ref}'s session day ({})",
                order.sent_day
            );
        }
        let booked = self.store.fills(self.mode, order_ref)?;
        let booked_sh: f64 = booked.iter().map(|f| f.shares).sum();
        if booked_sh + shares > order.shares + 1e-9 {
            anyhow::bail!(
                "{order_ref} was for {} shares and {booked_sh} are booked; {shares} more is too many",
                order.shares
            );
        }
        if !again {
            for f in &booked {
                let same_min = chrono::DateTime::parse_from_rfc3339(&f.filled_at)
                    .map(|t| (t.with_timezone(&Utc) - at).num_seconds().abs() < 60)
                    .unwrap_or(false);
                if (f.shares - shares).abs() < 1e-9 && ((f.price - price).abs() < 1e-9 || same_min)
                {
                    anyhow::bail!(
                        "{order_ref} already has a fill of {shares} shares at ${:.4} ({}); if this is another fill, say so (book it again)",
                        f.price,
                        f.filled_at
                    );
                }
            }
        }
        let no = |what: &str, e: BrokerError| {
            anyhow::anyhow!(
                "the broker's {what} could not be read ({e}); a fill is booked by hand only against the broker's records"
            )
        };
        let execs = self.port.executions().await.map_err(|e| no("fills", e))?;
        if execs.iter().any(|e| e.order_ref == order_ref) {
            anyhow::bail!(
                "the broker still lists a fill for {order_ref}; the read-back books it by itself"
            );
        }
        let open = self
            .port
            .open_orders()
            .await
            .map_err(|e| no("open orders", e))?;
        if open
            .iter()
            .any(|b| b.order_ref == order_ref && b.is_working())
        {
            anyhow::bail!(
                "the broker shows {order_ref} still working; a fill is booked only once the broker shows it done"
            );
        }
        let held = self
            .port
            .positions()
            .await
            .map_err(|e| no("positions", e))?;
        let own: f64 = if self.mode == Mode::Live {
            self.store
                .live_baseline()?
                .and_then(|b| b.get(&order.symbol).copied())
                .unwrap_or(0.0)
        } else {
            0.0
        };
        let at_broker: f64 = reconcile::fund_shares_in(&held, &order.symbol) - own;
        let mut in_books: f64 = self
            .store
            .all_positions(self.mode)?
            .iter()
            .filter(|(_, s, _)| *s == order.symbol)
            .map(|(_, _, sh)| sh)
            .sum();
        for e in execs
            .iter()
            .filter(|e| e.symbol == order.symbol && e.commission.is_none())
        {
            if self.store.order_by_ref(self.mode, &e.order_ref)?.is_some()
                && self
                    .store
                    .fills(self.mode, &e.order_ref)?
                    .iter()
                    .all(|f| f.exec_id != e.exec_id)
            {
                in_books += if e.side == Side::Buy {
                    e.shares
                } else {
                    -e.shares
                };
            }
        }
        let gap = at_broker - in_books;
        let signed = if order.side == Side::Buy {
            shares
        } else {
            -shares
        };
        if gap * signed <= 1e-9 || signed.abs() > gap.abs() + 1e-9 {
            anyhow::bail!(
                "the broker's account holds {at_broker} {} and the books {in_books}: a {} of {shares} does not close that gap; nothing booked",
                order.symbol,
                order.side
            );
        }
        let named = statement_ref.is_some_and(|r| r.trim() == order_ref);
        let explaining = self.explaining(&order.symbol, gap)?;
        let explains: Vec<String> = explaining.keys().cloned().collect();
        if !explains.is_empty() {
            if !explains.contains(&order.strategy) {
                anyhow::bail!(
                    "the {} gap of {gap} is the {} book's to explain (its recent orders in that fund), not {}'s; nothing booked",
                    order.symbol,
                    explains.join(" and "),
                    order.strategy
                );
            }
            let all: f64 = explaining.values().map(|v| v.abs()).sum();
            if explains.len() > 1 && (gap.abs() - all).abs() > 1e-6 && !named {
                anyhow::bail!(
                    "the {} gap of {gap} could be the fill of any of {}'s recent orders: type the order reference exactly as IBKR's statement shows it for this fill (it names the book); nothing booked",
                    order.symbol,
                    explains.join(", ")
                );
            }
        } else {
            let others: std::collections::BTreeSet<String> = self
                .store
                .manual_fill_candidates(self.mode)?
                .into_iter()
                .filter(|o| {
                    o.symbol == order.symbol && o.side == order.side && o.status != "cancelled"
                })
                .map(|o| o.strategy)
                .filter(|st| *st != order.strategy)
                .collect();
            if !others.is_empty() && !named {
                anyhow::bail!(
                    "the {} gap could be the {} book's as well as {}'s: type the order reference exactly as IBKR's statement shows it for this fill (it names the book); nothing booked",
                    order.symbol,
                    others.iter().cloned().collect::<Vec<_>>().join(", "),
                    order.strategy
                );
            }
        }
        let exec_id = format!(
            "manual-{order_ref}-{}-{shares}-{price}",
            at.format("%Y%m%dT%H%M%S")
        );
        let note = format!(
            "Booked by hand from IBKR's statement: {} {shares} {} at ${price:.4}, commission ${commission:.2}, filled {} ({exec_id}).",
            order.side,
            order.symbol,
            at.to_rfc3339()
        );
        let words = format!(
            "{order_ref}: {} {shares} {} at ${price} commission ${commission} filled {} ({exec_id})",
            order.side,
            order.symbol,
            at.to_rfc3339()
        );
        let outcome = self.store.record_manual_fill(
            &Fill {
                mode: self.mode,
                order_ref: order_ref.to_string(),
                exec_id: exec_id.clone(),
                symbol: order.symbol.clone(),
                side: order.side,
                shares,
                price,
                commission,
                filled_at: at.to_rfc3339(),
            },
            &order.strategy,
            &note,
            ("manual_fill", "", &words, by),
        )?;
        match outcome {
            FillOutcome::Booked => {
                if order.side == Side::Buy {
                    self.check_overdraft(order_ref, &exec_id)?;
                }
            }
            FillOutcome::AlreadyBooked => {}
            FillOutcome::UnknownOrder => anyhow::bail!("no order {order_ref}"),
            FillOutcome::WouldGoNegative { held } => anyhow::bail!(
                "the {} book holds {held} {}; a sell of {shares} cannot be booked; nothing booked",
                order.strategy,
                order.symbol
            ),
        }
        let reconcile = match self.sync_held().await {
            Ok(_) => Some(self.last_reconcile()),
            Err(_) => None,
        };
        let halts = self
            .store
            .halts(None, self.mode)?
            .into_iter()
            .map(|h| format!("{}: {}", h.strategy, h.detail))
            .collect();
        Ok(ManualFill {
            order_ref: order_ref.to_string(),
            exec_id,
            outcome,
            reconcile,
            halts,
        })
    }

    pub async fn take_back_manual_fill(
        &self,
        exec_id: &str,
        why: &str,
        by: &str,
    ) -> Result<ManualFill> {
        let _one = self.read_back.lock().await;
        let now = (self.clock)();
        let later_allowed = self
            .store
            .manual_fill_booked_at(exec_id)?
            .and_then(|t| chrono::DateTime::parse_from_rfc3339(&t).ok())
            .map(|t| t.with_timezone(&Utc))
            .is_some_and(|booked| {
                let (bd, _) = calendar::ny(booked);
                let (nd, nt) = calendar::ny(now);
                let close_day = calendar::session_day(booked).unwrap_or(bd);
                nd < close_day || (nd == close_day && nt < calendar::close_time(close_day))
            });
        let words = self
            .store
            .take_back_manual_fill(self.mode, exec_id, why, by, later_allowed)?;
        let order_ref = words.split(':').next().unwrap_or_default().to_string();
        let reconcile = match self.sync_held().await {
            Ok(_) => Some(self.last_reconcile()),
            Err(_) => None,
        };
        let halts = self
            .store
            .halts(None, self.mode)?
            .into_iter()
            .map(|h| format!("{}: {}", h.strategy, h.detail))
            .collect();
        Ok(ManualFill {
            order_ref,
            exec_id: exec_id.to_string(),
            outcome: FillOutcome::Booked,
            reconcile,
            halts,
        })
    }

    pub async fn search(&self, pattern: &str) -> Result<Vec<broker::SymbolMatch>> {
        Ok(self.port.search(pattern).await?)
    }

    pub async fn details(&self, symbol: &str, sec_type: &str) -> Result<Vec<broker::ContractInfo>> {
        Ok(self.port.details(symbol, sec_type).await?)
    }

    pub async fn option_contracts(
        &self,
        underlying: &str,
        expiry: &str,
        strike: f64,
        right: &str,
    ) -> Result<Vec<broker::OptionInfo>> {
        Ok(self
            .port
            .option_details(underlying, expiry, strike, right)
            .await?)
    }

    pub async fn quote(&self, symbol: &str) -> Result<broker::Quote> {
        Ok(self.port.quote(symbol).await?)
    }

    pub async fn market_scan(&self, a: broker::ScanAsk) -> Result<Vec<broker::ScanRow>> {
        Ok(self.port.scan(a).await?)
    }

    pub async fn news_providers(&self) -> Result<Vec<broker::NewsProvider>> {
        Ok(self.port.news_providers().await?)
    }

    pub async fn news(
        &self,
        symbol: &str,
        providers: &[String],
        count: u8,
        days: u16,
    ) -> Result<Vec<broker::Headline>> {
        Ok(self.port.news(symbol, providers, count, days).await?)
    }

    pub async fn news_article(&self, provider: &str, article_id: &str) -> Result<broker::Story> {
        Ok(self.port.news_article(provider, article_id).await?)
    }

    /// The account the Gateway reports must fit the mode. `keep_first`: the first live account
    /// seen is kept in the store.
    async fn gateway_account(&self, keep_first: bool) -> Result<(), Refusal> {
        let db = |e: anyhow::Error| Refusal(SkipReason::PreviewFailed, format!("store: {e}"), true);
        match self.port.account().await {
            Ok(a) if self.mode == Mode::Live => {
                if !station_core::live::is_live_id(&a) {
                    return refuse(
                        SkipReason::ModeMismatch,
                        format!(
                            "the live Gateway reports {}, not a live account",
                            station_core::live::mask(&a)
                        ),
                    );
                }
                match self.store.live_account().map_err(db)? {
                    None => {
                        if keep_first {
                            self.store.first_live_account(&a).map_err(db)?;
                        }
                    }
                    Some((first, _)) if first != a => {
                        return refuse(
                            SkipReason::ModeMismatch,
                            format!(
                                "the live Gateway is on {}, not {} (the live account first seen)",
                                station_core::live::mask(&a),
                                station_core::live::mask(&first)
                            ),
                        );
                    }
                    Some(_) => {}
                }
            }
            Ok(_) => {}
            Err(BrokerError::AccountMismatch(m)) => return refuse(SkipReason::ModeMismatch, m),
            Err(e) => {
                return refuse_passing(
                    SkipReason::ModeMismatch,
                    format!("could not confirm the account: {e}"),
                );
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    async fn checks(
        &self,
        i: &Intent,
        r: &str,
        now: DateTime<Utc>,
        day: Option<chrono::NaiveDate>,
        dry: bool,
        yes: bool,
        replacing: Option<&store::OrderRow>,
        many: bool,
    ) -> Result<Checked, Refusal> {
        let many = many && i.strategy == ME;
        let mut notices = vec![];
        let mut allowance = None;
        let db = |e: anyhow::Error| Refusal(SkipReason::PreviewFailed, format!("store: {e}"), true);
        let is_stop = matches!(i.kind, OrderKind::Stop(_));
        let held = self
            .store
            .position(&i.strategy, self.mode, &i.symbol)
            .map_err(db)?;
        let tied_sells = self
            .store
            .working_sell_shares(&i.strategy, self.mode, &i.symbol)
            .map_err(db)?
            - replacing
                .filter(|o| o.side == Side::Sell)
                .map_or(0.0, |o| o.shares);
        let reducing =
            i.side == Side::Sell && i.shares > 0 && (i.shares as f64) <= held - tied_sells;
        let reducing = reducing
            || (is_stop && i.side == Side::Sell && i.shares > 0 && (i.shares as f64) <= held);

        if !dry {
            if let Err(e) = self.store.probe_write() {
                return refuse_passing(
                    SkipReason::PreviewFailed,
                    format!(
                        "the store takes no write ({e:#}); nothing is sent or cancelled until it does (is the disk full?)"
                    ),
                );
            }
            if !reducing
                && let Ok(free) = free_bytes(&self.root)
                && free < MIN_FREE_FOR_ENTRY
            {
                return refuse_passing(
                    SkipReason::PreviewFailed,
                    format!(
                        "only {} MB free on the disk; no new entry until there is room (exits still go)",
                        free / (1024 * 1024)
                    ),
                );
            }
        }

        if !reducing && i.strategy != "me" && self.root.join("PAUSE").exists() {
            return refuse(SkipReason::Pause, "the PAUSE file exists");
        }
        if let Some(h) = self
            .store
            .halts(Some(&i.strategy), self.mode)
            .map_err(db)?
            .first()
        {
            return refuse(
                SkipReason::BooksMismatch,
                format!("halted since {}: {}", h.since, h.detail),
            );
        }

        let want = self.strategy_mode(&i.strategy).map_err(db)?;
        if want != self.mode && !reducing {
            return refuse(
                SkipReason::ModeMismatch,
                format!(
                    "{} is set to {want}; this order would go to the {} Gateway",
                    i.strategy, self.mode
                ),
            );
        }
        self.gateway_account(true).await?;

        let system = self.system();
        let autonomy = if self.mode == Mode::Live {
            modes::live_autonomy_of(&self.mode_rows().map_err(db)?, &i.strategy)
        } else {
            system.autonomy_for(&i.strategy, self.mode)
        };
        let her_yes = yes && reducing;
        match autonomy {
            Autonomy::Auto => {}
            _ if her_yes => {}
            Autonomy::Alerts if dry => {
                return refuse(
                    SkipReason::AutonomyAlerts,
                    "alerts mode: it would send a message, no order",
                );
            }
            Autonomy::Alerts => {
                self.alert(
                    &i.strategy,
                    &format!("{}. Not sent (alerts mode).", describe(i, self.mode)),
                );
                return refuse(
                    SkipReason::AutonomyAlerts,
                    "alerts mode: message sent, no order",
                );
            }
            Autonomy::Approve if reducing => {}
            Autonomy::Approve if dry && alerts::approval(&self.store, r).is_none() => {
                return refuse(
                    SkipReason::AwaitingApproval,
                    "approve mode: sending would ask for YES on Telegram first",
                );
            }
            Autonomy::Approve => match alerts::approval(&self.store, r) {
                Some(true) => {}
                Some(false) => return refuse(SkipReason::AwaitingApproval, "you answered NO"),
                None => {
                    let asked = !self
                        .store
                        .notes(APPROVAL_REQUEST, Some(r))
                        .map_err(db)?
                        .is_empty();
                    if !asked {
                        let text = format!("{}. Reply YES {r} or NO {r}.", describe(i, self.mode));
                        self.store
                            .insert_note(&i.strategy, self.mode, APPROVAL_REQUEST, r, &text)
                            .map_err(db)?;
                        self.alert(&i.strategy, &text);
                    }
                    return refuse(SkipReason::AwaitingApproval, "waiting for YES on Telegram");
                }
            },
        }

        match self.exclusions().map(|(x, _)| x) {
            _ if reducing => {}
            Ok(x) => {
                if let Some(item) = x.blocking(&i.symbol) {
                    let open = self
                        .store
                        .open_allowance(&i.strategy, self.mode, &i.symbol, (self.clock)())
                        .map_err(db)?;
                    if let Some(id) = open {
                        allowance = Some(id);
                        notices.push(format!(
                            "{} is on the list \"{}\"; you allowed it for one trade",
                            i.symbol, item.name
                        ));
                    } else if dry && i.strategy == "me" {
                        notices.push(format!(
                            "{} is on your exclusion list \"{}\". You may still go ahead.",
                            i.symbol, item.name
                        ));
                    } else {
                        return refuse(
                            SkipReason::Excluded,
                            format!(
                                "on the list \"{}\"{}",
                                item.name,
                                if i.strategy == "me" {
                                    "; press Go ahead on the ticket to trade it once"
                                } else {
                                    ""
                                }
                            ),
                        );
                    }
                }
            }
            Err(e) => {
                return refuse(
                    SkipReason::Excluded,
                    format!("exclusion checklist unreadable, every order blocked: {e:#}"),
                );
            }
        }

        let no_limits = station_core::Limits {
            per_order: 0.0,
            per_day: 0.0,
        };
        let limits = match system.limits.get(&i.strategy) {
            Some(l) => l,
            None if reducing => &no_limits,
            None => {
                return refuse(
                    SkipReason::OverOrderLimit,
                    format!("no limits set for {} in config/system.yaml", i.strategy),
                );
            }
        };
        if i.shares == 0 || !i.est_price.is_finite() || i.est_price <= 0.0 {
            return refuse(
                SkipReason::OverOrderLimit,
                "order has no shares or no price",
            );
        }
        let value = i.value();
        if reducing {
        } else if value > limits.per_order {
            return refuse(
                SkipReason::OverOrderLimit,
                format!(
                    "${value:.2} is over the per-order limit ${:.2}",
                    limits.per_order
                ),
            );
        }
        let day_str = day.map(|d| d.to_string()).unwrap_or_default();
        let (so_far, room_day) = if i.strategy == ME {
            let d = calendar::limit_day(now)
                .map(|d| d.to_string())
                .unwrap_or_default();
            (
                self.store
                    .limit_day_value(&i.strategy, self.mode, &d)
                    .map_err(db)?,
                d,
            )
        } else {
            (
                self.store
                    .day_value(&i.strategy, self.mode, &day_str)
                    .map_err(db)?,
                day_str.clone(),
            )
        };
        let replaced_day = match replacing {
            Some(o) if i.strategy == ME => self
                .store
                .order_session(self.mode, &o.order_ref)
                .map_err(db)?
                .map(|(_, d)| d),
            Some(o) => Some(o.session_day.clone()),
            None => None,
        };
        let so_far = so_far
            - replacing
                .filter(|_| replaced_day.as_deref() == Some(room_day.as_str()))
                .map_or(0.0, |o| i.shares as f64 * o.est_price)
            - self.own_room_back(&i.strategy, &room_day).map_err(db)?;
        if !reducing && so_far + value > limits.per_day {
            return refuse(
                SkipReason::OverDayLimit,
                format!(
                    "${so_far:.2} already today plus ${value:.2} is over the per-day limit ${:.2}",
                    limits.per_day
                ),
            );
        }

        let Some(book) = self.store.book(&i.strategy, self.mode).map_err(db)? else {
            return match i.side {
                Side::Buy => refuse(
                    SkipReason::NoMoney,
                    format!("{} has no {} book", i.strategy, self.mode),
                ),
                Side::Sell => refuse(
                    SkipReason::NoShares,
                    format!("{} has no {} book", i.strategy, self.mode),
                ),
            };
        };
        match i.side {
            Side::Buy => {
                let sleeves = self.sleeve_borrowing(&i.strategy);
                if i.sleeve
                    && let Some((frac, tickers)) = &sleeves
                {
                    let sym = i.symbol.to_ascii_uppercase();
                    if !tickers.contains(&sym) {
                        return refuse(
                            SkipReason::NoMoney,
                            format!(
                                "{sym} is not one of {}'s tested sleeves; only they may borrow",
                                i.strategy
                            ),
                        );
                    }
                    if held > 0.0
                        || self
                            .store
                            .working_order(&i.strategy, self.mode, &i.symbol, Side::Buy)
                            .map_err(db)?
                            .is_some()
                    {
                        return refuse(
                            SkipReason::NoMoney,
                            format!("a sleeve trade in {sym} is already open; one slot per sleeve"),
                        );
                    }
                    let held_value: f64 = self
                        .store
                        .positions(&i.strategy, self.mode)
                        .map_err(db)?
                        .iter()
                        .map(|p| p.shares * self.mark(&p.symbol).unwrap_or(p.avg_price))
                        .sum();
                    let equity = book.cash + held_value;
                    let slot = frac * equity.max(0.0);
                    if value > slot + SLOT_SLACK {
                        return refuse(
                            SkipReason::NoMoney,
                            format!(
                                "${value:.2} is more than the sleeve's slot ${slot:.2} ({:.0}% of the book's equity ${equity:.2} at the signal closes)",
                                frac * 100.0
                            ),
                        );
                    }
                } else {
                    let cost =
                        station_core::CostModel::ibkr_pro().cost(i.shares as f64, i.est_price);
                    let tied = self
                        .store
                        .working_buy_value(&i.strategy, self.mode)
                        .map_err(db)?
                        - replacing
                            .filter(|o| o.side == Side::Buy)
                            .map_or(0.0, |o| o.shares * o.est_price);
                    let selling = match (i.kind, day) {
                        (OrderKind::MarketOnOpen, Some(d)) => self
                            .store
                            .working_moo_sell_value(&i.strategy, self.mode, &d.to_string())
                            .map_err(db)?,
                        _ => 0.0,
                    };
                    let can_borrow = if sleeves.is_none() {
                        0.0
                    } else {
                        self.store
                            .sleeve_positions(&i.strategy, self.mode)
                            .map_err(db)?
                            .iter()
                            .map(|(sym, sh, avg)| sh * self.mark(sym).unwrap_or(*avg))
                            .sum()
                    };
                    let option_tied = self
                        .store
                        .option_tied_buy_value(&i.strategy, self.mode)
                        .map_err(db)?;
                    let free = book.cash - tied - option_tied + selling + can_borrow;
                    if value + cost > free {
                        let options = if option_tied > 0.0 {
                            format!(
                                ", ${option_tied:.2} in working option buys{}",
                                self.tied_words(&i.strategy)
                            )
                        } else {
                            String::new()
                        };
                        return refuse(
                            SkipReason::NoMoney,
                            format!(
                                "needs ${:.2} with costs; the book has ${free:.2} free (cash ${:.2}, ${tied:.2} in working buys{options}, ${selling:.2} from its sells at the same open, ${can_borrow:.2} its sleeves hold)",
                                value + cost,
                                book.cash
                            ),
                        );
                    }
                }
            }
            Side::Sell if is_stop => {
                let stopped: f64 = self
                    .store
                    .working_stops(&i.strategy, self.mode, &i.symbol)
                    .map_err(db)?
                    .iter()
                    .map(|o| o.shares)
                    .sum();
                if (i.shares as f64) > held - stopped {
                    return refuse(
                        SkipReason::NoShares,
                        format!(
                            "a stop for {} but the book holds {held} with {stopped} already under stops",
                            i.shares
                        ),
                    );
                }
            }
            Side::Sell => {
                if (i.shares as f64) > held - tied_sells {
                    return refuse(
                        SkipReason::NoShares,
                        format!(
                            "sells {} but the book holds {held} with {tied_sells} already in working sells",
                            i.shares
                        ),
                    );
                }
            }
        }

        let own = |x: &str| replacing.is_some_and(|o| o.order_ref == x);
        if let Some(first) = self.store.order_by_ref(self.mode, r).map_err(db)?
            && !own(r)
        {
            return refuse(
                SkipReason::WorkingOrder,
                format!(
                    "reference {r} was already used for this session day; the first order is {}",
                    first.status
                ),
            );
        }
        let working = if is_stop {
            self.store
                .working_stops(&i.strategy, self.mode, &i.symbol)
                .map_err(db)?
                .into_iter()
                .next()
        } else if many {
            None
        } else {
            self.store
                .working_order(&i.strategy, self.mode, &i.symbol, i.side)
                .map_err(db)?
        };
        if let Some(w) = working
            && !own(&w.order_ref)
        {
            return refuse(
                SkipReason::WorkingOrder,
                format!("order {} is still {}", w.order_ref, w.status),
            );
        }

        let Some(day) = day else {
            return refuse(
                SkipReason::MarketClosed,
                "no trading calendar for this date",
            );
        };
        let (today, t) = calendar::ny(now);
        match i.kind {
            OrderKind::MarketOnOpen => {
                if day == today && t > calendar::moo_cutoff() {
                    return refuse(
                        SkipReason::MarketClosed,
                        "market-on-open orders go by 9:15 am New York; too late for today's open",
                    );
                }
            }
            OrderKind::Limit(_) => {
                if !calendar::is_open(now) {
                    return refuse(
                        SkipReason::MarketClosed,
                        "outside the regular session: this terminal sends only 9:30-4:00",
                    );
                }
            }
            OrderKind::ExtendedLimit(p) => {
                if i.strategy != ME {
                    return refuse(
                        SkipReason::MarketClosed,
                        "only your own ticket sends outside the regular session",
                    );
                }
                if let Some(w) = sessions::Session::Extended.not_now(now) {
                    return refuse(SkipReason::MarketClosed, w);
                }
                let q = match self.port.quote(&i.symbol).await {
                    Ok(q) => q,
                    Err(e) => {
                        notices.push(format!(
                            "IBKR's quote for {} did not come ({e}): this limit was compared with no price",
                            i.symbol
                        ));
                        Default::default()
                    }
                };
                let name = i.symbol.to_ascii_uppercase();
                let last_fresh = q.last_time.is_some_and(|t| {
                    q.last.is_some_and(|p| p > 0.0)
                        && (-5..=sessions::FRESH_SECS).contains(&(now.timestamp() - t))
                });
                let live = q.data_type.as_deref() == Some("live");
                let mid = match (q.bid, q.ask) {
                    (Some(b), Some(a)) if b > 0.0 && a >= b => Some((a + b) / 2.0),
                    _ => None,
                };
                let seen = match mid {
                    Some(m) if !last_fresh && live => sessions::QuoteSeen {
                        last: Some(m),
                        bid: q.bid,
                        ask: q.ask,
                        at_ms: Some(now.timestamp_millis()),
                        src: format!("IBKR's live bid and ask in {name}"),
                    },
                    _ => sessions::QuoteSeen {
                        last: q.last,
                        bid: q.bid,
                        ask: q.ask,
                        at_ms: q.last_time.map(|t| t * 1000),
                        src: format!("IBKR's last trade in {name}"),
                    },
                };
                let price = seen.last.map(|l| (l, seen.at_ms));
                notices.extend(sessions::limit_notes(now, &seen, price, p));
                notices.push(sessions::Session::Extended.words());
            }
            OrderKind::Stop(_) => {}
        }

        let spec = OrderSpec {
            symbol: i.symbol.to_ascii_uppercase(),
            side: i.side,
            shares: i.shares,
            kind: i.kind,
            order_ref: r.to_string(),
            stop: i.stop.map(|p| (p, format!("{r}-STOP"))),
        };

        match self.port.preview_order(&spec).await {
            Ok(p) if p.ok() => Ok(Checked {
                spec,
                preview: p,
                allowance,
                notices,
            }),
            Ok(p) => refuse(
                SkipReason::PreviewFailed,
                format!(
                    "broker preview refused: {} {} {}",
                    p.reject_reason,
                    p.warning,
                    p.notices.join("; ")
                ),
            ),
            Err(e) if no_answer(&e) => refuse_passing(SkipReason::PreviewFailed, e.to_string()),
            Err(e) => refuse(SkipReason::PreviewFailed, e.to_string()),
        }
    }

    async fn send(
        &self,
        i: &Intent,
        spec: OrderSpec,
        day: chrono::NaiveDate,
        now: DateTime<Utc>,
        allowance: Option<i64>,
    ) -> Result<Outcome> {
        let r = spec.order_ref.clone();
        let (order_type, limit, stop_price) = match spec.kind {
            OrderKind::MarketOnOpen => ("MOO", None, None),
            OrderKind::Limit(p) => ("LMT", Some(p), None),
            OrderKind::ExtendedLimit(p) => ("LMT", Some(p), None),
            OrderKind::Stop(p) => ("STP", None, Some(p)),
        };
        let session = match spec.kind {
            OrderKind::ExtendedLimit(_) => sessions::Session::Extended,
            _ => sessions::Session::Regular,
        };
        let row = NewOrder {
            strategy: i.strategy.clone(),
            mode: self.mode,
            version: i.version.clone(),
            order_ref: r.clone(),
            parent_ref: None,
            session_day: day.to_string(),
            symbol: spec.symbol.clone(),
            side: i.side,
            shares: i.shares as f64,
            order_type: order_type.into(),
            limit_price: limit,
            stop_price,
            est_price: i.est_price,
        };
        let limit_day = if i.strategy == ME {
            calendar::limit_day(now).unwrap_or(day)
        } else {
            day
        };
        if self
            .store
            .insert_order_in(&row, session.word(), &limit_day.to_string())?
            == Insert::Duplicate
        {
            let detail = format!("reference {r} was already used for this session day");
            self.store.insert_skip(&store::Skip {
                strategy: i.strategy.clone(),
                mode: self.mode,
                version: i.version.clone(),
                order_ref: r.clone(),
                symbol: i.symbol.clone(),
                side: i.side,
                shares: i.shares as f64,
                reason: SkipReason::WorkingOrder,
                detail: detail.clone(),
            })?;
            return Ok(Outcome::Skipped {
                order_ref: r,
                reason: SkipReason::WorkingOrder,
                detail,
                passing: false,
            });
        }
        if i.sleeve {
            self.store.set_sleeve(self.mode, &r)?;
        }
        if let Some(id) = allowance {
            self.store.use_allowance(id, &r)?;
        }
        if let Some((stop, stop_ref)) = &spec.stop {
            self.store.insert_order(&NewOrder {
                order_ref: stop_ref.clone(),
                parent_ref: Some(r.clone()),
                side: i.side.opposite(),
                order_type: "STP".into(),
                limit_price: None,
                stop_price: Some(*stop),
                est_price: *stop,
                ..row.clone()
            })?;
            if i.est_price > 0.0 {
                self.store
                    .set_stop_frac(self.mode, stop_ref, 1.0 - stop / i.est_price)?;
            }
        }
        let stop_ref = spec.stop.as_ref().map(|(_, s)| s.clone());
        if session != sessions::Session::Regular
            && let Some(w) = session.not_now((self.clock)())
        {
            let detail = format!("not sent: {w}");
            self.store
                .update_order(self.mode, &r, "rejected", None, &detail)?;
            if let Some(sr) = &stop_ref {
                self.store
                    .update_order(self.mode, sr, "rejected", None, &detail)?;
            }
            self.store.insert_skip(&store::Skip {
                strategy: i.strategy.clone(),
                mode: self.mode,
                version: i.version.clone(),
                order_ref: r.clone(),
                symbol: i.symbol.clone(),
                side: i.side,
                shares: i.shares as f64,
                reason: SkipReason::MarketClosed,
                detail: detail.clone(),
            })?;
            return Ok(Outcome::Skipped {
                order_ref: r,
                reason: SkipReason::MarketClosed,
                detail,
                passing: false,
            });
        }
        match self.port.place_order(&spec).await {
            Ok(p) => {
                self.store.update_order(
                    self.mode,
                    &r,
                    &p.status,
                    Some(p.order_id as i64),
                    &p.detail,
                )?;
                if let (Some(sr), Some(sid)) = (&stop_ref, p.stop_order_id) {
                    let st = if p.status == "rejected" {
                        "rejected"
                    } else {
                        "working"
                    };
                    self.store
                        .update_order(self.mode, sr, st, Some(sid as i64), "")?;
                }
                Ok(Outcome::Sent {
                    order_ref: r,
                    broker_order_id: p.order_id,
                    status: p.status,
                })
            }
            Err(BrokerError::Timeout(m)) => {
                self.store
                    .update_order(self.mode, &r, "unknown", None, &m)?;
                if let Some(sr) = &stop_ref {
                    self.store
                        .update_order(self.mode, sr, "unknown", None, &m)?;
                }
                self.alert(
                    &i.strategy,
                    &format!("{}: sent, no answer from the broker ({m}). Saved as unknown; it will not be resent.", r),
                );
                Ok(Outcome::Unknown {
                    order_ref: r,
                    detail: m,
                })
            }
            Err(e) => {
                let m = e.to_string();
                self.store
                    .update_order(self.mode, &r, "unknown", None, &m)?;
                if let Some(sr) = &stop_ref {
                    self.store
                        .update_order(self.mode, sr, "unknown", None, &m)?;
                }
                self.alert(
                    &i.strategy,
                    &format!(
                        "{r}: the send failed ({m}). Saved as unknown; it will not be resent."
                    ),
                );
                Ok(Outcome::Unknown {
                    order_ref: r,
                    detail: m,
                })
            }
        }
    }

    pub async fn cancel(&self, key: &BookKey, order_ref: &str) -> Result<String> {
        match self.store.order_by_ref(self.mode, order_ref)? {
            Some(o) if o.strategy == key.strategy => self.cancel_any(order_ref).await,
            Some(o) => anyhow::bail!(
                "the {} key cannot cancel {}'s order",
                key.strategy,
                o.strategy
            ),
            None => anyhow::bail!("no order {order_ref}"),
        }
    }

    async fn cancel_any(&self, order_ref: &str) -> Result<String> {
        let row = self
            .store
            .order_by_ref(self.mode, order_ref)?
            .with_context(|| format!("no order {order_ref}"))?;
        let id = match row.broker_order_id {
            Some(id) => id as i32,
            None => {
                let open = self.port.open_orders().await?;
                open.iter()
                    .find(|o| o.order_ref == order_ref)
                    .map(|o| o.order_id)
                    .with_context(|| format!("{order_ref} is not at the broker"))?
            }
        };
        let answer = self.port.cancel_order(id).await?;
        if answer == "cancelled" {
            self.store.update_order(
                self.mode,
                order_ref,
                "cancelled",
                Some(id as i64),
                "cancelled by the engine",
            )?;
            for child in self
                .store
                .orders_with_status(self.mode, store::WORKING)?
                .into_iter()
                .filter(|o| o.parent_ref.as_deref() == Some(order_ref))
            {
                self.store.update_order(
                    self.mode,
                    &child.order_ref,
                    "cancelled",
                    None,
                    "parent cancelled",
                )?;
            }
        }
        Ok(answer)
    }

    async fn clear_stops(&self, strategy: &str, symbol: &str) -> Result<(), Refusal> {
        let stops = self
            .store
            .working_stops(strategy, self.mode, symbol)
            .map_err(|e| Refusal(SkipReason::WorkingOrder, format!("store: {e}"), true))?;
        for st in stops {
            match self.cancel_any(&st.order_ref).await {
                Ok(a) if a == "cancelled" => {}
                Ok(a) if a == "filled" => {
                    return refuse(
                        SkipReason::NoShares,
                        format!(
                            "the stop {} filled before the exit; nothing left to sell",
                            st.order_ref
                        ),
                    );
                }
                Ok(a) => {
                    return refuse_passing(
                        SkipReason::WorkingOrder,
                        format!(
                            "the stop {} was not confirmed cancelled ({a}); exit not sent",
                            st.order_ref
                        ),
                    );
                }
                Err(e) => {
                    return refuse_passing(
                        SkipReason::WorkingOrder,
                        format!(
                            "the stop {} could not be cancelled ({e:#}); exit not sent",
                            st.order_ref
                        ),
                    );
                }
            }
        }
        Ok(())
    }

    pub async fn modify_stop(&self, key: &BookKey, stop_ref: &str, price: f64) -> Result<String> {
        match self.store.order_by_ref(self.mode, stop_ref)? {
            Some(o) if o.strategy == key.strategy => self.modify_stop_any(stop_ref, price).await,
            Some(o) => anyhow::bail!(
                "the {} key cannot change {}'s stop",
                key.strategy,
                o.strategy
            ),
            None => anyhow::bail!("no order {stop_ref}"),
        }
    }

    async fn modify_stop_any(&self, stop_ref: &str, price: f64) -> Result<String> {
        let row = self
            .store
            .order_by_ref(self.mode, stop_ref)?
            .with_context(|| format!("no order {stop_ref}"))?;
        if row.order_type != "STP" || !row.is_working() {
            anyhow::bail!(
                "{stop_ref} is not a working stop ({} {})",
                row.order_type,
                row.status
            );
        }
        let open = self.port.open_orders().await?;
        let at = open
            .iter()
            .find(|o| o.order_ref == stop_ref)
            .with_context(|| format!("{stop_ref} is not in the broker's open orders"))?;
        let change = Change {
            order_id: at.order_id,
            parent_id: at.parent_id,
            spec: OrderSpec {
                symbol: row.symbol.clone(),
                side: row.side,
                shares: row.shares.round() as u32,
                kind: OrderKind::Stop(price),
                order_ref: stop_ref.to_string(),
                stop: None,
            },
        };
        let placed = self.port.modify_order(&change).await?;
        if placed.status == "working" {
            self.store.set_stop_price(
                self.mode,
                stop_ref,
                price,
                &format!("stop moved to {price:.2}: {}", placed.detail),
            )?;
        }
        Ok(placed.status)
    }

    pub async fn sync(&self) -> Result<(usize, usize)> {
        use std::sync::atomic::Ordering::SeqCst;
        self.runs_waiting.fetch_add(1, SeqCst);
        let _one = self.read_back.lock().await;
        self.runs_waiting.fetch_sub(1, SeqCst);
        self.sync_held().await
    }

    async fn sync_held(&self) -> Result<(usize, usize)> {
        self.sync_held_until(None).await
    }

    async fn sync_held_until(
        &self,
        deadline: Option<std::time::Instant>,
    ) -> Result<(usize, usize)> {
        let began = store::now();
        let stop = || {
            deadline.is_some_and(|d| {
                std::time::Instant::now() >= d
                    || self.runs_waiting.load(std::sync::atomic::Ordering::SeqCst) > 0
            })
        };
        let r = async {
            let (b1, u1, unsure) = self.sync_pass(false, &stop).await?;
            if !unsure {
                return Ok((b1, u1));
            }
            tokio::time::sleep(self.confirm_after).await;
            let (b2, u2, _) = self.sync_pass(true, &stop).await?;
            Ok((b1 + b2, u1 + u2))
        }
        .await;
        *self.last_read_back.lock().expect("read back") = Some((
            std::time::Instant::now(),
            Utc::now().to_rfc3339(),
            r.as_ref()
                .map(|_| ())
                .map_err(|e: &anyhow::Error| format!("{e:#}")),
            began,
        ));
        if r.is_ok() {
            self.finish_switches();
            self.switch_stops().await;
        }
        r
    }

    pub async fn read_back_for_screen(
        self: &Arc<Self>,
        fresh: std::time::Duration,
        wait: std::time::Duration,
    ) -> ReadBack
    where
        P: Send + Sync + 'static,
        M: Send + Sync + 'static,
    {
        let last = |ran_now: bool| {
            let l = self.last_read_back.lock().expect("read back");
            ReadBack {
                at: l.as_ref().map(|x| x.1.clone()),
                problem: l.as_ref().and_then(|x| x.2.clone().err()),
                ran_now,
            }
        };
        let is_fresh = || {
            self.last_read_back
                .lock()
                .expect("read back")
                .as_ref()
                .is_some_and(|x| x.0.elapsed() < fresh)
        };
        if is_fresh() {
            return last(false);
        }
        let me = self.clone();
        let task = tokio::spawn(async move {
            if me.runs_waiting.load(std::sync::atomic::Ordering::SeqCst) > 0 {
                return false;
            }
            let Ok(_one) = me.read_back.try_lock() else {
                return false;
            };
            let _ = me
                .sync_held_until(Some(std::time::Instant::now() + SCREEN_READ_BACK_MAX))
                .await;
            true
        });
        match tokio::time::timeout(wait, task).await {
            Ok(Ok(ran)) => last(ran),
            _ => last(false),
        }
    }

    async fn sync_pass(
        &self,
        last: bool,
        stop: &(dyn Fn() -> bool + Sync),
    ) -> Result<(usize, usize, bool)> {
        let stopped = || {
            anyhow::anyhow!(
                "the screen's read-back gave way (a run waits, or it took too long); nothing was decided"
            )
        };
        let mut unsure = false;
        if stop() {
            return Err(stopped());
        }
        let execs_full = self.port.executions_full().await?;
        let execs: Vec<BrokerExecution> = execs_full
            .iter()
            .filter(|x| x.contract.sec_type == "STK")
            .map(|x| x.execution.clone())
            .collect();
        if stop() {
            return Err(stopped());
        }
        let open = self.port.open_orders().await?;
        if stop() {
            return Err(stopped());
        }
        let completed = self.port.completed_orders().await?;
        if stop() {
            return Err(stopped());
        }
        let held_full = self.port.positions_full().await?;
        let held: Vec<BrokerPosition> = held_full.iter().map(|p| p.position.clone()).collect();
        if stop() {
            return Err(stopped());
        }
        let execs_after = self.port.executions_full().await?;
        let open_after = self.port.open_orders().await?;
        let moving = execs_after.iter().any(|a| {
            !execs_full
                .iter()
                .any(|e| e.execution.exec_id == a.execution.exec_id)
        }) || open_after.len() != open.len()
            || open_after.iter().any(|a| {
                !open
                    .iter()
                    .any(|o| o.order_id == a.order_id && o.status == a.status)
            });
        if moving {
            unsure = true;
        }
        let last = last && !moving;
        if stop() {
            return Err(stopped());
        }

        let mut booked = 0;
        for x in execs_full
            .iter()
            .filter(|x| x.contract.sec_type != "STK" && x.contract.sec_type != "OPT")
        {
            self.note_once(
                "none",
                "unbooked_fill",
                &x.execution.exec_id,
                &format!(
                    "{} {} {} ({}) @ {} ref '{}' is not a stock or an option; booked to no book",
                    x.execution.side,
                    x.execution.shares,
                    x.execution.symbol,
                    x.contract.sec_type,
                    x.execution.price,
                    x.execution.order_ref
                ),
            )?;
        }
        let (opt_booked, opt_updated, opt_unsure) =
            self.option_read_back(&execs_full, &open, &completed, last);
        booked += opt_booked;
        if opt_unsure {
            unsure = true;
        }
        let mut pending: Vec<(String, String, f64)> = vec![];
        let mut unbooked = std::collections::BTreeSet::new();
        for e in &execs {
            let Some(commission) = e.commission else {
                if let Some(o) = self.store.order_by_ref(self.mode, &e.order_ref)?
                    && self
                        .store
                        .fills(self.mode, &e.order_ref)?
                        .iter()
                        .all(|f| f.exec_id != e.exec_id)
                {
                    let signed = if e.side == Side::Buy {
                        e.shares
                    } else {
                        -e.shares
                    };
                    pending.push((o.strategy, e.symbol.clone(), signed));
                    unbooked.insert(e.order_ref.clone());
                }
                continue;
            };
            let f = Fill {
                mode: self.mode,
                order_ref: e.order_ref.clone(),
                exec_id: e.exec_id.clone(),
                symbol: e.symbol.clone(),
                side: e.side,
                shares: e.shares,
                price: e.price,
                commission,
                filled_at: e.time.clone(),
            };
            match self.store.record_fill(&f)? {
                FillOutcome::Booked => {
                    booked += 1;
                    if e.side == Side::Buy {
                        self.check_overdraft(&e.order_ref, &e.exec_id)?;
                    }
                }
                FillOutcome::AlreadyBooked => {}
                FillOutcome::UnknownOrder if self.is_reconcile_ref(&e.order_ref) => {}
                FillOutcome::UnknownOrder => {
                    self.note_once(
                        "none",
                        "unbooked_fill",
                        &e.exec_id,
                        &format!(
                            "{} {} {} @ {} ref '{}' is not an engine order; booked to no strategy",
                            e.side, e.shares, e.symbol, e.price, e.order_ref
                        ),
                    )?;
                }
                FillOutcome::WouldGoNegative { held } => {
                    let o = self.store.order_by_ref(self.mode, &e.order_ref)?;
                    let strategy = o.map(|o| o.strategy).unwrap_or_else(|| "none".into());
                    let text = format!(
                        "{}: a fill sold {} {} but the {strategy} book holds {held}. Not booked; {strategy} halted.",
                        e.order_ref, e.shares, e.symbol
                    );
                    if self.note_once(&strategy, "negative_fill", &e.exec_id, &text)? {
                        self.alert(&strategy, &text);
                    }
                    self.store
                        .set_halt(&strategy, self.mode, "books_mismatch", &text)?;
                }
            }
        }

        *self.unbooked.lock().expect("unbooked") = Some(unbooked);
        let mut updated = opt_updated;
        for o in self.store.orders_with_status(self.mode, store::WORKING)? {
            let same = |b: &&OpenOrder| {
                b.order_ref == o.order_ref
                    || (b.order_ref.is_empty()
                        && o.broker_order_id
                            .is_some_and(|id| id as i32 == b.order_id && id != 0))
            };
            let in_execs = execs.iter().any(|e| e.order_ref == o.order_ref);
            let young = chrono::DateTime::parse_from_rfc3339(&o.created_at)
                .map(|t| Utc::now().signed_duration_since(t.with_timezone(&Utc)))
                .unwrap_or_default()
                < self.gone_after;
            let broker_says = open
                .iter()
                .find(same)
                .or_else(|| completed.iter().find(same));
            let today = calendar::ny((self.clock)()).0.to_string();
            let wait_for_fill = young || o.sent_day == today || !last;
            if let Some(b) = broker_says
                && b.status == "Filled"
                && !in_execs
                && wait_for_fill
            {
                if !young && o.sent_day != today {
                    unsure = true;
                }
                let booked: f64 = self
                    .store
                    .fills(self.mode, &o.order_ref)?
                    .iter()
                    .map(|f| f.shares)
                    .sum();
                let left = o.shares - booked;
                let signed = if o.side == Side::Buy { left } else { -left };
                pending.push((o.strategy.clone(), o.symbol.clone(), signed));
                continue;
            }
            let (status, id, detail) = if let Some(b) = open.iter().find(same) {
                if b.is_working() {
                    if o.status == "working" && o.broker_order_id.is_some() {
                        continue;
                    }
                    ("working", Some(b.order_id), b.status.clone())
                } else if let Some(st) = self.finished(&o, &b.status, in_execs) {
                    (st, Some(b.order_id), b.status.clone())
                } else {
                    continue;
                }
            } else if let Some(b) = completed.iter().find(same) {
                match self.finished(&o, &b.status, in_execs) {
                    Some(st) => (st, Some(b.order_id).filter(|id| *id != 0), b.status.clone()),
                    None => continue,
                }
            } else if in_execs {
                continue;
            } else {
                if young {
                    continue;
                }
                if !last {
                    unsure = true;
                    continue;
                }
                let detail = if o.status == "working" {
                    "not in the broker's open orders, completed orders or today's fills; the reconcile step checks the position"
                } else {
                    "never arrived at the broker: in none of its open orders, completed orders or today's fills"
                };
                self.alert(&o.strategy, &format!("{}: {detail}.", o.order_ref));
                ("gone", None, detail.to_string())
            };
            self.store.update_order(
                self.mode,
                &o.order_ref,
                status,
                id.map(|i| i as i64),
                &detail,
            )?;
            updated += 1;
        }

        self.resolve_reconcile_orders(&execs, &open, &completed, last)?;
        if stop() {
            return Err(stopped());
        }
        self.stops_after_unknown_exits().await?;
        if stop() {
            return Err(stopped());
        }
        self.reprice_stops().await?;
        if stop() {
            return Err(stopped());
        }
        self.cancel_orphan_stops().await?;
        let problems = if last {
            self.reconcile(&held, &pending)?
        } else {
            let p = self.mismatches(&held, &pending)?;
            if p.is_empty() {
                self.reconcile(&held, &pending)?
            } else {
                unsure = true;
                p.into_iter().map(|(t, ..)| t).collect()
            }
        };
        *self.last_reconcile.lock().expect("reconcile") = problems;
        *self.last_others.lock().expect("others") =
            reconcile::others_held(&self.store, self.mode, &held).unwrap_or_default();
        if self.option_compare(&held_full, &execs_full, &open, &completed, last, moving) {
            unsure = true;
        }
        Ok((booked, updated, unsure))
    }

    pub fn overdraft(&self, strategy: &str) -> Result<f64> {
        let Some(book) = self.store.book(strategy, self.mode)? else {
            return Ok(0.0);
        };
        let sleeves: f64 = if self.sleeve_borrowing(strategy).is_some() {
            self.store
                .sleeve_positions(strategy, self.mode)?
                .iter()
                .map(|(_, sh, avg)| sh * avg * 1.01)
                .sum()
        } else {
            0.0
        };
        Ok((-sleeves - book.cash).max(0.0))
    }

    fn check_overdraft(&self, order_ref: &str, exec_id: &str) -> Result<()> {
        let Some(o) = self.store.order_by_ref(self.mode, order_ref)? else {
            return Ok(());
        };
        if self.store.is_sleeve_order(self.mode, order_ref)? {
            return Ok(());
        }
        let over = self.overdraft(&o.strategy)?;
        if over > 1e-9 {
            let cash = self
                .store
                .book(&o.strategy, self.mode)?
                .map(|b| b.cash)
                .unwrap_or_default();
            let text = if self.sleeve_borrowing(&o.strategy).is_some() {
                format!(
                    "{}: the {} buy {order_ref} filled above the close it was sized at, and the book's cash is ${cash:.2}, ${over:.2} below what its sleeves borrowed. The core overdrew by the open's gap; that amount pays margin interest until it is paid back.",
                    o.strategy, o.symbol
                )
            } else {
                format!(
                    "{}: the {} buy {order_ref} took the book's cash to ${cash:.2}, ${over:.2} below zero (it filled above the price it was checked at). That is borrowing: it pays margin interest until it is paid back.",
                    o.strategy, o.symbol
                )
            };
            if self.note_once(&o.strategy, "overdraft", exec_id, &text)? {
                self.alert(&o.strategy, &text);
            }
        }
        Ok(())
    }

    fn finished(&self, o: &store::OrderRow, broker: &str, in_execs: bool) -> Option<&'static str> {
        match broker {
            "Filled" if in_execs => None,
            "Filled" => {
                let text = format!(
                    "{}: filled at the broker, but the fill is not in today's executions; it cannot be booked from the API",
                    o.order_ref
                );
                if self
                    .note_once(&o.strategy, "fill_not_readable", &o.order_ref, &text)
                    .unwrap_or(false)
                {
                    self.alert(&o.strategy, &text);
                }
                Some("filled")
            }
            "Cancelled" | "ApiCancelled" => Some("cancelled"),
            "Inactive" => Some("rejected"),
            _ => None,
        }
    }

    async fn reprice_stops(&self) -> Result<()> {
        for st in self.store.orders_with_status(self.mode, &["working"])? {
            let (Some(parent), Some(frac), Some(price)) =
                (&st.parent_ref, st.stop_frac, st.stop_price)
            else {
                continue;
            };
            let Some(p) = self.store.order_by_ref(self.mode, parent)? else {
                continue;
            };
            if p.status != "filled" {
                continue;
            }
            let fills = self.store.fills(self.mode, parent)?;
            let shares: f64 = fills.iter().map(|f| f.shares).sum();
            if shares <= 0.0 {
                continue;
            }
            let avg = fills.iter().map(|f| f.shares * f.price).sum::<f64>() / shares;
            let target = (avg * (1.0 - frac) * 100.0).round() / 100.0;
            if (target - price).abs() < 0.005 {
                continue;
            }
            match self.modify_stop_any(&st.order_ref, target).await {
                Ok(s) if s == "working" => {}
                Ok(s) => self.alert(
                    &st.strategy,
                    &format!(
                        "{}: moving the stop to {target:.2} came back {s}",
                        st.order_ref
                    ),
                ),
                Err(e) => self.alert(
                    &st.strategy,
                    &format!(
                        "{}: could not move the stop to {target:.2}: {e:#}",
                        st.order_ref
                    ),
                ),
            }
        }
        Ok(())
    }

    async fn cancel_orphan_stops(&self) -> Result<()> {
        for st in self.store.orders_with_status(self.mode, &["working"])? {
            if st.order_type != "STP" {
                continue;
            }
            if let Some(parent) = &st.parent_ref
                && self
                    .store
                    .order_by_ref(self.mode, parent)?
                    .is_some_and(|p| p.is_working())
            {
                continue;
            }
            if self.store.position(&st.strategy, self.mode, &st.symbol)? > 0.0 {
                continue;
            }
            let answer = self.cancel_any(&st.order_ref).await;
            self.alert(
                &st.strategy,
                &format!(
                    "{}: {} holds no {}; its stop was cancelled ({})",
                    st.order_ref,
                    st.strategy,
                    st.symbol,
                    match &answer {
                        Ok(a) => a.clone(),
                        Err(e) => format!("cancel failed: {e:#}"),
                    }
                ),
            );
        }
        Ok(())
    }

    fn mismatches(
        &self,
        broker: &[BrokerPosition],
        pending: &[(String, String, f64)],
    ) -> Result<Vec<(String, String, f64, f64)>> {
        use std::collections::BTreeMap;
        let mut books: BTreeMap<String, f64> = BTreeMap::new();
        for (_, sym, sh) in self.store.all_positions(self.mode)? {
            *books.entry(sym).or_default() += sh;
        }
        for (_, sym, sh) in pending {
            *books.entry(sym.clone()).or_default() += sh;
        }
        let mut at_broker = reconcile::fund_shares(broker);
        // The live account is Jeszie's own too: what it held outside the
        // program at the first live read-back is taken off (the live step).
        if self.mode == Mode::Live {
            let base = match self.store.live_baseline()? {
                Some(b) => b,
                None => {
                    let mut b: BTreeMap<String, f64> = BTreeMap::new();
                    for (sym, a) in &at_broker {
                        let own = a - books.get(sym).copied().unwrap_or(0.0);
                        if own.abs() > 1e-9 {
                            b.insert(sym.clone(), own);
                        }
                    }
                    let words = if b.is_empty() {
                        "the live account held nothing outside the program's books".to_string()
                    } else {
                        format!(
                            "the live account's own holdings, outside every book, kept apart from now on: {}",
                            b.iter()
                                .map(|(k, v)| format!("{k} {v}"))
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    };
                    self.store.set_live_baseline(&b, &words)?;
                    b
                }
            };
            for (sym, own) in base {
                *at_broker.entry(sym).or_default() -= own;
            }
        }
        let symbols: std::collections::BTreeSet<&String> =
            books.keys().chain(at_broker.keys()).collect();
        let mut out = vec![];
        for sym in symbols {
            let b = books.get(sym).copied().unwrap_or(0.0);
            let a = at_broker.get(sym).copied().unwrap_or(0.0);
            if (a - b).abs() < 1e-6 {
                continue;
            }
            out.push((
                format!(
                    "{sym}: the books hold {b}, the broker's {} account holds {a}",
                    self.mode
                ),
                sym.clone(),
                b,
                a,
            ));
        }
        Ok(out)
    }

    /// The books whose own unsettled orders in `symbol` can explain a gap of
    /// `gap` shares (broker minus books): orders gone or unknown, or filled
    /// with fewer shares booked than ordered. Empty when none can (then
    /// every book in the symbol is halted, as before).
    fn who_explains(&self, symbol: &str, gap: f64) -> Result<Vec<String>> {
        Ok(self.explaining(symbol, gap)?.into_keys().collect())
    }

    /// The books whose recent unsettled orders explain a gap, with their
    /// unsettled shares (signed); empty when they cannot cover it.
    /// The first session day of "the current or the last session".
    fn recent_since(&self) -> String {
        let today = calendar::ny((self.clock)()).0;
        calendar::session_day((self.clock)())
            .map(|d| d.min(today))
            .and_then(|d| {
                let mut p = d.pred_opt()?;
                while !calendar::is_trading_day(p) {
                    p = p.pred_opt()?;
                }
                Some(p)
            })
            .map(|d| d.to_string())
            .unwrap_or_default()
    }

    fn explaining(
        &self,
        symbol: &str,
        gap: f64,
    ) -> Result<std::collections::BTreeMap<String, f64>> {
        use std::collections::BTreeMap;
        // Only orders of the current or the last session: an old unsettled
        // order cannot absorb a fresh gap that is another book's.
        let since = self.recent_since();
        // Each book's unsettled shares, signed: a buy adds, a sell takes.
        let mut open: BTreeMap<String, f64> = BTreeMap::new();
        for o in self
            .store
            .orders_with_status(self.mode, &["gone", "unknown", "filled", "sending"])?
        {
            // On live, a stop the broker says filled, its fill unread, is a
            // gap like any other order's; paper is
            // as it was.
            if o.symbol != symbol
                || (self.mode == Mode::Paper && o.order_type == "STP" && o.status == "filled")
            {
                continue;
            }
            if o.session_day < since {
                continue;
            }
            let booked: f64 = self
                .store
                .fills(self.mode, &o.order_ref)?
                .iter()
                .map(|f| f.shares)
                .sum();
            let left = o.shares - booked;
            if left < 1e-9 {
                continue;
            }
            let signed = if o.side == Side::Buy { left } else { -left };
            *open.entry(o.strategy.clone()).or_default() += signed;
        }
        // Only books whose unsettled shares point the gap's way, and only if
        // together they can cover it.
        open.retain(|_, v| *v * gap > 1e-9);
        let could: f64 = open.values().map(|v| v.abs()).sum();
        if open.is_empty() || gap.abs() > could + 1e-6 {
            return Ok(BTreeMap::new());
        }
        Ok(open)
    }

    pub fn reconcile(
        &self,
        broker: &[BrokerPosition],
        pending: &[(String, String, f64)],
    ) -> Result<Vec<String>> {
        let mut halted: std::collections::BTreeSet<String> = Default::default();
        let mut problems = vec![];
        for (text, sym, b, a) in self.mismatches(broker, pending)? {
            let sym = &sym;
            let all = self.store.strategies_in(self.mode, sym)?;
            // A gap only one book's unsettled orders can explain halts that
            // book alone: Jeszie's own missed fill does not stop a bot's exit.
            let some = self.who_explains(sym, a - b)?;
            let others: Vec<String> = all.iter().filter(|s| !some.contains(s)).cloned().collect();
            // A narrowed halt says so, and who keeps trading: the gap is
            // pinned on a guess.
            let text = if !some.is_empty() && !others.is_empty() {
                format!(
                    "{text}. Halted: {} only, whose recent unsettled orders in {sym} could explain it; {} keep trading. If the gap is not theirs, the books of {} may be wrong too",
                    some.join(", "),
                    others.join(", "),
                    others.join(", ")
                )
            } else {
                text
            };
            let who = if some.is_empty() { all } else { some };
            problems.push(text.clone());
            if who.is_empty() {
                // Held outside every book (by hand, for example): noted, no halt.
                let day = (self.clock)().date_naive().to_string();
                if self.note_once("none", "outside_books", &format!("{sym}-{day}"), &text)? {
                    self.alert(
                        "system",
                        &format!("{text}; no strategy trades it, nothing halted"),
                    );
                }
                continue;
            }
            for s in who {
                // A strategy on alerts sends nothing: its mismatch is
                // reported and it carries on.
                if self.system().autonomy_for(&s, self.mode) == Autonomy::Alerts {
                    let day = (self.clock)().date_naive().to_string();
                    if self.note_once(
                        &s,
                        "mismatch_reported",
                        &format!("{s}-{sym}-{day}"),
                        &text,
                    )? {
                        self.alert(
                            &s,
                            &format!("{text}. {s} is on alerts: reported, not halted."),
                        );
                    }
                    continue;
                }
                if self
                    .store
                    .set_halt(&s, self.mode, "books_mismatch", &text)?
                {
                    self.alert(
                        &s,
                        &format!("{text}. {s} is halted: no new orders until they agree."),
                    );
                }
                halted.insert(s);
            }
        }
        for h in self.store.halts(None, self.mode)? {
            if h.reason == "books_mismatch" && !halted.contains(&h.strategy) {
                self.store
                    .clear_halt(&h.strategy, self.mode, "books_mismatch", "reconcile")?;
                self.alert(
                    &h.strategy,
                    &format!(
                        "{}: the books and the broker agree again; halt cleared.",
                        h.strategy
                    ),
                );
            }
        }
        Ok(problems)
    }

    /// Charge one night's margin interest to every book that has borrowed,
    /// at the rules' margin rate (bot1's, the only rate set). Once per night
    /// per book. Returns (strategy, amount) for the books charged.
    pub fn charge_margin_nights(
        &self,
        night: chrono::NaiveDate,
        nights: u32,
    ) -> Result<Vec<(String, f64)>> {
        let rate = self
            .system()
            .bot1
            .as_ref()
            .and_then(|b| b.margin_rate)
            .unwrap_or(0.0);
        let mut out = vec![];
        for book in self.store.books(self.mode)? {
            if rate <= 0.0 || book.cash >= 0.0 {
                continue;
            }
            let a = self.store.charge_interest(
                &book.strategy,
                self.mode,
                &night.to_string(),
                rate,
                |b| strategies::money::margin_interest(b, rate, nights as f64),
            )?;
            if a > 0.0 {
                out.push((book.strategy.clone(), a));
            }
        }
        Ok(out)
    }

    fn note_once(&self, strategy: &str, kind: &str, r#ref: &str, text: &str) -> Result<bool> {
        if !self.store.notes(kind, Some(r#ref))?.is_empty() {
            return Ok(false);
        }
        self.store
            .insert_note(strategy, self.mode, kind, r#ref, text)?;
        Ok(true)
    }
}

pub fn start_live<M: Messenger>(
    settings: &Settings,
    store: Arc<Store>,
    messenger: M,
    client: Client,
) -> Result<Engine<LinkPort, M>> {
    let mut cfg = LinkConfig::from_env(&settings.env, Mode::Live);
    cfg.client_id += client.offset();
    cfg.live_pin = store.live_account()?.map(|a| a.0);
    let port = start_link(cfg);
    let switch = LiveSwitch {
        mode: Mode::Live,
        mismatch: None,
    };
    Engine::new(
        settings,
        &switch,
        store,
        port,
        messenger,
        Arc::new(Utc::now),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Client {
    Service,
    OneOff,
}

impl Client {
    pub fn offset(self) -> i32 {
        match self {
            Client::Service => 0,
            Client::OneOff => 1,
        }
    }
}

pub fn start<M: Messenger>(
    root: &Path,
    messenger: M,
    client: Client,
) -> Result<Engine<LinkPort, M>> {
    let store = Arc::new(Store::open(&root.join("data/station.db"))?);
    let settings = load_settings(root, &store)?.0;
    let switch = settings.live_switch();
    let mut cfg = LinkConfig::from_env(&settings.env, switch.mode);
    cfg.client_id += client.offset();
    let port = start_link(cfg);
    Engine::new(
        &settings,
        &switch,
        store,
        port,
        messenger,
        Arc::new(Utc::now),
    )
}

#[cfg(test)]
mod client_id_tests {
    use super::*;

    #[test]
    fn the_alert_day_does_not_turn_over_at_utc_midnight() {
        use chrono::TimeZone;
        let utc = |d, h, m| Utc.with_ymd_and_hms(2026, 12, d, h, m, 0).unwrap();
        assert_eq!(alert_day(utc(7, 23, 59)), "2026-12-07");
        assert_eq!(alert_day(utc(8, 0, 1)), "2026-12-07");
        assert_eq!(alert_day(utc(8, 8, 59)), "2026-12-07");
        assert_eq!(alert_day(utc(8, 9, 0)), "2026-12-08");
    }

    #[test]
    fn every_client_id_is_its_own() {
        let mut all = CLIENT_OFFSETS.to_vec();
        assert!(all.contains(&Client::Service.offset()));
        assert!(all.contains(&Client::OneOff.offset()));
        all.sort();
        all.dedup();
        assert_eq!(all.len(), CLIENT_OFFSETS.len());
    }
}
