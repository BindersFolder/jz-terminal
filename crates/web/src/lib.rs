mod account_days;
pub mod accounts;
pub mod alert_pack;
pub mod alpaca_exits;
pub mod alpaca_market;
pub mod alpaca_ticket;
pub mod askj_market;
pub mod askj_studio;
pub mod auth;
pub mod bot_rule;
pub mod bots;
pub mod breaking;
pub mod broker;
pub mod chart_settings;
pub mod chat;
pub mod claude_tools;
pub mod crypto_switch;
pub mod data_budget;
pub mod devpins;
pub mod drawings;
pub mod exits;
pub mod fees;
pub mod haltlines;
pub mod halts;
pub mod hearth;
pub mod held;
pub mod inplay;
pub mod journal;
pub mod kalshi_page;
pub mod keepwarm;
mod kept;
pub mod keys;
pub mod layouts;
pub mod live;
pub mod logins;
pub mod logos;
pub mod looks;
pub mod mcp_server;
pub mod microstructure;
pub mod moomoo_gateway;
pub mod moomoo_market;
pub mod moomoo_trade_setup;
pub mod news_archive;
pub mod newsfeed;
pub mod no_news;
pub mod notices;
pub mod optionbook;
pub mod optionhand;
pub mod optionlimits;
pub mod optionticket;
mod ownorders;
pub mod pack;
pub mod pattern_bot;
pub mod picks;
mod proof;
pub mod qt;
pub mod reconcile;
pub mod replay_history;
pub mod replays;
pub mod research;
pub mod scan;
pub mod scanner;
pub mod schwab_market;
pub mod schwab_page;
pub(crate) mod schwab_stream;
pub mod schwab_ticket;
pub mod schwab_tools;
pub mod screener;
pub mod stock_look;
pub mod ticket_guard;
pub mod tradelog;
pub mod vendors;
pub mod watches;
pub mod webauthn;
pub mod webull_exits;
pub mod webull_market;
pub mod webull_ticket;
pub mod workspace;

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ::broker::OrderKind;
use alerts::Messenger;
use anyhow::Result;
use axum::extract::{ConnectInfo, Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use engine::{BookKey, Intent, OrderPort, Outcome, Previewed, calendar};
use host::Host;
use serde::Deserialize;
use serde_json::{Value, json};
use station_core::{
    Autonomy, ExclusionItem, Exclusions, Limits, Mode, Side, SystemSettings, envfile,
};

mod files {
    include!(concat!(env!("OUT_DIR"), "/screen_files.rs"));
}

pub const BUILD: &str = env!("STATION_BUILD");

pub const PORT: u16 = 8770;

pub const BOOKS: &[&str] = &["bot1", "bot1_ai", "claude", "me"];

pub(crate) const BY: &str = "Jeszie (screen)";
const READ_TIMEOUT: Duration = Duration::from_secs(25);
const CHART_FOR: Duration = Duration::from_secs(600);
pub const CHARTS_KEPT: usize = 200;
pub const IBKR_PANEL_PER_MINUTE: usize = 30;

type TicketShown = (Instant, Vec<String>, Option<i64>);

pub struct Inner<P: OrderPort, M: Messenger + Clone> {
    this: std::sync::Weak<Self>,
    pub host: Arc<Host<P, M>>,
    me: BookKey,
    root: PathBuf,
    mode: Mode,
    sessions: auth::Sessions,
    tries: Mutex<auth::Tries>,
    reads: tokio::sync::Semaphore,
    charts: Mutex<HashMap<String, (Instant, Value)>>,
    chart_reads: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    pub(crate) poll_read_back: Mutex<Option<Instant>>,
    hashing: tokio::sync::Semaphore,
    previews: Mutex<HashMap<String, Instant>>,
    ticket_shown: Mutex<HashMap<String, TicketShown>>,
    change_quotes: Mutex<HashMap<String, chrono::DateTime<chrono::Utc>>>,
    options: optionticket::OptState,
    hand: optionhand::HandState,
    telegram_tested: Mutex<Option<Instant>>,
    pub(crate) kalshi_tested: Mutex<Option<Instant>>,
    pub(crate) kalshi: kalshi_page::KState,
    pub https_address: String,
    conn: Mutex<Option<(Instant, Conn)>>,
    conn_checking: std::sync::atomic::AtomicBool,
    pub(crate) quotes: Mutex<HashMap<String, (Instant, Value)>>,
    pub(crate) quotes_reading: Mutex<std::collections::HashSet<String>>,
    pub(crate) chat: chat::Chat,
    pub(crate) askj_market: askj_market::State,
    pub(crate) spend: chat::Reserved,
    faults: Mutex<std::collections::HashSet<&'static str>>,
    pub(crate) alpaca_delete_failed: Mutex<Option<String>>,
    tests_answered_here: std::sync::atomic::AtomicBool,
    pub live: live::LiveSlot<P, M>,
    pub(crate) looks: looks::Looks,
    pub(crate) research: research::Desk,
    pub schwab: schwab_page::SState,
    pub(crate) keys: keys::Challenges,
    pub alpaca: alpaca_ticket::AState,
    pub alpaca_market: alpaca_market::MState,
    pub(crate) scanner: scanner::engine::Handle,
    pub(crate) alert_pack_running: std::sync::atomic::AtomicBool,
    pub webull: webull_ticket::WState,
    pub moomoo: moomoo_market::MState,
    pub price_history: replay_history::HState,
    pub moomoo_trade: moomoo_trade_setup::TState,
    pub(crate) ibkr_reads: Mutex<VecDeque<Instant>>,
    pub news_live: newsfeed::NewsLive,
    pub(crate) halts: Mutex<halts::Halts>,
    pub(crate) exit_feeds: exits::Feeds,
    pub(crate) accounts: accounts::AState,
    pub(crate) days: account_days::DState,
    pub bots: bots::Bots,
    pub inplay: inplay::InPlay,
    pub picks: picks::Picks,
}

pub type App<P, M> = Arc<Inner<P, M>>;

impl<P: OrderPort, M: Messenger + Clone> Inner<P, M> {
    pub(crate) fn app(&self) -> App<P, M> {
        self.this.upgrade().expect("the app is alive")
    }
}

pub fn app<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    host: Arc<Host<P, M>>,
    me: BookKey,
    https_address: &str,
) -> Result<App<P, M>> {
    if me.strategy() != "me" {
        anyhow::bail!("the screen takes the me book's key only");
    }
    host.engine.store.abandon_unfinished_chats()?;
    host.engine.store.research_abandon_running()?;
    let sessions = auth::Sessions::open(&host.engine.store, chrono::Utc::now())?;
    let root = std::env::var_os("STATION_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    Ok(Arc::new_cyclic(|this| Inner {
        this: this.clone(),
        mode: host.engine.mode(),
        root: host_root(&host).unwrap_or(root),
        host,
        me,
        sessions,
        tries: Default::default(),
        reads: tokio::sync::Semaphore::new(2),
        charts: Default::default(),
        chart_reads: Default::default(),
        poll_read_back: Default::default(),
        hashing: tokio::sync::Semaphore::new(1),
        previews: Default::default(),
        ticket_shown: Default::default(),
        change_quotes: Default::default(),
        options: Default::default(),
        hand: Default::default(),
        telegram_tested: Mutex::new(None),
        kalshi_tested: Mutex::new(None),
        kalshi: Default::default(),
        https_address: https_address.to_string(),
        conn: Mutex::new(None),
        conn_checking: Default::default(),
        quotes: Default::default(),
        quotes_reading: Default::default(),
        chat: Default::default(),
        askj_market: Default::default(),
        spend: Default::default(),
        faults: Default::default(),
        alpaca_delete_failed: Default::default(),
        tests_answered_here: Default::default(),
        live: Default::default(),
        looks: Default::default(),
        research: Default::default(),
        schwab: Default::default(),
        keys: Default::default(),
        alpaca: Default::default(),
        alpaca_market: Default::default(),
        scanner: Default::default(),
        alert_pack_running: Default::default(),
        webull: Default::default(),
        moomoo: Default::default(),
        price_history: Default::default(),
        moomoo_trade: Default::default(),
        ibkr_reads: Default::default(),
        news_live: Default::default(),
        halts: Default::default(),
        exit_feeds: Default::default(),
        accounts: Default::default(),
        days: Default::default(),
        bots: Default::default(),
        inplay: Default::default(),
        picks: Default::default(),
    }))
}

fn host_root<P: OrderPort, M: Messenger + Clone>(h: &Host<P, M>) -> Option<PathBuf> {
    Some(h.root().to_path_buf())
}

/// The screen's port. A program that is just ending can still have it, so it is tried again for a
/// while.
pub async fn hold_port(
    addr: SocketAddr,
    within: Duration,
) -> std::io::Result<tokio::net::TcpListener> {
    let until = std::time::Instant::now() + within;
    loop {
        match tokio::net::TcpListener::bind(addr).await {
            Err(_) if std::time::Instant::now() < until => {
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
            done => return done,
        }
    }
}

/// Serves the screen on the port held for it, and starts what works beside it: the watching of the
/// stops too, which two copies of the program must never do at once.
pub async fn serve<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: App<P, M>,
    listener: tokio::net::TcpListener,
) -> Result<()> {
    for line in station_core::envfile::remove_left_temps(&app.root).lines() {
        eprintln!("screen: {line}");
    }
    newsfeed::start(&app);
    looks::start(&app);
    watches::start(&app);
    pack::start(&app);
    account_days::start(&app);
    kalshi_page::start(&app);
    kalshi_page::warm(&app);
    research::start(&app);
    schwab_page::start(&app);
    schwab_ticket::start(&app);
    alpaca_ticket::start(&app);
    webull_ticket::start(&app);
    moomoo_trade_setup::start(&app);
    optionticket::start_hold(&app);
    scanner::service::start(&app);
    haltlines::start(&app);
    alert_pack::start(&app);
    bots::start(&app);
    let stopper = Arc::clone(&app);
    let served = axum::serve(
        listener,
        router(app).into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await;
    newsfeed::stop(&stopper, Duration::from_secs(3)).await;
    served?;
    Ok(())
}

pub fn router<P: OrderPort + 'static, M: Messenger + Clone + 'static>(app: App<P, M>) -> Router {
    Router::new()
        .route("/api/session", get(session::<P, M>))
        .route("/api/setup/password", post(setup_password::<P, M>))
        .route("/api/setup/password/change", post(change_password::<P, M>))
        .route("/api/login", post(login::<P, M>))
        .route("/api/login/key/begin", post(keys::login_begin::<P, M>))
        .route("/api/login/key", post(keys::login::<P, M>))
        .route("/api/keys", get(keys::list::<P, M>))
        .route("/api/keys/add/begin", post(keys::add_begin::<P, M>))
        .route("/api/keys/add/finish", post(keys::add_finish::<P, M>))
        .route("/api/keys/remove", post(keys::remove::<P, M>))
        .route("/api/keys/switch", post(keys::switch::<P, M>))
        .route("/api/keys/tap", post(keys::tap_begin::<P, M>))
        .route("/api/logout", post(logout::<P, M>))
        .route("/api/setup/status", get(setup_status::<P, M>))
        .route("/api/setup/telegram", post(setup_telegram::<P, M>))
        .route("/api/setup/telegram/test", post(telegram_test::<P, M>))
        .route("/api/setup/news", post(news_switch::<P, M>))
        .route(
            "/api/setup/news-ticker",
            post(newsfeed::set_news_ticker::<P, M>),
        )
        .route(
            "/api/setup/accounts-shown",
            get(accounts::shown::<P, M>).post(accounts::set_shown::<P, M>),
        )
        .route("/api/setup/vendor", post(vendor_key::<P, M>))
        .route(
            "/api/setup/sec-email",
            post(newsfeed::set_sec_email::<P, M>),
        )
        .route(
            "/api/setup/sec-email/remove",
            post(newsfeed::remove_sec_email::<P, M>),
        )
        .route(
            "/api/setup/paper-account/pin",
            post(pin_paper_account::<P, M>),
        )
        .route("/api/setup/disconnect", post(logins::disconnect::<P, M>))
        .route("/api/setup/kalshi", post(kalshi_page::save::<P, M>))
        .route("/api/setup/kalshi/test", post(kalshi_page::test::<P, M>))
        .route("/api/setup/kalshi/site", post(kalshi_page::site::<P, M>))
        .route("/api/setup/schwab", get(schwab_page::get_status::<P, M>))
        .route("/api/setup/schwab/key", post(schwab_page::save_key::<P, M>))
        .route(
            "/api/setup/schwab/callback",
            post(schwab_page::save_callback::<P, M>),
        )
        .route(
            "/api/setup/schwab/return",
            post(schwab_page::come_back::<P, M>),
        )
        .route(
            "/api/setup/schwab/signout",
            post(schwab_page::sign_out::<P, M>),
        )
        .route("/api/setup/schwab/test", post(schwab_page::test::<P, M>))
        .route(
            "/api/setup/schwab/askj",
            post(schwab_page::set_askj::<P, M>),
        )
        .route("/schwab/signin", get(schwab_page::sign_in::<P, M>))
        .route("/schwab/callback", get(schwab_page::callback_page))
        .route("/schwab/callback/", get(schwab_page::callback_page))
        .route("/schwab/callback.js", get(schwab_page::callback_js))
        .route("/api/accounts", get(accounts::view::<P, M>))
        .route("/api/kalshi", get(kalshi_page::view::<P, M>))
        .route("/api/kalshi/site", get(kalshi_page::site_now::<P, M>))
        .route("/api/kalshi/search", get(kalshi_page::search::<P, M>))
        .route("/api/kalshi/market", get(kalshi_page::market::<P, M>))
        .route("/api/kalshi/pick", get(kalshi_page::pick::<P, M>))
        .route("/api/kalshi/stream", get(kalshi_page::stream::<P, M>))
        .route(
            "/api/kalshi/finder/categories",
            get(kalshi_page::finder_categories::<P, M>),
        )
        .route(
            "/api/kalshi/finder/series",
            get(kalshi_page::finder_series::<P, M>),
        )
        .route(
            "/api/kalshi/finder/markets",
            get(kalshi_page::finder_markets::<P, M>),
        )
        .route("/api/kalshi/history", get(kalshi_page::history::<P, M>))
        .route("/api/kalshi/book", get(kalshi_page::book::<P, M>))
        .route("/api/kalshi/trades", get(kalshi_page::trades::<P, M>))
        .route("/api/kalshi/terms", get(kalshi_page::terms::<P, M>))
        .route("/api/kalshi/names", get(kalshi_page::names::<P, M>))
        .route("/api/kalshi/follow", get(kalshi_page::follow::<P, M>))
        .route("/api/kalshi/index", get(kalshi_page::index::<P, M>))
        .route(
            "/api/kalshi/perps/market",
            get(kalshi_page::perps_market::<P, M>),
        )
        .route(
            "/api/kalshi/perps/history",
            get(kalshi_page::perps_history::<P, M>),
        )
        .route("/api/kalshi/prices", get(kalshi_page::prices::<P, M>))
        .route("/api/kalshi/money", get(kalshi_page::money::<P, M>))
        .route("/api/kalshi/perps", get(kalshi_page::perps::<P, M>))
        .route(
            "/api/kalshi/perps/prices",
            get(kalshi_page::perps_prices::<P, M>),
        )
        .route("/api/kalshi/preview", post(kalshi_page::preview::<P, M>))
        .route("/api/kalshi/send", post(kalshi_page::send::<P, M>))
        .route("/api/kalshi/cancel", post(kalshi_page::cancel::<P, M>))
        .route("/api/kalshi/close", post(kalshi_page::close::<P, M>))
        .route(
            "/api/kalshi/cancel-all",
            post(kalshi_page::cancel_all::<P, M>),
        )
        .route(
            "/api/kalshi/sell-everything",
            post(kalshi_page::sell_everything::<P, M>),
        )
        .route("/api/kalshi/move", post(kalshi_page::move_cash::<P, M>))
        .route(
            "/api/setup/kalshi/event-cap",
            get(kalshi_page::get_event_cap::<P, M>).post(kalshi_page::set_event_cap::<P, M>),
        )
        .route("/api/kalshi/limits", post(kalshi_page::set_limits::<P, M>))
        .route("/api/kalshi/live", post(kalshi_page::live::<P, M>))
        .route(
            "/api/kalshi/stops/{id}/cancel",
            post(kalshi_page::stop_cancel::<P, M>),
        )
        .route(
            "/api/kalshi/stops/disarm",
            post(kalshi_page::stops_disarm::<P, M>),
        )
        .route("/api/live", get(live::state::<P, M>))
        .route("/api/live/login", post(live::login::<P, M>))
        .route("/api/live/release", post(live::release::<P, M>))
        .route("/api/live/retry", post(live::retry::<P, M>))
        .route("/api/live/connect", post(live::connect::<P, M>))
        .route(
            "/api/strategies/switch-cancel",
            post(live::cancel_switch::<P, M>),
        )
        .route("/api/live/own-trade", post(live::own_trade::<P, M>))
        .route("/api/reconcile/look", post(reconcile::look::<P, M>))
        .route("/api/reconcile/books", post(reconcile::books::<P, M>))
        .route("/api/reconcile/undo", post(reconcile::undo::<P, M>))
        .route(
            "/api/reconcile/order/preview",
            post(reconcile::order_preview::<P, M>),
        )
        .route(
            "/api/reconcile/order/send",
            post(reconcile::order_send::<P, M>),
        )
        .route("/api/reconcile/cash", post(reconcile::cash::<P, M>))
        .route("/api/strategies/mode", post(live::set_mode::<P, M>))
        .route("/api/limits/live", post(live::set_live_settings::<P, M>))
        .route("/api/setup/vendor/test", post(vendor_test::<P, M>))
        .route("/api/desk", get(desk::<P, M>))
        .route(
            "/api/dev/pins",
            get(devpins::list::<P, M>).post(devpins::create::<P, M>),
        )
        .route("/api/dev/pins/{id}/resolve", post(devpins::resolve::<P, M>))
        .route("/api/dev/pins/{id}/delete", post(devpins::remove::<P, M>))
        .route("/api/pattern-bot", get(pattern_bot::view::<P, M>))
        .route(
            "/api/pattern-bot/config",
            post(pattern_bot::set_config::<P, M>),
        )
        .route(
            "/api/pattern-bot/trades/{id}/close",
            post(pattern_bot::close_trade::<P, M>),
        )
        .route("/api/pattern-bot/reset", post(pattern_bot::reset::<P, M>))
        .route("/api/market/search", get(market_search::<P, M>))
        .route("/api/market/info", get(market_info::<P, M>))
        .route("/api/market/bars", get(market_bars::<P, M>))
        .route("/api/schwab/chart", get(schwab_market::chart::<P, M>))
        .route("/api/schwab/quote", get(schwab_market::quote::<P, M>))
        .route("/api/schwab/stream", get(schwab_market::stream::<P, M>))
        .route("/api/schwab/chain", get(schwab_market::chain::<P, M>))
        .route(
            "/api/alpaca/trading",
            get(alpaca_ticket::get_trading::<P, M>).post(alpaca_ticket::set_trading::<P, M>),
        )
        .route("/api/alpaca/test", post(alpaca_ticket::test::<P, M>))
        .route("/api/alpaca/ticket", get(alpaca_ticket::view::<P, M>))
        .route("/api/alpaca/preview", post(alpaca_ticket::preview::<P, M>))
        .route("/api/alpaca/send", post(alpaca_ticket::send::<P, M>))
        .route("/api/alpaca/press", post(alpaca_ticket::press::<P, M>))
        .route(
            "/api/alpaca/live/press",
            post(alpaca_ticket::live_press::<P, M>),
        )
        .route("/api/alpaca/cancel", post(alpaca_ticket::cancel::<P, M>))
        .route("/api/alpaca/end", post(alpaca_ticket::end::<P, M>))
        .route(
            "/api/alpaca/live/trading",
            get(alpaca_ticket::live_get_trading::<P, M>)
                .post(alpaca_ticket::live_set_trading::<P, M>),
        )
        .route(
            "/api/alpaca/live/cap",
            post(alpaca_ticket::live_set_cap::<P, M>),
        )
        .route(
            "/api/alpaca/live/ticket",
            get(alpaca_ticket::live_view::<P, M>),
        )
        .route(
            "/api/alpaca/live/preview",
            post(alpaca_ticket::live_preview::<P, M>),
        )
        .route(
            "/api/alpaca/live/arm",
            post(alpaca_ticket::live_arm::<P, M>),
        )
        .route(
            "/api/alpaca/live/send",
            post(alpaca_ticket::live_send::<P, M>),
        )
        .route(
            "/api/alpaca/live/cancel",
            post(alpaca_ticket::live_cancel::<P, M>),
        )
        .route(
            "/api/alpaca/live/end",
            post(alpaca_ticket::live_end::<P, M>),
        )
        .route(
            "/api/alpaca/live/exits",
            get(alpaca_exits::live_exits::<P, M>).post(alpaca_exits::set_live_exits::<P, M>),
        )
        .route(
            "/api/alpaca/exits/preview",
            post(alpaca_exits::exits_preview::<P, M>),
        )
        .route(
            "/api/alpaca/exits/start",
            post(alpaca_exits::exits_start::<P, M>),
        )
        .route(
            "/api/alpaca/exits/move",
            post(alpaca_exits::exits_move::<P, M>),
        )
        .route(
            "/api/alpaca/exits/sell-now",
            post(alpaca_exits::exits_sell_now::<P, M>),
        )
        .route(
            "/api/alpaca/exits/remove",
            post(alpaca_exits::exits_remove::<P, M>),
        )
        .route(
            "/api/alpaca/exits/resume",
            post(alpaca_exits::exits_resume::<P, M>),
        )
        .route(
            "/api/alpaca/exits/off-all",
            post(alpaca_exits::exits_off_all::<P, M>),
        )
        .route(
            "/api/setup/exit-preset",
            get(exits::exit_preset::<P, M>).post(exits::set_exit_preset::<P, M>),
        )
        .route(
            "/api/webull/trading",
            get(webull_ticket::get_trading::<P, M>).post(webull_ticket::set_trading::<P, M>),
        )
        .route(
            "/api/crypto/trading",
            get(crypto_switch::get::<P, M>).post(crypto_switch::set::<P, M>),
        )
        .route("/api/alpaca/coins", get(alpaca_ticket::coins::<P, M>))
        .route("/api/webull/coins", get(webull_ticket::coins::<P, M>))
        .route("/api/webull/test", post(webull_ticket::test::<P, M>))
        .route("/api/webull/ticket", get(webull_ticket::view::<P, M>))
        .route("/api/webull/preview", post(webull_ticket::preview::<P, M>))
        .route("/api/webull/send", post(webull_ticket::send::<P, M>))
        .route("/api/webull/press", post(webull_ticket::press::<P, M>))
        .route(
            "/api/webull/live/press",
            post(webull_ticket::live_press::<P, M>),
        )
        .route("/api/webull/cancel", post(webull_ticket::cancel::<P, M>))
        .route("/api/webull/end", post(webull_ticket::end::<P, M>))
        .route(
            "/api/webull/live/trading",
            get(webull_ticket::live_get_trading::<P, M>)
                .post(webull_ticket::live_set_trading::<P, M>),
        )
        .route(
            "/api/webull/live/cap",
            post(webull_ticket::live_set_cap::<P, M>),
        )
        .route(
            "/api/webull/live/ticket",
            get(webull_ticket::live_view::<P, M>),
        )
        .route(
            "/api/webull/live/preview",
            post(webull_ticket::live_preview::<P, M>),
        )
        .route(
            "/api/webull/live/arm",
            post(webull_ticket::live_arm::<P, M>),
        )
        .route(
            "/api/webull/live/send",
            post(webull_ticket::live_send::<P, M>),
        )
        .route(
            "/api/webull/live/cancel",
            post(webull_ticket::live_cancel::<P, M>),
        )
        .route(
            "/api/webull/live/end",
            post(webull_ticket::live_end::<P, M>),
        )
        .route(
            "/api/webull/live/exits",
            get(webull_exits::live_exits::<P, M>).post(webull_exits::set_live_exits::<P, M>),
        )
        .route(
            "/api/webull/exits/preview",
            post(webull_exits::exits_preview::<P, M>),
        )
        .route(
            "/api/webull/exits/start",
            post(webull_exits::exits_start::<P, M>),
        )
        .route(
            "/api/webull/exits/move",
            post(webull_exits::exits_move::<P, M>),
        )
        .route(
            "/api/webull/exits/sell-now",
            post(webull_exits::exits_sell_now::<P, M>),
        )
        .route(
            "/api/webull/exits/remove",
            post(webull_exits::exits_remove::<P, M>),
        )
        .route(
            "/api/webull/exits/resume",
            post(webull_exits::exits_resume::<P, M>),
        )
        .route(
            "/api/webull/exits/off-all",
            post(webull_exits::exits_off_all::<P, M>),
        )
        .route(
            "/api/webull/live/access",
            get(webull_market::status::<P, M>).post(webull_market::request::<P, M>),
        )
        .route(
            "/api/webull/live/access/check",
            post(webull_market::check::<P, M>),
        )
        .route(
            "/api/webull/live/access/forget",
            post(webull_market::forget::<P, M>),
        )
        .route("/api/webull/quotes", get(webull_market::quotes::<P, M>))
        .route("/api/webull/ticks", get(webull_market::ticks::<P, M>))
        .route("/api/moomoo/status", get(moomoo_market::status::<P, M>))
        .route("/api/moomoo/test", post(moomoo_market::test::<P, M>))
        .route("/api/moomoo/quotes", get(moomoo_market::quotes::<P, M>))
        .route(
            "/api/alpaca/market/status",
            get(alpaca_market::status::<P, M>),
        )
        .route("/api/alpaca/quotes", get(alpaca_market::quotes::<P, M>))
        .route("/api/alpaca/trades", get(alpaca_market::trades::<P, M>))
        .route("/api/alpaca/stream", get(alpaca_market::stream::<P, M>))
        .route("/api/qt/compute", post(qt::compute::<P, M>))
        .route("/api/qt/backtest", post(qt::backtest::<P, M>))
        .route("/api/moomoo/live", get(moomoo_market::live::<P, M>))
        .route("/api/moomoo/stream", get(moomoo_market::stream::<P, M>))
        .route(
            "/api/moomoo/gateway/stream",
            get(moomoo_gateway::stream::<P, M>),
        )
        .route("/api/moomoo/book", get(moomoo_market::book::<P, M>))
        .route("/api/moomoo/ticks", get(moomoo_market::ticks::<P, M>))
        .route("/api/moomoo/quota", get(moomoo_market::quota::<P, M>))
        .route("/api/moomoo/news", get(moomoo_market::news::<P, M>))
        .route(
            "/api/moomoo/trade-key",
            get(moomoo_trade_setup::status::<P, M>),
        )
        .route(
            "/api/moomoo/trade-test",
            post(moomoo_trade_setup::test::<P, M>),
        )
        .route(
            "/api/moomoo/live/trading",
            get(moomoo_trade_setup::live_trading::<P, M>)
                .post(moomoo_trade_setup::set_live_trading::<P, M>),
        )
        .route(
            "/api/moomoo/live/cap",
            post(moomoo_trade_setup::set_live_cap::<P, M>),
        )
        .route("/api/schwab/ticket", get(schwab_ticket::view::<P, M>))
        .route(
            "/api/schwab/ticket/instrument",
            get(schwab_ticket::instrument::<P, M>),
        )
        .route(
            "/api/schwab/ticket/preview",
            post(schwab_ticket::preview::<P, M>),
        )
        .route(
            "/api/schwab/ticket/confirm",
            post(schwab_ticket::confirm::<P, M>),
        )
        .route("/api/schwab/ticket/end", post(schwab_ticket::end::<P, M>))
        .route(
            "/api/schwab/ticket/cancel",
            post(schwab_ticket::cancel::<P, M>),
        )
        .route(
            "/api/schwab/ticket/cancel/confirm",
            post(schwab_ticket::cancel_confirm::<P, M>),
        )
        .route(
            "/api/schwab/ticket/release",
            post(schwab_ticket::release::<P, M>),
        )
        .route(
            "/api/schwab/ticket/limits",
            get(schwab_ticket::get_limits::<P, M>).post(schwab_ticket::set_limits::<P, M>),
        )
        .route(
            "/api/schwab/ticket/trading",
            get(schwab_ticket::get_trading::<P, M>).post(schwab_ticket::set_trading::<P, M>),
        )
        .route(
            "/api/schwab/ticket/draft/dismiss",
            post(schwab_ticket::dismiss_draft::<P, M>),
        )
        .route("/api/ticket/preview", post(ticket_preview::<P, M>))
        .route("/api/ticket/send", post(ticket_send::<P, M>))
        .route("/api/ticket/cancel", post(ownorders::cancel::<P, M>))
        .route("/api/options/book", get(optionbook::book::<P, M>))
        .route("/api/options/hand", get(optionhand::get::<P, M>))
        .route(
            "/api/options/hand/my-trade/preview",
            post(optionhand::my_trade_preview::<P, M>),
        )
        .route(
            "/api/options/hand/my-trade/confirm",
            post(optionhand::my_trade_confirm::<P, M>),
        )
        .route(
            "/api/options/hand/undo/preview",
            post(optionhand::undo_preview::<P, M>),
        )
        .route(
            "/api/options/hand/undo/confirm",
            post(optionhand::undo_confirm::<P, M>),
        )
        .route(
            "/api/options/hand/missed-fill/preview",
            post(optionhand::missed_fill_preview::<P, M>),
        )
        .route(
            "/api/options/hand/missed-fill/confirm",
            post(optionhand::missed_fill_confirm::<P, M>),
        )
        .route(
            "/api/options/hand/take-back/preview",
            post(optionhand::take_back_preview::<P, M>),
        )
        .route(
            "/api/options/hand/take-back/confirm",
            post(optionhand::take_back_confirm::<P, M>),
        )
        .route(
            "/api/options/hand/checked/preview",
            post(optionhand::checked_preview::<P, M>),
        )
        .route(
            "/api/options/hand/checked/confirm",
            post(optionhand::checked_confirm::<P, M>),
        )
        .route(
            "/api/options/hand/swap/preview",
            post(optionhand::swap_preview::<P, M>),
        )
        .route(
            "/api/options/hand/swap/confirm",
            post(optionhand::swap_confirm::<P, M>),
        )
        .route(
            "/api/options/hand/book-beside/preview",
            post(optionhand::book_beside_preview::<P, M>),
        )
        .route(
            "/api/options/hand/book-beside/confirm",
            post(optionhand::book_beside_confirm::<P, M>),
        )
        .route(
            "/api/options/hand/take-out/preview",
            post(optionhand::take_out_preview::<P, M>),
        )
        .route(
            "/api/options/hand/take-out/confirm",
            post(optionhand::take_out_confirm::<P, M>),
        )
        .route(
            "/api/options/hand/did-not-fill/preview",
            post(optionhand::did_not_fill_preview::<P, M>),
        )
        .route(
            "/api/options/hand/did-not-fill/confirm",
            post(optionhand::did_not_fill_confirm::<P, M>),
        )
        .route(
            "/api/limits/options",
            get(optionlimits::get::<P, M>).post(optionlimits::set::<P, M>),
        )
        .route(
            "/api/ticket/option/preview",
            post(optionticket::preview::<P, M>),
        )
        .route("/api/ticket/option/send", post(optionticket::send::<P, M>))
        .route(
            "/api/ticket/option/cancel",
            post(optionticket::cancel::<P, M>),
        )
        .route(
            "/api/ticket/change/preview",
            post(ownorders::change_preview::<P, M>),
        )
        .route(
            "/api/ticket/change/confirm",
            post(ownorders::change_confirm::<P, M>),
        )
        .route(
            "/api/ticket/price/look",
            post(ownorders::price_look::<P, M>),
        )
        .route(
            "/api/ticket/price/take",
            post(ownorders::price_take::<P, M>),
        )
        .route("/api/strategies", get(strategies::<P, M>))
        .route(
            "/api/limits",
            get(limits_get::<P, M>).post(limits_post::<P, M>),
        )
        .route("/api/exclusions", post(exclusions_post::<P, M>))
        .route("/api/exclusions/allow", post(allow_post::<P, M>))
        .route("/api/exclusions/allow/revoke", post(allow_revoke::<P, M>))
        .route("/api/logs", get(logs::<P, M>))
        .route("/api/fills/candidates", get(fill_candidates::<P, M>))
        .route("/api/fills/manual", post(manual_fill::<P, M>))
        .route("/api/fills/manual/take-back", post(take_back::<P, M>))
        .route(
            "/api/replays",
            get(replays::list::<P, M>)
                .post(replays::create::<P, M>)
                .layer(axum::extract::DefaultBodyLimit::max(8 * 1024 * 1024)),
        )
        .route("/api/replays/executions", get(replays::executions::<P, M>))
        .route(
            "/api/replays/history",
            get(replay_history::list::<P, M>).post(replay_history::create::<P, M>),
        )
        .route(
            "/api/replays/{id}",
            get(replays::detail::<P, M>).post(replays::edit::<P, M>),
        )
        .route("/api/replays/{id}/delete", post(replays::delete::<P, M>))
        .route("/api/replays/{id}/notes", post(replays::add_note::<P, M>))
        .route(
            "/api/replays/{id}/notes/{note_id}",
            post(replays::edit_note::<P, M>),
        )
        .route(
            "/api/replays/{id}/notes/{note_id}/delete",
            post(replays::delete_note::<P, M>),
        )
        .route(
            "/api/drawings",
            get(drawings::list::<P, M>).post(drawings::create::<P, M>),
        )
        .route("/api/drawings/plain", get(drawings::plain::<P, M>))
        .route("/api/drawings/{id}", post(drawings::edit::<P, M>))
        .route("/api/drawings/{id}/delete", post(drawings::delete::<P, M>))
        .route("/api/drawings/{id}/hide", post(drawings::hide::<P, M>))
        .route(
            "/api/layouts",
            get(layouts::list::<P, M>).post(layouts::save::<P, M>),
        )
        .route("/api/layouts/{name}", get(layouts::one::<P, M>))
        .route("/api/layouts/{name}/rename", post(layouts::rename::<P, M>))
        .route("/api/layouts/{name}/delete", post(layouts::delete::<P, M>))
        .route(
            "/api/layout-marks",
            get(layouts::marks::<P, M>).post(layouts::set_marks::<P, M>),
        )
        .route(
            "/api/notices",
            get(notices::get::<P, M>).post(notices::save::<P, M>),
        )
        .route(
            "/api/chart-settings",
            get(chart_settings::get::<P, M>).post(chart_settings::save::<P, M>),
        )
        .route(
            "/api/setup/ticket-guards",
            get(ticket_guard::get::<P, M>).post(ticket_guard::save::<P, M>),
        )
        .route(
            "/api/setup/ticket-guards/morning-check",
            post(ticket_guard::morning_check::<P, M>),
        )
        .route("/api/data-budget", get(data_budget::get::<P, M>))
        .route("/api/workspace", get(workspace::workspace::<P, M>))
        .route("/api/quotes", get(workspace::quotes::<P, M>))
        .route("/api/ticket/quote", get(workspace::ticket_quote::<P, M>))
        .route("/api/clock", get(workspace::clock::<P, M>))
        .route("/api/news", get(newsfeed::list::<P, M>))
        .route("/api/news/stream", get(newsfeed::stream::<P, M>))
        .route("/api/news/look", post(newsfeed::look::<P, M>))
        .route("/api/news/story", get(newsfeed::story::<P, M>))
        .route("/api/news/filing", get(newsfeed::filing::<P, M>))
        .route("/api/news/exhibit", get(newsfeed::exhibit::<P, M>))
        .route("/api/news/archive", get(news_archive::archive::<P, M>))
        .route("/api/news/trending", get(news_archive::trending::<P, M>))
        .route("/api/news/logo", get(logos::logo::<P, M>))
        .route("/api/news/scoreboard", get(newsfeed::scoreboard::<P, M>))
        .route("/api/halts", get(halts::list::<P, M>))
        .route("/api/haltlines", get(haltlines::list::<P, M>))
        .route(
            "/api/inplay",
            get(inplay::inplay_get::<P, M>).post(inplay::inplay_set::<P, M>),
        )
        .route("/api/inplay/stock", get(inplay::inplay_stock::<P, M>))
        .route(
            "/api/picks",
            get(picks::picks_get::<P, M>).post(picks::picks_set::<P, M>),
        )
        .route("/api/inplay/read", post(inplay::inplay_read::<P, M>))
        .route("/api/bots", get(bots::bots_list::<P, M>))
        .route("/api/bots/words", post(bots::bot_words::<P, M>))
        .route("/api/bots/numbers", post(bots::bot_numbers_set::<P, M>))
        .route("/api/bots/{id}", get(bots::bot_one::<P, M>))
        .route("/api/bots/{id}/rule", post(bots::bot_rule_set::<P, M>))
        .route("/api/bots/{id}/move", post(bots::bot_move::<P, M>))
        .route("/api/scan", get(scan::scan::<P, M>))
        .route("/api/scanner", get(scanner::service::view::<P, M>))
        .route("/api/scanner/focus", post(picks::focus_symbol::<P, M>))
        .route("/api/scanner/hod", get(scanner::hod::view::<P, M>))
        .route(
            "/api/scanner/hod/export.csv",
            get(scanner::hod::export_csv::<P, M>),
        )
        .route("/api/scanner/settings", post(scanner::service::set::<P, M>))
        .route("/api/scanner/quote", get(scanner::panel::quote::<P, M>))
        .route("/api/scanner/tape", get(scanner::panel::tape::<P, M>))
        .route("/api/scanner/news", post(scanner::panel::ask_news::<P, M>))
        .route(
            "/api/scanner/alerts",
            get(scanner::panel::list_alerts::<P, M>),
        )
        .route("/api/scanner/audit", get(scanner::audit::report::<P, M>))
        .route(
            "/api/scanner/float",
            post(scanner::panel::set_float::<P, M>),
        )
        .route(
            "/api/scanner/checklist",
            get(journal::get_checklist::<P, M>).post(journal::save_checklist_ticks::<P, M>),
        )
        .route(
            "/api/scanner/checklist/items",
            post(journal::save_checklist_items::<P, M>),
        )
        .route("/api/tradelog/fills", get(scanner::panel::fills::<P, M>))
        .route("/api/setup/scanner", post(scanner::service::switch::<P, M>))
        .route("/api/tradelog", get(tradelog::list::<P, M>))
        .route("/api/tradelog/add", post(tradelog::add::<P, M>))
        .route("/api/tradelog/edit", post(tradelog::edit::<P, M>))
        .route("/api/tradelog/grade", post(tradelog::set_grade::<P, M>))
        .route(
            "/api/report-card",
            get(journal::get_report_card::<P, M>).post(journal::save_report_card::<P, M>),
        )
        .route("/api/claude", get(chat::get::<P, M>))
        .route(
            "/api/setup/claude",
            get(chat::settings_get::<P, M>).post(chat::settings_post::<P, M>),
        )
        .route("/api/claude/live", get(chat::live::<P, M>))
        .route("/api/claude/send", post(chat::send::<P, M>))
        .route("/api/claude/new", post(chat::new_conversation::<P, M>))
        .route("/api/claude/stop", post(chat::stop::<P, M>))
        .route(
            "/api/claude/threads/{id}/rename",
            post(chat::rename_thread::<P, M>),
        )
        .route(
            "/api/claude/threads/{id}/delete",
            post(chat::delete_thread::<P, M>),
        )
        .route(
            "/api/askj/providers",
            get(askj_studio::providers_get::<P, M>),
        )
        .route(
            "/api/askj/providers/key",
            post(askj_studio::providers_key_post::<P, M>),
        )
        .route(
            "/api/askj/providers/test",
            post(askj_studio::providers_test_post::<P, M>),
        )
        .route(
            "/api/askj/favorites",
            post(askj_studio::model_favorite_post::<P, M>),
        )
        .route(
            "/api/askj/catalog/sync",
            post(askj_studio::models_sync_post::<P, M>),
        )
        .route("/api/askj/evals", get(askj_studio::evals_get::<P, M>))
        .route(
            "/api/askj/evals/run",
            post(askj_studio::evals_run_post::<P, M>),
        )
        .route(
            "/api/askj/evals/{id}/rate",
            post(askj_studio::evals_rate_post::<P, M>),
        )
        .route(
            "/api/askj/evals/{id}/delete",
            post(askj_studio::evals_delete_post::<P, M>),
        )
        .route(
            "/api/askj/telemetry",
            get(askj_studio::telemetry_get::<P, M>),
        )
        .route("/api/askj/digest", post(askj_studio::digest_post::<P, M>))
        .route("/api/mcp", post(mcp_server::handle::<P, M>))
        .route(
            "/api/askj/memory",
            get(askj_studio::memory_get::<P, M>).post(askj_studio::memory_post::<P, M>),
        )
        .route(
            "/api/askj/memory/{id}/delete",
            post(askj_studio::memory_delete::<P, M>),
        )
        .route(
            "/api/askj/memory/extract",
            post(askj_studio::memory_extract_post::<P, M>),
        )
        .route("/api/ticket/drafts", get(chat::drafts::<P, M>))
        .route(
            "/api/ticket/drafts/{id}/dismiss",
            post(chat::dismiss_draft::<P, M>),
        )
        .route(
            "/api/watchlists",
            get(workspace::lists::<P, M>).post(workspace::create::<P, M>),
        )
        .route("/api/watchlists/{id}/add", post(workspace::add::<P, M>))
        .route(
            "/api/watchlists/{id}/remove",
            post(workspace::remove::<P, M>),
        )
        .route(
            "/api/watchlists/{id}/delete",
            post(workspace::delete::<P, M>),
        )
        .route(
            "/api/watches",
            get(watches::list::<P, M>).post(watches::create::<P, M>),
        )
        .route("/api/watches/{id}/mute", post(watches::mute::<P, M>))
        .route("/api/watches/{id}/delete", post(watches::delete::<P, M>))
        .route("/api/ideas", get(watches::ideas::<P, M>))
        .route("/api/research", get(research::overview::<P, M>))
        .route("/api/research/rule", post(research::rule::<P, M>))
        .route("/api/research/question", post(research::question::<P, M>))
        .route("/api/research/byhand/{n}", get(research::hand::<P, M>))
        .route("/api/research/{id}", get(research::one::<P, M>))
        .route("/api/research/{id}/set", post(research::set::<P, M>))
        .route("/api/research/{id}/run", post(research::run::<P, M>))
        .route("/api/research/{id}/change", post(research::change::<P, M>))
        .route("/api/research/{id}/send", post(research::send::<P, M>))
        .route("/api/screener", get(screener::screen::<P, M>))
        .route(
            "/api/hearth/live-positions",
            get(hearth::live_positions::<P, M>),
        )
        .route("/api/setup/pack", get(pack::status::<P, M>))
        .route("/api/setup/pack/rebuild", post(pack::rebuild::<P, M>))
        .route("/api/instructions", post(watches::give::<P, M>))
        .route("/api/instructions/preview", post(watches::preview::<P, M>))
        .route(
            "/api/instructions/{id}/cancel",
            post(watches::cancel_instruction::<P, M>),
        )
        .route(
            "/api/ideas/{id}/confirm",
            post(watches::confirm_idea::<P, M>),
        )
        .route(
            "/api/ideas/{id}/dismiss",
            post(watches::dismiss_idea::<P, M>),
        )
        .merge(daytrade::routes(Arc::new(DayHost(app.clone()))))
        .route("/api/{*rest}", get(no_api).post(no_api))
        .fallback(get(static_file))
        .layer(axum::middleware::from_fn_with_state(
            app.https_address.clone(),
            guard,
        ))
        .with_state(app)
}

struct DayHost<P: OrderPort, M: Messenger + Clone>(App<P, M>);

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> daytrade::Host for DayHost<P, M> {
    fn signed_in(&self, headers: &HeaderMap) -> bool {
        self.0.logged_in(headers)
    }
    fn store(&self) -> &store::Store {
        self.0.store()
    }
    fn said(&self, path: &str, peer: SocketAddr, words: &str) {
        self.0.log(path, peer, words);
    }
}

/// What a refused Send says beside its words.
#[derive(Debug)]
pub enum Said {
    Plain,
    /// Proven never to have gone: "not_sent": true.
    NotSent,
    /// Taken by a Send already: "ref_state" names its kept state.
    State(String),
    /// Read back after the refusal as a Preview still held: "still_held": true.
    Held,
    /// A bot's Start without the user's numbers: "need" names them.
    Need(Vec<String>),
}

#[derive(Debug)]
pub struct ApiError(StatusCode, String, Said);

impl ApiError {
    fn new(code: StatusCode, msg: impl Into<String>) -> Self {
        Self(code, msg.into(), Said::Plain)
    }
    fn bad(msg: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, msg)
    }
    /// A Send's refusal before its Preview was taken: nothing went.
    pub(crate) fn not_sent(self) -> Self {
        Self(self.0, self.1, Said::NotSent)
    }
    /// A Send of a ref a Send took already: the state it is kept in.
    pub(crate) fn ref_state(self, state: &str) -> Self {
        Self(self.0, self.1, Said::State(state.to_string()))
    }
    /// A Send that stopped with its Preview read back as still held: it may be sent again.
    pub(crate) fn still_held(self) -> Self {
        Self(self.0, self.1, Said::Held)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = match self.2 {
            Said::NotSent => json!({ "error": self.1, "not_sent": true }),
            Said::State(s) => json!({ "error": self.1, "ref_state": s }),
            Said::Held => json!({ "error": self.1, "still_held": true }),
            Said::Need(n) => json!({ "error": self.1, "need": n }),
            Said::Plain => json!({ "error": self.1 }),
        };
        (self.0, Json(body)).into_response()
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(e: anyhow::Error) -> Self {
        eprintln!("screen: error: {e:#}");
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, format!("{e}"))
    }
}

type Answer = Result<Json<Value>, ApiError>;

async fn no_api() -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, "no such endpoint")
}

pub fn home_network(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            let o = v.octets();
            v.is_loopback()
                || v.is_private()
                || v.is_link_local()
                || (o[0] == 100 && (64..128).contains(&o[1]))
        }
        IpAddr::V6(v) => {
            if let Some(v4) = v.to_ipv4_mapped() {
                return home_network(IpAddr::V4(v4));
            }
            let s = v.segments();
            v.is_loopback()
                || (s[0] & 0xfe00) == 0xfc00
                || (s[0] & 0xffc0) == 0xfe80
                || (s[0] == 0xfd7a && s[1] == 0x115c && s[2] == 0xa1e0)
        }
    }
}

fn loopback(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => v.is_loopback(),
        IpAddr::V6(v) => v.is_loopback() || v.to_ipv4_mapped().is_some_and(|x| x.is_loopback()),
    }
}

fn peer_of(req: &Request) -> Option<IpAddr> {
    req.extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|c| c.0.ip())
}

fn allowed_origin(origin: &str, https: &str) -> bool {
    let https = https.trim_end_matches('/');
    origin == https
        || origin == format!("http://localhost:{PORT}")
        || origin == format!("http://127.0.0.1:{PORT}")
}

async fn guard(State(https): State<String>, mut req: Request, next: Next) -> Response {
    let Some(peer) = peer_of(&req) else {
        return ApiError::new(StatusCode::FORBIDDEN, "no peer address").into_response();
    };
    if !home_network(peer) {
        return ApiError::new(StatusCode::FORBIDDEN, "home network only").into_response();
    }
    if !loopback(peer) {
        req.headers_mut().remove(header::COOKIE);
    }
    let api = req.uri().path().starts_with("/api/");
    let phone = req.uri().path() == "/phone" || req.uri().path().starts_with("/phone/");
    if req.method() != Method::GET && req.method() != Method::HEAD {
        let h = req.headers();
        let marked = h.get("x-station").is_some_and(|v| v == "1");
        let json = h
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.starts_with("application/json"));
        if !marked || !json {
            return ApiError::new(StatusCode::FORBIDDEN, "writes come only from the screen")
                .into_response();
        }
        if let Some(origin) = h.get(header::ORIGIN).and_then(|v| v.to_str().ok())
            && !allowed_origin(origin, &https)
        {
            {
                return ApiError::new(
                    StatusCode::FORBIDDEN,
                    "another site's page cannot write here",
                )
                .into_response();
            }
        }
    }
    let mut res = next.run(req).await;
    let h = res.headers_mut();
    if api {
        // A company's picture alone says how long it may be kept.
        h.entry(header::CACHE_CONTROL)
            .or_insert(HeaderValue::from_static("no-store"));
        if let Ok(v) = HeaderValue::from_str(&chrono::Utc::now().timestamp_millis().to_string()) {
            h.insert("x-station-now-ms", v);
        }
    }
    h.insert("x-frame-options", HeaderValue::from_static("DENY"));
    h.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    h.insert("referrer-policy", HeaderValue::from_static("no-referrer"));
    h.insert(
        "content-security-policy",
        HeaderValue::from_static(if phone {
            // The phone layout's welcome slide is WebAssembly.
            "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; frame-ancestors 'none'; base-uri 'none'; form-action 'self'"
        } else {
            "default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; frame-ancestors 'none'; base-uri 'none'; form-action 'self'"
        }),
    );
    res
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    fn token(&self, headers: &HeaderMap) -> Option<String> {
        headers
            .get(header::COOKIE)
            .and_then(|v| v.to_str().ok())
            .and_then(auth::token_from_cookie)
    }

    fn logged_in(&self, headers: &HeaderMap) -> bool {
        let Ok(Some(stamp)) = self.store().screen_hash() else {
            return false;
        };
        self.token(headers).is_some_and(|t| {
            self.sessions
                .valid(self.store(), &t, chrono::Utc::now(), &stamp)
                .unwrap_or(false)
        })
    }

    fn start_session(&self) -> Result<String, ApiError> {
        let stamp = self
            .store()
            .screen_hash()?
            .ok_or_else(|| ApiError::bad("no password is set"))?;
        Ok(self
            .sessions
            .start(self.store(), chrono::Utc::now(), &stamp)?)
    }

    fn require(&self, headers: &HeaderMap) -> Result<(), ApiError> {
        if self.logged_in(headers) {
            Ok(())
        } else {
            Err(ApiError::new(StatusCode::UNAUTHORIZED, "log in first"))
        }
    }

    fn secret_peer(&self, peer: SocketAddr) -> Result<(), ApiError> {
        if loopback(peer.ip()) {
            Ok(())
        } else {
            Err(ApiError::new(
                StatusCode::FORBIDDEN,
                format!(
                    "not over plain HTTP from another machine: open {} (HTTPS) instead",
                    self.https_address
                ),
            ))
        }
    }

    fn store(&self) -> &store::Store {
        &self.host.engine.store
    }

    #[doc(hidden)]
    pub fn answer_tests_here(&self) {
        self.tests_answered_here
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    fn answered_here(&self) -> bool {
        self.tests_answered_here
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    pub fn set_fault(&self, name: &'static str, on: bool) {
        let mut f = self.faults.lock().expect("faults");
        if on {
            f.insert(name);
        } else {
            f.remove(name);
        }
    }

    #[doc(hidden)]
    pub fn age_challenges(&self, by: Duration) {
        self.keys.age_all(by);
    }

    #[doc(hidden)]
    pub fn age_option_previews(&self, by: Duration) {
        self.options.age(by);
    }

    #[doc(hidden)]
    pub fn renew_option_hold(&self) {
        optionticket::renew_hold(self);
    }

    #[doc(hidden)]
    pub fn age_hand_confirms(&self, by: Duration) {
        self.hand.age(by);
    }

    pub(crate) fn fault(&self, name: &str) -> anyhow::Result<()> {
        if self.faults.lock().expect("faults").contains(name) {
            anyhow::bail!("the store cannot take this write ({name}, a test's)");
        }
        Ok(())
    }

    fn log(&self, path: &str, peer: SocketAddr, outcome: &str) {
        let line = json!({
            "at": chrono::Utc::now().to_rfc3339(),
            "path": path,
            "peer": peer.ip().to_string(),
            "outcome": outcome,
        });
        let dir = self.root.join("logs").join(self.mode.to_string());
        let _ = std::fs::create_dir_all(&dir);
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("screen_log.jsonl"))
        {
            let _ = writeln!(f, "{line}");
        }
    }

    fn change(&self, what: &str, before: &str, after: &str) -> Result<i64, ApiError> {
        Ok(self
            .host
            .engine
            .store
            .insert_change(what, before, after, BY)?)
    }

    async fn read<T>(
        &self,
        what: &str,
        f: impl std::future::Future<Output = anyhow::Result<T>>,
    ) -> Result<T, String> {
        let _permit = self
            .reads
            .acquire()
            .await
            .map_err(|_| "closed".to_string())?;
        if what.ends_with(" bars") || matches!(what, "quote" | "watch quote" | "market scanner") {
            self.record_ibkr_read(Instant::now());
        }
        match tokio::time::timeout(READ_TIMEOUT, f).await {
            Ok(Ok(v)) => Ok(v),
            Ok(Err(e)) => Err(format!("{what}: {e:#}")),
            Err(_) => Err(format!(
                "{what}: no answer from the Gateway in {}s",
                READ_TIMEOUT.as_secs()
            )),
        }
    }

    pub(crate) fn record_ibkr_read(&self, now: Instant) {
        let mut q = self.ibkr_reads.lock().expect("ibkr_reads");
        while q
            .front()
            .is_some_and(|t| now.duration_since(*t) >= Duration::from_secs(60))
        {
            q.pop_front();
        }
        q.push_back(now);
    }

    pub(crate) fn ibkr_reads_used(&self, now: Instant) -> usize {
        let mut q = self.ibkr_reads.lock().expect("ibkr_reads");
        while q
            .front()
            .is_some_and(|t| now.duration_since(*t) >= Duration::from_secs(60))
        {
            q.pop_front();
        }
        q.len()
    }

    pub(crate) fn now_utc(&self) -> chrono::DateTime<chrono::Utc> {
        self.host.now()
    }

    async fn me_read_back(&self) -> Option<engine::ReadBack> {
        let m = self.mode.as_str();
        let working = self
            .store()
            .query_json(
                "SELECT id FROM orders WHERE strategy = 'me' AND mode = ?1 AND status IN ('sending','working','unknown') LIMIT 1",
                &[&m],
            )
            .map(|v| !v.is_empty())
            .unwrap_or(false);
        if !working {
            return None;
        }
        Some(
            self.host
                .engine
                .read_back_for_screen(Duration::from_secs(60), READ_TIMEOUT)
                .await,
        )
    }

    fn system(&self) -> Result<SystemSettings, ApiError> {
        Ok(self.host.engine.settings_now())
    }
}

fn with_cookie(body: Value, cookie: String) -> Response {
    let mut r = Json(body).into_response();
    if let Ok(v) = HeaderValue::from_str(&cookie) {
        r.headers_mut().insert(header::SET_COOKIE, v);
    }
    r
}

async fn session<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Answer {
    Ok(Json(json!({
        "setup_needed": app.store().screen_hash()?.is_none() && !app.store().password_ever_set()?,
        "logged_in": app.logged_in(&headers),
        "may_send_secrets": loopback(peer.ip()),
        "https_address": app.https_address,
        "mode": app.mode.as_str(),
    })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PasswordBody {
    password: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LoginBody {
    password: String,
    #[serde(default, rename = "username")]
    _username: Option<String>,
}

async fn setup_password<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Json(b): Json<PasswordBody>,
) -> Result<Response, ApiError> {
    app.secret_peer(peer)?;
    let _one = app
        .hashing
        .acquire()
        .await
        .map_err(|_| ApiError::bad("closing"))?;
    if app.store().screen_hash()?.is_some() || app.store().password_ever_set()? {
        app.log(
            "/api/setup/password",
            peer,
            "refused: a password was already set",
        );
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "a password was already set; log in, or reset it at the server (docs/terminal.md)",
        ));
    }
    if let Some(p) = auth::password_problem(&b.password) {
        return Err(ApiError::bad(p));
    }
    let pw = b.password;
    let hash = tokio::task::spawn_blocking(move || auth::hash_password(&pw))
        .await
        .map_err(|_| ApiError::bad("the password could not be hashed"))??;
    if !app.store().set_screen_hash_once(&hash, BY)? {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "a password was already set",
        ));
    }
    app.host
        .engine
        .reseal("the first password set on the screen")?;
    app.log("/api/setup/password", peer, "password set");
    let token = app.start_session()?;
    Ok(with_cookie(
        json!({"ok": true}),
        auth::session_cookie(&token),
    ))
}

async fn login<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Json(b): Json<LoginBody>,
) -> Result<Response, ApiError> {
    app.secret_peer(peer)?;
    let _one = app
        .hashing
        .acquire()
        .await
        .map_err(|_| ApiError::bad("closing"))?;

    if let Err(wait) = app.tries.lock().expect("tries").may_try(Instant::now()) {
        app.log("/api/login", peer, "refused: too many wrong tries");
        return Err(ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            format!(
                "too many wrong tries; the login opens again in {} seconds",
                wait.as_secs().max(1)
            ),
        ));
    }
    let Some(hash) = app.store().screen_hash()? else {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "no password is set yet; use the first-run setup",
        ));
    };
    let pw = b.password;
    let ok = tokio::task::spawn_blocking(move || auth::verify_password(&pw, &hash))
        .await
        .unwrap_or(false);
    if !ok {
        let n = {
            let mut t = app.tries.lock().expect("tries");
            t.wrong(Instant::now());
            t.count()
        };
        app.log(
            "/api/login",
            peer,
            &format!("wrong password (wrong try {n})"),
        );
        return Err(ApiError::new(StatusCode::UNAUTHORIZED, "wrong password"));
    }
    app.tries.lock().expect("tries").right();
    app.log("/api/login", peer, "logged in");
    let token = app.start_session()?;
    Ok(with_cookie(
        json!({"ok": true}),
        auth::session_cookie(&token),
    ))
}

async fn logout<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    if let Some(t) = app.token(&headers) {
        app.sessions.end(app.store(), &t)?;
    }
    app.log("/api/logout", peer, "logged out");
    Ok(with_cookie(json!({"ok": true}), auth::clear_cookie()))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ChangePasswordBody {
    current: String,
    new: String,
}

async fn change_password<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<ChangePasswordBody>,
) -> Result<Response, ApiError> {
    app.require(&headers)?;
    app.secret_peer(peer)?;
    let _one = app
        .hashing
        .acquire()
        .await
        .map_err(|_| ApiError::bad("closing"))?;
    if let Err(wait) = app.tries.lock().expect("tries").may_try(Instant::now()) {
        app.log(
            "/api/setup/password/change",
            peer,
            "refused: too many wrong tries",
        );
        return Err(ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            format!(
                "too many wrong tries; try again in {} seconds",
                wait.as_secs().max(1)
            ),
        ));
    }
    if let Some(p) = auth::password_problem(&b.new) {
        return Err(ApiError::bad(p));
    }
    let Some(hash) = app.store().screen_hash()? else {
        return Err(ApiError::new(StatusCode::CONFLICT, "no password is set"));
    };
    let cur = b.current;
    let ok = tokio::task::spawn_blocking(move || auth::verify_password(&cur, &hash))
        .await
        .unwrap_or(false);
    if !ok {
        app.tries.lock().expect("tries").wrong(Instant::now());
        app.log(
            "/api/setup/password/change",
            peer,
            "refused: the current password was wrong",
        );
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "the current password is wrong",
        ));
    }
    app.tries.lock().expect("tries").right();
    let new = b.new;
    let hash = tokio::task::spawn_blocking(move || auth::hash_password(&new))
        .await
        .map_err(|_| ApiError::bad("the password could not be hashed"))??;
    app.store().replace_screen_hash(
        &hash,
        "changed on the Setup page by a logged-in session",
        BY,
    )?;
    app.host.engine.reseal("the password changed on Setup")?;
    app.sessions.end_all(app.store())?;
    app.log(
        "/api/setup/password/change",
        peer,
        "password changed; every other session ended",
    );
    let token = app.start_session()?;
    Ok(with_cookie(
        json!({"ok": true}),
        auth::session_cookie(&token),
    ))
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    fn tested_mark(&self, name: &str) -> Option<Value> {
        self.login_mark(name)
    }
    fn tested(&self, name: &str) -> Option<String> {
        self.tested_mark(name)
            .and_then(|v| v["state"].as_str().map(str::to_string))
    }
    #[doc(hidden)]
    pub fn telegram_tested_for_tests(&self) -> std::sync::MutexGuard<'_, Option<Instant>> {
        self.telegram_tested.lock().expect("telegram")
    }
    #[doc(hidden)]
    pub fn checked_for_tests(&self, name: &str, c: logins::Check) {
        self.checked(name, c);
    }
    #[doc(hidden)]
    pub fn test_begins_for_tests(&self, name: &str) -> Option<String> {
        self.test_begins(name)
    }
    #[doc(hidden)]
    pub fn keep_test_for_tests(&self, name: &str, began: Option<String>, c: logins::Check) {
        self.keep_test(name, began, c);
    }
    #[doc(hidden)]
    pub fn set_tested_for_tests(&self, name: &str, ok: bool) {
        self.checked(
            name,
            if ok {
                logins::Check::Ok
            } else {
                logins::Check::Wrong("HTTP 401".into())
            },
        );
    }
    fn mark_real_use(&self) {
        let env = station_core::Env::load(&self.root).ok();
        for (vendor, why) in vendors::refusals_for(env.as_ref()) {
            self.checked(vendor, logins::vendor_check(&why));
        }
        let mark = self.tested_mark("telegram");
        let seen = mark.as_ref().and_then(|v| {
            [v["at"].as_str(), v["blip"]["at"].as_str()]
                .into_iter()
                .flatten()
                .filter_map(|a| chrono::DateTime::parse_from_rfc3339(a).ok())
                .max()
                .map(|t| t.with_timezone(&chrono::Utc))
        });
        if let Some(at) = seen
            && let Ok(rows) = self.store().query_json(
                "SELECT created_at, text FROM notes WHERE kind = 'alert_not_sent' AND created_at > ?1 ORDER BY id DESC LIMIT 1",
                &[&store::stamp(at)],
            )
            && let Some(r) = rows.first()
        {
            let text = r["text"].as_str().unwrap_or("");
            let why = text
                .rsplit_once("[not sent: ")
                .map(|x| x.1.trim_end_matches(']'))
                .unwrap_or("an alert could not be sent");
            self.checked("telegram", logins::telegram_check(why));
        }
    }
}

const IBKR_OFF_WORDS: &str = "IBKR is off (IBKR_OFF). Nothing is read.";

async fn setup_status<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    app.mark_real_use();
    kalshi::mark_refusals(&app.root, app.store());
    let env = station_core::Env::load(&app.root)?;
    let set = |k: &str| if env.is_set(k) { "set" } else { "not set" };
    let ibkr_off = station_core::ibkr_off(&app.root);
    let account = if ibkr_off {
        Err(IBKR_OFF_WORDS.to_string())
    } else {
        let pin_began = app.test_begins("paper_pin");
        let pinned = env.plain("IBKR_PAPER_ACCOUNT");
        let account = app
            .read("account check", async {
                app.host.engine.link_ok().await.map_err(anyhow::Error::msg)
            })
            .await;
        check_pin(&app, pin_began, pinned.as_deref(), &account);
        account
    };
    Ok(Json(json!({
        "ibkr_off": ibkr_off,
        "telegram_bot_token": set("TELEGRAM_BOT_TOKEN"),
        "telegram_chat_id": set("TELEGRAM_CHAT_ID"),
        "telegram_usable": alerts::telegram_missing(&env).is_empty(),
        "webull_last_day": webull_market::last_day(&app),
        "may_send_secrets": loopback(peer.ip()),
        "paper_account": account.as_ref().ok(),
        "paper_account_problem": account.as_ref().err(),
        "paper_account_src": "IBKR Gateway: the managed-accounts reading the engine makes before every request",
        "paper_account_pinned": set("IBKR_PAPER_ACCOUNT"),
        "news_ticker": app.news_ticker_json(),
        "news_providers": news_providers_json(app.store(), &calendar::ny(app.host.now()).0.to_string(), app.alpaca_delete_failed(), &app.moomoo)?,
        "bigdata_key": set("BIGDATA_API_KEY"),
        "finnhub_key": set("FINNHUB_API_KEY"),
        "wirealpha_key": set("WIREALPHA_API_KEY"),
        "marketnews_key": set("MARKETNEWSAPI_KEY"),
        "alpaca_key": set("ALPACA_KEY_ID"),
        "alpaca_secret": set("ALPACA_SECRET_KEY"),
        "webull_key": set("WEBULL_APP_KEY"),
        "webull_secret": set("WEBULL_APP_SECRET"),
        "sec_email": app.sec_email().map(|e| vendors::email_masked(&e)),
        "offering_alerts": app.offering_status_json(),
        "browserbase_key": set("BROWSERBASE_API_KEY"),
        "browserbase_project": set("BROWSERBASE_PROJECT_ID"),
        "kalshi": kalshi::status(&app.root, app.store()),
        "moomoo": app.moomoo_setup_json(),
        "moomoo_trade": app.moomoo_trade_json(),
        "tested": {
            "telegram": app.tested("telegram"),
            "bigdata": app.tested("bigdata"),
            "browserbase": app.tested("browserbase"),
            "finnhub": app.tested("finnhub"),
            "wirealpha": app.tested("wirealpha"),
            "marketnews": app.tested("marketnews"),
            "alpaca": app.tested("alpaca"),
            "webull": app.tested("webull"),
        },
        "tested_at": {
            "telegram": app.tested_mark("telegram").map(|v| v["at"].clone()),
            "bigdata": app.tested_mark("bigdata").map(|v| v["at"].clone()),
            "browserbase": app.tested_mark("browserbase").map(|v| v["at"].clone()),
            "finnhub": app.tested_mark("finnhub").map(|v| v["at"].clone()),
            "wirealpha": app.tested_mark("wirealpha").map(|v| v["at"].clone()),
            "marketnews": app.tested_mark("marketnews").map(|v| v["at"].clone()),
            "alpaca": app.tested_mark("alpaca").map(|v| v["at"].clone()),
            "webull": app.tested_mark("webull").map(|v| v["at"].clone()),
        },
        "logins": logins::NAMES.iter().filter(|n| **n != "live_login").map(|n| (n.to_string(), app.login_state(n))).collect::<serde_json::Map<_, _>>(),
    })))
}

fn check_pin<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
    began: Option<String>,
    pinned: Option<&str>,
    account: &Result<String, String>,
) {
    let Some(pinned) = pinned else {
        return;
    };
    app.keep_test(
        "paper_pin",
        began,
        match account {
            Ok(a) if a == pinned => logins::Check::Ok,
            Ok(a) => logins::Check::Wrong(format!(
                "the Gateway reports {}, not the pinned {}",
                station_core::live::mask(a),
                station_core::live::mask(pinned)
            )),
            Err(e) if e.contains("account mismatch: connected account ") => {
                logins::Check::Wrong(e.clone())
            }
            Err(e) => logins::Check::Blip(e.clone()),
        },
    );
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PinBody {
    account: String,
    #[serde(default)]
    confirm: bool,
}

async fn pin_paper_account<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<PinBody>,
) -> Answer {
    app.require(&headers)?;
    if station_core::ibkr_off(&app.root) {
        return Err(ApiError::bad(IBKR_OFF_WORDS));
    }
    app.secret_peer(peer)?;
    app.locked("paper_pin")?;
    let reported = app
        .read("account check", async {
            app.host.engine.link_ok().await.map_err(anyhow::Error::msg)
        })
        .await
        .map_err(|e| {
            ApiError::bad(format!(
                "the Gateway reports no account now ({e}); nothing was written"
            ))
        })?;
    if b.account.trim() != reported {
        return Err(ApiError::bad(
            "that is not the account the Gateway reports now; nothing was written",
        ));
    }
    if !station_core::live::is_paper_id(&reported) {
        return Err(ApiError::bad(
            "only a paper account (DU…) is pinned; nothing was written",
        ));
    }
    let n = app.host.engine.accounts_reported();
    if n > 1 {
        return Err(ApiError::bad(format!(
            "the Gateway reports {n} accounts; a pin would stop the 8:00 start, so nothing was written"
        )));
    }
    let shown = station_core::live::mask(&reported);
    if !b.confirm {
        return Ok(Json(json!({
            "confirm": format!("Pin {shown}? It is checked at the next 8:00 start: if the paper login reports another account then, the paper Gateway stops that morning. Unpin takes it out."),
        })));
    }
    let env = station_core::Env::load(&app.root)?;
    let before = if env.is_set("IBKR_PAPER_ACCOUNT") {
        "set"
    } else {
        "not set"
    };
    app.change(
        "paper_account",
        before,
        &format!("IBKR_PAPER_ACCOUNT written to .env: {shown}, the account the Gateway reported (in effect at the next restart)"),
    )?;
    if let Err(e) = envfile::set_fields(&app.root, &[("IBKR_PAPER_ACCOUNT", &reported)]) {
        let _ = app.change(
            "paper_account",
            before,
            "not written: .env could not be saved; it is as it was",
        );
        return Err(e.into());
    }
    app.forget_login("paper_pin");
    app.checked("paper_pin", logins::Check::Ok);
    app.log(
        "/api/setup/paper-account/pin",
        peer,
        &format!("IBKR_PAPER_ACCOUNT pinned to {shown}"),
    );
    Ok(Json(json!({"saved": true, "pinned": shown})))
}

pub const NOT_A_KEY: &str =
    "that is not a key's shape (8 to 200 letters, digits, _ - . :); nothing was written";

pub const VENDOR_WORDS: &str =
    "vendor: bigdata, finnhub, browserbase, wirealpha, marketnews, alpaca or webull";
pub const LIVE_KEY_WORDS: &str = "The live Alpaca keys are saved only with station vendor-key alpaca-live, never from this page; nothing was written";
pub const WEBULL_LIVE_KEY_WORDS: &str = "The live Webull keys are saved only with station vendor-key webull-live, never from this page; nothing was written";
pub const ALPACA_BOTH: &str = "Alpaca needs its Key ID and its Secret, both a key's shape and not the same; nothing was written";
pub const WEBULL_BOTH: &str = "Webull needs its App Key and its App Secret, both a key's shape and not the same; nothing was written";

fn minutes(n: i64) -> String {
    format!("{n} minute{}", if n == 1 { "" } else { "s" })
}

pub async fn test_words_off_task(
    body: Vec<u8>,
    now: chrono::DateTime<chrono::Utc>,
    words: fn(&[u8], chrono::DateTime<chrono::Utc>) -> Result<String, String>,
) -> Result<String, String> {
    newsfeed::sec_parse(move || words(&body, now))
        .await
        .map_err(|e| e.replace("the document", "the answer"))
}

pub fn wirealpha_test_words(
    body: &[u8],
    now: chrono::DateTime<chrono::Utc>,
) -> Result<String, String> {
    let v: Value =
        serde_json::from_slice(body).map_err(|_| "the answer was not JSON".to_string())?;
    let r = news::wirealpha::read(&v, &[]);
    let Some(i) = r.items.first() else {
        return Ok("Works, but WireAlpha listed no PR Newswire release.".into());
    };
    let age = (now - i.headline.published_at).num_minutes().max(0);
    Ok(match news::wirealpha::received_words(i.received_minutes) {
        Some(w) => format!(
            "Works: the newest release (PR Newswire) is {} old, {w}.",
            minutes(age)
        ),
        None => format!(
            "Works: the newest release (PR Newswire) is {} old; when WireAlpha had it is not given.",
            minutes(age)
        ),
    })
}

pub fn marketnews_test_words(
    body: &[u8],
    _now: chrono::DateTime<chrono::Utc>,
) -> Result<String, String> {
    let left = newsfeed::marketnews_left(body)?;
    let v: Value = serde_json::from_slice(body).map_err(|e| e.to_string())?;
    let free = v["data"]["plan"] == "free";
    let late = if free { ", 15 minutes late" } else { "" };
    Ok(match left {
        Some(n) => format!(
            "Works{late}: {n} of today's {} requests are left.",
            v["data"]["daily_limit"]
        ),
        None => format!("Works{late}: no daily limit."),
    })
}

pub fn alpaca_test_words(
    body: &[u8],
    now: chrono::DateTime<chrono::Utc>,
) -> Result<String, String> {
    let v: Value =
        serde_json::from_slice(body).map_err(|_| "the answer was not JSON".to_string())?;
    let r = news::alpaca::read(&v, &[]);
    let Some(i) = r.items.first() else {
        return Ok(format!(
            "Works, but Alpaca listed no story in the last {} days.",
            vendors::ALPACA_DAYS
        ));
    };
    let age = (now - i.headline.published_at).num_minutes().max(0);
    Ok(format!("Works: the newest story is {} old.", minutes(age)))
}

pub fn vendor_fields<'a>(
    vendor: &str,
    key: &'a str,
    second: Option<&'a str>,
) -> Result<Vec<(&'static str, &'a str)>, &'static str> {
    if !envfile::key_ok(key) {
        return Err(NOT_A_KEY);
    }
    match (vendor, second) {
        ("alpaca", Some(s)) if envfile::key_ok(s) && s != key => {
            Ok(vec![("ALPACA_KEY_ID", key), ("ALPACA_SECRET_KEY", s)])
        }
        ("alpaca", _) => Err(ALPACA_BOTH),
        ("alpaca-live", Some(s)) if envfile::key_ok(s) && s != key => Ok(vec![
            ("ALPACA_LIVE_KEY_ID", key),
            ("ALPACA_LIVE_SECRET_KEY", s),
        ]),
        ("alpaca-live", _) => Err(ALPACA_BOTH),
        ("webull", Some(s)) if envfile::key_ok(s) && s != key => {
            Ok(vec![("WEBULL_APP_KEY", key), ("WEBULL_APP_SECRET", s)])
        }
        ("webull", _) => Err(WEBULL_BOTH),
        ("webull-live", Some(s)) if envfile::key_ok(s) && s != key => Ok(vec![
            ("WEBULL_LIVE_APP_KEY", key),
            ("WEBULL_LIVE_APP_SECRET", s),
        ]),
        ("webull-live", _) => Err(WEBULL_BOTH),
        ("bigdata", None) => Ok(vec![("BIGDATA_API_KEY", key)]),
        ("finnhub", None) => Ok(vec![("FINNHUB_API_KEY", key)]),
        ("wirealpha", None) => Ok(vec![("WIREALPHA_API_KEY", key)]),
        ("marketnews", None) => Ok(vec![("MARKETNEWSAPI_KEY", key)]),
        ("browserbase", None | Some("")) => Ok(vec![("BROWSERBASE_API_KEY", key)]),
        ("browserbase", Some(p)) if envfile::key_ok(p) => Ok(vec![
            ("BROWSERBASE_API_KEY", key),
            ("BROWSERBASE_PROJECT_ID", p),
        ]),
        ("browserbase", _) => Err("that project id is not an id's shape; nothing was written"),
        _ => Err(VENDOR_WORDS),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VendorKeyBody {
    vendor: String,
    key: String,
    #[serde(default)]
    project: Option<String>,
    #[serde(default)]
    secret: Option<String>,
}

async fn vendor_key<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<VendorKeyBody>,
) -> Answer {
    app.require(&headers)?;
    app.secret_peer(peer)?;
    if b.vendor == "alpaca-live" {
        return Err(ApiError::bad(LIVE_KEY_WORDS));
    }
    if b.vendor == "webull-live" {
        return Err(ApiError::bad(WEBULL_LIVE_KEY_WORDS));
    }
    let key = b.key.trim();
    let second = if b.vendor == "alpaca" || b.vendor == "webull" {
        b.secret.as_deref()
    } else {
        b.project.as_deref()
    };
    let fields = match vendor_fields(&b.vendor, key, second.map(str::trim)) {
        Ok(f) => f,
        Err(e) => {
            if e == NOT_A_KEY {
                app.log("/api/setup/vendor", peer, "refused: not a key's shape");
            }
            return Err(ApiError::bad(e));
        }
    };
    app.locked(&b.vendor)?;
    let names = fields.iter().map(|f| f.0).collect::<Vec<_>>().join(" and ");
    app.change(
        "vendor_key",
        "",
        &format!("{names} written to .env (the values are kept only there)"),
    )?;
    if let Err(e) = envfile::set_fields(&app.root, &fields) {
        let _ = app.change(
            "vendor_key",
            "",
            &format!("not written: .env could not be saved; {names} as they were"),
        );
        return Err(e.into());
    }
    app.forget_login(&b.vendor);
    app.log(
        "/api/setup/vendor",
        peer,
        &format!("{names} written to .env"),
    );
    Ok(Json(json!({"saved": true})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VendorTestBody {
    vendor: String,
}

async fn vendor_test<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<VendorTestBody>,
) -> Answer {
    app.require(&headers)?;
    if b.vendor == "webull" {
        return Err(ApiError::bad(
            "Webull's Test is /api/webull/test (on Setup's Webull card)",
        ));
    }
    if !matches!(
        b.vendor.as_str(),
        "bigdata" | "browserbase" | "finnhub" | "wirealpha" | "marketnews" | "alpaca"
    ) {
        return Err(ApiError::bad(VENDOR_WORDS));
    }
    if app.answered_here() {
        app.log(
            "/api/setup/vendor/test",
            peer,
            &format!("{}: the sandbox", b.vendor),
        );
        return Ok(Json(json!({
            "ok": false,
            "detail": "The sandbox: nothing was sent.",
        })));
    }
    {
        let mut last = app.telegram_tested.lock().expect("telegram");
        if last.is_some_and(|t| t.elapsed() < Duration::from_secs(30)) {
            return Ok(Json(
                json!({"ok": false, "wait": true, "detail": "one test every 30 seconds; wait a moment"}),
            ));
        }
        *last = Some(Instant::now());
    }
    let began = app.test_begins(&b.vendor);
    let env = station_core::Env::load(&app.root)?;
    let mut said: Option<String> = None;
    let r: Result<(), String> = match b.vendor.as_str() {
        "bigdata" => match vendors::Bigdata::from_env(&env) {
            Some(c) => tokio::task::spawn_blocking(move || c.test())
                .await
                .unwrap_or_else(|_| Err("the test did not finish".into())),
            None => Err("the key is not set".into()),
        },
        "browserbase" => match vendors::Browserbase::from_env(&env) {
            Some(c) => tokio::task::spawn_blocking(move || c.test())
                .await
                .unwrap_or_else(|_| Err("the test did not finish".into())),
            None => Err("the key is not set".into()),
        },
        "finnhub" => match vendors::Finnhub::from_env(&env) {
            Some(c) => {
                let r = tokio::task::spawn_blocking(move || c.test())
                    .await
                    .unwrap_or_else(|_| Err("the test did not finish".into()));
                app.count_call(newsfeed::FINNHUB_VENDOR, r.is_ok());
                if r.is_ok() {
                    app.finnhub_test_passed();
                }
                r.map(|w| said = Some(w))
            }
            None => Err("the key is not set".into()),
        },
        "wirealpha" => match vendors::WireAlpha::from_env(&env) {
            Some(c) => {
                let r = tokio::task::spawn_blocking(move || c.newest_release())
                    .await
                    .unwrap_or_else(|_| Err("the test did not finish".into()));
                app.count_call(newsfeed::WIREALPHA_VENDOR, r.is_ok());
                let r = match r {
                    Ok(b) => test_words_off_task(b, app.host.now(), wirealpha_test_words).await,
                    Err(e) => Err(e),
                };
                if r.is_ok() {
                    app.press_test_passed(newsfeed::WIREALPHA_VENDOR);
                }
                r.map(|w| said = Some(w))
            }
            None => Err("the key is not set".into()),
        },
        "marketnews" => match vendors::MarketNews::from_env(&env) {
            Some(c) => {
                let r = tokio::task::spawn_blocking(move || c.usage())
                    .await
                    .unwrap_or_else(|_| Err("the test did not finish".into()));
                let r = match r {
                    Ok(b) => test_words_off_task(b, app.host.now(), marketnews_test_words).await,
                    Err(e) => Err(e),
                };
                if r.is_ok() {
                    app.press_test_passed(newsfeed::MARKETNEWS_VENDOR);
                }
                r.map(|w| said = Some(w))
            }
            None => Err("the key is not set".into()),
        },
        "alpaca" => match vendors::Alpaca::from_env(&env) {
            Some(c) => {
                let now = app.host.now();
                let start = now - chrono::Duration::days(vendors::ALPACA_DAYS);
                let r = tokio::task::spawn_blocking(move || c.newest(start))
                    .await
                    .unwrap_or_else(|_| Err("the test did not finish".into()));
                app.count_call(newsfeed::ALPACA_VENDOR, r.is_ok());
                let r = match r {
                    Ok(b) => test_words_off_task(b, now, alpaca_test_words).await,
                    Err(e) => Err(e),
                };
                if r.is_ok() {
                    app.press_test_passed(newsfeed::ALPACA_VENDOR);
                }
                r.map(|w| said = Some(w))
            }
            None => Err("the Key ID and the Secret are not both set".into()),
        },
        _ => return Err(ApiError::bad(VENDOR_WORDS)),
    };
    app.keep_test(
        &b.vendor,
        began,
        match &r {
            Ok(()) => logins::Check::Ok,
            Err(e) => logins::vendor_check(e),
        },
    );
    app.log(
        "/api/setup/vendor/test",
        peer,
        &format!(
            "{}: {}",
            b.vendor,
            if r.is_ok() { "works" } else { "refused" }
        ),
    );
    Ok(Json(json!({
        "ok": r.is_ok(),
        "detail": match r { Ok(()) => said.unwrap_or_else(|| "It works.".to_string()), Err(e) => format!("It did not work: {e}.") },
    })))
}

fn news_providers_json(
    st: &store::Store,
    day: &str,
    alpaca_delete_failed: Option<String>,
    moomoo: &moomoo_market::MState,
) -> Result<Value> {
    let switches = st.news_switches()?;
    let moomoo_line = moomoo.provider_json(switches.get(moomoo_market::NEWS_SOURCE));
    let rows = st.query_json(
        "SELECT code, name, kind, state, detail, items, checked_at, terms FROM news_sources WHERE (kind = 'ibkr' AND code LIKE 'IBKR:%') OR kind IN ('bigdata', 'finnhub', 'sec', 'wirealpha', 'marketnews', 'alpaca') ORDER BY code",
        &[],
    )?;
    Ok(Value::Array(
        rows.into_iter()
            .map(|r| {
                let code = r["code"]
                    .as_str()
                    .unwrap_or_default()
                    .trim_start_matches("IBKR:")
                    .to_string();
                let sw = switches.get(&code);
                let bigdata = code == crate::newsfeed::BIGDATA_SOURCE;
                let outside = r["kind"] != "ibkr";
                let sum = |unit: &str, since: &str| -> f64 {
                    st.query_json(
                        "SELECT COALESCE(SUM(units), 0) AS u FROM vendor_usage WHERE vendor IN ('bigdata', 'bigdata_research') AND unit LIKE ?1 AND day >= ?2",
                        &[&unit, &since],
                    )
                    .ok()
                    .and_then(|v| v.first().and_then(|x| x["u"].as_f64()))
                    .map(|u| (u * 10.0).round() / 10.0)
                    .unwrap_or(0.0)
                };
                let month = format!("{}-01", &day[..7.min(day.len())]);
                let mut v = json!({
                    "code": code,
                    "name": r["name"],
                    "on": if outside { sw.is_some_and(|s| s.0) } else { sw.is_none_or(|s| s.0) },
                    "kind": r["kind"],
                    "terms": if outside { r["terms"].clone() } else { Value::Null },
                    "credits_today": bigdata.then(|| sum("credits%", day)),
                    "credits_month": bigdata.then(|| sum("credits%", &month)),
                    "query_units_month": bigdata.then(|| sum("query units", &month)),
                    "credits_src": bigdata.then_some("table vendor_usage, vendors bigdata and bigdata_research, units in credits: the news rounds, the looks and ASKJ; query units are the older rows"),
                    "state": r["state"],
                    "detail": r["detail"],
                    "items": r["items"],
                    "checked_at": r["checked_at"],
                    "src": match sw {
                        Some((_, by, at)) => format!("table news_switches, row code={code} (set by {by} at {at})"),
                        None if outside => format!("no row code={code} in table news_switches: off until switched on"),
                        None => format!("no row code={code} in table news_switches: on, as every provider the Gateway lists is"),
                    },
                });
                if code == news::alpaca::SOURCE
                    && let Some(w) = &alpaca_delete_failed
                {
                    v["delete_failed"] = json!(w);
                }
                v
            })
            .chain(std::iter::once(moomoo_line))
            .collect(),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewsSwitchBody {
    code: String,
    on: bool,
}

async fn news_switch<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<NewsSwitchBody>,
) -> Answer {
    app.require(&headers)?;
    let code = b.code.trim().to_ascii_uppercase();
    let day = calendar::ny(app.host.now()).0.to_string();
    let listed = news_providers_json(app.store(), &day, None, &app.moomoo)?
        .as_array()
        .is_some_and(|a| a.iter().any(|p| p["code"] == code.as_str()));
    if !listed {
        return Err(ApiError::bad(
            "not a news provider the Gateway has listed for this account",
        ));
    }
    app.store().set_news_switch(&code, b.on, BY)?;
    if code == news::wirealpha::SOURCE {
        app.refusal_ends(newsfeed::WIREALPHA_VENDOR);
    }
    if code == news::marketnews::SOURCE {
        app.refusal_ends(newsfeed::MARKETNEWS_VENDOR);
    }
    if code == news::alpaca::SOURCE {
        app.refusal_ends(newsfeed::ALPACA_VENDOR);
        if let Err(w) = app.alpaca_rows_go_if_unused() {
            app.log("/api/setup/news", peer, &format!("Alpaca: {w}"));
        }
    }
    let named = if [
        crate::newsfeed::BIGDATA_SOURCE,
        news::finnhub::SOURCE,
        news::sec::SOURCE,
        news::wirealpha::SOURCE,
        news::marketnews::SOURCE,
        news::alpaca::SOURCE,
        moomoo_market::NEWS_SOURCE,
    ]
    .contains(&code.as_str())
    {
        code.clone()
    } else {
        format!("IBKR:{code}")
    };
    app.log(
        "/api/setup/news",
        peer,
        &format!("{named} {}", if b.on { "on" } else { "off" }),
    );
    Ok(Json(json!({
        "saved": true,
        "news_providers": news_providers_json(app.store(), &calendar::ny(app.host.now()).0.to_string(), app.alpaca_delete_failed(), &app.moomoo)?,
    })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TelegramBody {
    token: String,
    chat_id: String,
}

async fn setup_telegram<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<TelegramBody>,
) -> Answer {
    app.require(&headers)?;
    app.secret_peer(peer)?;
    app.locked("telegram")?;
    let token = b.token.trim();
    let chat = b.chat_id.trim();
    if !envfile::token_ok(token) {
        app.log(
            "/api/setup/telegram",
            peer,
            "refused: not a bot token's shape",
        );
        return Err(ApiError::bad(
            "that is not a bot token's shape (digits, a colon, then about 35 letters, digits, _ or -); nothing was written",
        ));
    }
    if !envfile::chat_id_ok(chat) {
        app.log(
            "/api/setup/telegram",
            peer,
            "refused: not a chat id's shape",
        );
        return Err(ApiError::bad(
            "the chat id is a whole number; nothing was written",
        ));
    }
    app.change(
        "telegram",
        "",
        "TELEGRAM_BOT_TOKEN and TELEGRAM_CHAT_ID written to .env (the values are kept only there)",
    )?;
    if let Err(e) = envfile::set_fields(
        &app.root,
        &[("TELEGRAM_BOT_TOKEN", token), ("TELEGRAM_CHAT_ID", chat)],
    ) {
        let _ = app.change(
            "telegram",
            "",
            "not written: .env could not be saved; it is as it was",
        );
        return Err(e.into());
    }
    app.forget_login("telegram");
    app.log("/api/setup/telegram", peer, "written to .env");
    Ok(Json(
        json!({"telegram_bot_token": "set", "telegram_chat_id": "set"}),
    ))
}

async fn telegram_test<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    if app.answered_here() {
        app.log("/api/setup/telegram/test", peer, "the sandbox");
        return Ok(Json(
            json!({"sent": false, "detail": "the sandbox: nothing was sent"}),
        ));
    }
    {
        let mut last = app.telegram_tested.lock().expect("telegram");
        if last.is_some_and(|t| t.elapsed() < Duration::from_secs(30)) {
            return Ok(Json(
                json!({"sent": false, "wait": true, "detail": "one test message every 30 seconds; wait a moment"}),
            ));
        }
        *last = Some(Instant::now());
    }
    let began = app.test_begins("telegram");
    let env = station_core::Env::load(&app.root)?;
    let Some(t) = alerts::Telegram::from_env(&env) else {
        return Ok(Json(
            json!({"sent": false, "detail": format!("not set: {}", alerts::telegram_missing(&env).join(", "))}),
        ));
    };
    let sent = tokio::task::spawn_blocking(move || {
        t.send("a test message from the terminal's setup page.")
    })
    .await
    .unwrap_or_else(|_| Err("the send did not finish".into()));
    app.keep_test(
        "telegram",
        began,
        match &sent {
            Ok(()) => logins::Check::Ok,
            Err(e) => logins::telegram_check(e),
        },
    );
    app.log(
        "/api/setup/telegram/test",
        peer,
        if sent.is_ok() { "sent" } else { "not sent" },
    );
    Ok(Json(match sent {
        Ok(()) => json!({"sent": true, "detail": "sent; it should be in your Telegram now"}),
        Err(e) => json!({"sent": false, "detail": e}),
    }))
}

fn next_open(now: chrono::DateTime<chrono::Utc>) -> Option<chrono::NaiveDate> {
    let (d, t) = calendar::ny(now);
    if calendar::is_trading_day(d) && t < calendar::open_time() {
        Some(d)
    } else {
        calendar::next_trading_day(d)
    }
}

fn hold_reason(
    system: &SystemSettings,
    s: &dyn strategies::hosted::HostedStrategy,
    symbol: &str,
) -> String {
    let Some(b) = system.bot1.as_ref() else {
        return "no rules section".into();
    };
    let held_as = |t: &str| b.trade_as.get(t).cloned().unwrap_or(t.to_string());
    let names = s.sleeve_names();
    for (t, sleeve) in s.held() {
        if !t.eq_ignore_ascii_case(symbol) {
            continue;
        }
        return match sleeve {
            None if t.eq_ignore_ascii_case(&held_as(&b.core.engine)) => format!(
                "core, trend switch: holds {} ({}) while {} closes above its {}-day line, else {} ({})",
                held_as(&b.core.engine),
                b.core.engine,
                b.core.engine,
                b.core.line_days,
                held_as(&b.core.safe),
                b.core.safe
            ),
            None if t.eq_ignore_ascii_case(&held_as(&b.core.safe)) => format!(
                "core, trend switch: holds {} ({}) while {} closes at or below its {}-day line",
                held_as(&b.core.safe),
                b.core.safe,
                b.core.engine,
                b.core.line_days
            ),
            None => "core's cash: the AI layer's saved Fed call moves the core here".into(),
            Some(k) => {
                let sl = b.sleeves.get(k);
                let params = sl
                    .map(|x| {
                        x.params
                            .iter()
                            .map(|(k, v)| format!("{k} {v}"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    })
                    .unwrap_or_default();
                format!(
                    "sleeve {} ({}): {params}",
                    names.get(k).cloned().unwrap_or_default(),
                    sl.map(|x| x.family.as_str()).unwrap_or("")
                )
            }
        };
    }
    "not one of its rules' tickers".into()
}

async fn desk<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    let read_back = app.me_read_back().await;
    let conn = app.connection_now().await;
    let mut v = app.desk_json(&conn)?;
    v["read_back"] = json!(read_back.map(|r| json!({"at": r.at, "problem": r.problem, "ran_now": r.ran_now,
            "src": "the engine's read-back of the broker (one at a time; the screen asks, at most once a minute)"})));
    Ok(Json(v))
}

pub(crate) const CHECKING: &str = "checking the Gateway…";

#[derive(Clone)]
pub(crate) struct Conn {
    account: Result<String, String>,
    checked_at: String,
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    async fn connection_now(&self) -> Conn {
        let account = self
            .read("account check", async {
                self.host.engine.link_ok().await.map_err(anyhow::Error::msg)
            })
            .await;
        let c = Conn {
            account,
            checked_at: chrono::Utc::now().to_rfc3339(),
        };
        *self.conn.lock().expect("conn") = Some((Instant::now(), c.clone()));
        c
    }

    pub(crate) fn connection_cached(self: &Arc<Self>) -> Conn {
        let last = self.conn.lock().expect("conn").clone();
        let fresh = last
            .as_ref()
            .is_some_and(|(at, _)| at.elapsed() < Duration::from_secs(30));
        let quiet = calendar::gateway_quiet(self.host.now());
        if quiet
            && !fresh
            && let Some((at, account)) = self.host.engine.last_link()
        {
            let c = Conn {
                account,
                checked_at: at.to_rfc3339(),
            };
            *self.conn.lock().expect("conn") = Some((Instant::now(), c.clone()));
            return c;
        }
        let quiet = quiet && last.is_some();
        if !fresh
            && !quiet
            && !self
                .conn_checking
                .swap(true, std::sync::atomic::Ordering::SeqCst)
        {
            let app = self.clone();
            tokio::spawn(async move {
                app.connection_now().await;
                app.conn_checking
                    .store(false, std::sync::atomic::Ordering::SeqCst);
            });
        }
        match last {
            Some((_, c)) => c,
            None => Conn {
                account: Err(CHECKING.into()),
                checked_at: chrono::Utc::now().to_rfc3339(),
            },
        }
    }

    pub(crate) fn desk_json(&self, conn: &Conn) -> Result<Value, ApiError> {
        let app = self;
        let mode = app.mode;
        let m = mode.as_str();
        let now = app.host.now();
        let system = app.system()?;
        let store = app.store();
        let checked_at = conn.checked_at.clone();
        let conn = &conn.account;

        let waiting = app.host.engine.waiting_switches().unwrap_or_default();
        let mut books = vec![];
        let live_up = app.live.host();
        let all: Vec<(Mode, store::Book)> = store
            .books(mode)?
            .into_iter()
            .map(|b| (mode, b))
            .chain(
                store
                    .books(engine::other(mode))?
                    .into_iter()
                    .map(|b| (engine::other(mode), b)),
            )
            .collect();
        for (bm, b) in all {
            let m = bm.as_str();
            let mode = bm;
            let s = app
                .host
                .strategies()
                .into_iter()
                .find(|s| s.name() == b.strategy);
            let mut positions = vec![];
            for p in store.positions(&b.strategy, mode)? {
                if p.shares.abs() < 1e-9 {
                    continue;
                }
                let last = store.bars(&p.symbol)?.last().cloned();
                let all = store.query_json(
                "SELECT order_ref, filled_at, price, id, side, shares FROM fills WHERE strategy = ?1 AND mode = ?2 AND symbol = ?3 ORDER BY id",
                &[&b.strategy, &m, &p.symbol],
            )?;
                let mut run: f64 = p.shares;
                let mut opener = None;
                for f in all.iter().rev() {
                    let sh = f["shares"].as_f64().unwrap_or(0.0);
                    run -= if f["side"] == "BUY" { sh } else { -sh };
                    if run.abs() < 1e-9 {
                        opener = Some(f.clone());
                        break;
                    }
                    if run < 0.0 {
                        break;
                    }
                }
                let opened: Vec<_> = opener.into_iter().collect();
                let by_hand = store.last_set_by_hand(&b.strategy, mode, &p.symbol)?;
                let reason = match (b.strategy.as_str(), s) {
                    ("me", _) => "your own trade from the order ticket".to_string(),
                    (_, Some(s)) => hold_reason(&system, s, &p.symbol),
                    _ => "no strategy runs this book yet".into(),
                };
                positions.push(json!({
                "symbol": p.symbol, "shares": p.shares, "avg_price": p.avg_price,
                "cost": p.shares * p.avg_price,
                "src": format!("table positions, row strategy={} mode={m} symbol={}", b.strategy, p.symbol),
                "last_close": last.as_ref().map(|x| x.close),
                "last_close_src": last.as_ref().map(|x| format!("table bars, row symbol={} date={} (IBKR adjusted daily bars)", p.symbol, x.date)),
                "reason": reason,
                "opened_by": opened.first(),
                "opened_src": opened.first().map(|o| format!("table fills, row id={}", o["id"])),
                "set_by_hand": if opened.is_empty() { by_hand.as_ref().map(|x| x.0.clone()) } else { None },
                "set_by_hand_src": format!("table book_adjustments or notes (paper_books_reset), strategy={} mode={m} symbol={}", b.strategy, p.symbol),
            }));
            }
            let working = store.query_json(
            "SELECT id, order_ref, side, symbol, shares, order_type, limit_price, stop_price, est_price, status, created_at, version FROM orders WHERE strategy = ?1 AND mode = ?2 AND status IN ('sending','working','unknown') ORDER BY id",
            &[&b.strategy, &m],
        )?;
            let borrowed = b.borrowed();
            let overdraft = if bm == app.host.engine.mode() {
                Some(app.host.engine.overdraft(&b.strategy)?)
            } else {
                live_up
                    .as_ref()
                    .and_then(|(lh, _)| lh.engine.overdraft(&b.strategy).ok())
            }
            .or((b.cash >= 0.0).then_some(0.0));
            let overdraft_words = match overdraft {
                Some(o) if o > 1e-9 => Some(format!(
                    "Cash is ${o:.2} below {}: real borrowing, alerted, in the evening report and charged margin interest.",
                    if b.strategy.starts_with("bot1") {
                        "what its sleeves borrowed"
                    } else {
                        "zero"
                    }
                )),
                Some(_) => None,
                None => Some("Overdraft unknown: the live Gateway is not logged in.".to_string()),
            };
            let held_value: f64 = positions.iter().fold(0.0, |a, p| {
                a + p["shares"].as_f64().unwrap_or(0.0)
                    * p["last_close"]
                        .as_f64()
                        .or(p["avg_price"].as_f64())
                        .unwrap_or(0.0)
            });
            let result = b.cash + held_value - b.money;
            let cash_put_in = store.cash_put_in(&b.strategy, mode)?;
            let undo = store.undoable(&b.strategy, mode)?.map(|(batch, words)| {
                json!({"batch": batch, "words": words, "src": format!("table book_adjustments, rows batch={batch}")})
            });
            books.push(json!({
            "strategy": b.strategy, "mode": m, "money": b.money, "cash": b.cash, "borrowed": borrowed,
            "result": result,
            "result_src": format!("table books (cash, money) and positions at the last close in table bars, strategy={} mode={m}", b.strategy),
            "cash_put_in": cash_put_in,
            "cash_put_in_src": format!("table book_adjustments, kind=cash, strategy={} mode={m}", b.strategy),
            "undo": undo,
            "overdraft": overdraft,
            "overdraft_words": overdraft_words,
            "src": format!("table books, row strategy={} mode={m}", b.strategy),
            "switching": waiting
                .get(&b.strategy)
                .filter(|w| engine::other(w.to) == mode)
                .map(|w| live::switch_json(app, &b.strategy, w)),
            "positions": positions,
            "working": working.into_iter().map(|o| {
                let id = o["id"].clone();
                let mut o = Value::Object(o);
                o["src"] = format!("table orders, row id={id}").into();
                o
            }).collect::<Vec<_>>(),
        }));
        }

        let halts: Vec<Value> = store
        .query_json(
            "SELECT id, strategy, reason, detail, since FROM halts WHERE mode = ?1 AND cleared_at IS NULL ORDER BY id",
            &[&m],
        )?
        .into_iter()
        .map(|h| {
            let id = h["id"].clone();
            let mut h = Value::Object(h);
            h["src"] = format!("table halts, row id={id}").into();
            h
        })
        .collect();

        let refused = app.host.refused();
        let mut plans = vec![];
        let session = next_open(now);
        for s in app.host.strategies() {
            let name = s.name();
            let Some(session) = session else { break };
            let mode = app.host.engine.strategy_mode(name).unwrap_or(mode);
            let m = mode.as_str();
            if let Some(w) = waiting.get(name).filter(|w| engine::other(w.to) == mode) {
                let sw = live::switch_json(app, name, w);
                let sales: Vec<Value> = store
                    .positions(name, mode)?
                    .into_iter()
                    .map(|p| {
                        let shares = (p.shares
                            - store
                                .working_sell_shares(name, mode, &p.symbol)
                                .unwrap_or(0.0))
                        .floor();
                        json!({
                            "side": "SELL", "symbol": p.symbol, "shares": shares,
                            "shares_src": format!("table positions, row strategy={name} mode={m} symbol={}", p.symbol),
                            "kind": "market on open", "est_price": p.avg_price, "value": shares * p.avg_price,
                            "price_src": format!("table positions, row strategy={name} mode={m} symbol={} (the book's cost; sized at the saved close when the run sends it)", p.symbol),
                        })
                    })
                    .filter(|v| v["shares"].as_f64().unwrap_or(0.0) >= 1.0)
                    .collect();
                plans.push(json!({
                    "strategy": name, "mode": m, "session": session.to_string(),
                    "text": format!("{}. Its rules' orders are not sent while the switch waits; only this sale goes.", sw["words"].as_str().unwrap_or_default()),
                    "switching": sw,
                    "refused": refused.get(name),
                    "instructions": [],
                    "src": sw["src"].clone(),
                    "intents": sales,
                }));
                continue;
            }
            let saved = store.targets_for(name, mode, &session.to_string())?;
            let Some((signal_day, version, text)) = saved else {
                plans.push(json!({
                "strategy": name, "mode": m, "session": session.to_string(),
                "text": format!("No signals saved yet for the {session} open: the evening run after the last close saves them."),
                "instructions": store.instructions(Some(name), mode, &session.to_string()).unwrap_or_default().iter().map(|i| json!({
                    "id": i.id, "kind": i.kind, "symbol": i.symbol, "from": i.first_session, "until": i.last_session,
                    "given_by": i.given_by, "given_at": i.given_at, "words": watches::instruction_words(i),
                    "src": format!("table bot_instructions, row id={}", i.id),
                })).collect::<Vec<_>>(),
                "refused": refused.get(name),
                "intents": [],
            }));
                continue;
            };
            let saved: host::Saved = serde_json::from_str(&text).map_err(anyhow::Error::from)?;
            let signal = signal_day.parse().map_err(anyhow::Error::from)?;
            let words = app.host.describe_plan_in(s, &saved, signal, mode)?;
            let (intents, _) = app.host.intents_in(s, &saved, session, mode)?;
            plans.push(json!({
            "strategy": name, "mode": m, "session": session.to_string(), "signal_day": signal_day,
            "version": version, "text": words, "refused": refused.get(name),
            "instructions": store.instructions(Some(name), mode, &session.to_string()).unwrap_or_default().iter().map(|i| json!({
                "id": i.id, "kind": i.kind, "symbol": i.symbol, "from": i.first_session, "until": i.last_session,
                "given_by": i.given_by, "given_at": i.given_at, "words": watches::instruction_words(i),
                "src": format!("table bot_instructions, row id={}", i.id),
            })).collect::<Vec<_>>(),
            "src": format!("table targets, row strategy={name} mode={m} session_day={session} (signal_day {signal_day}); sized from the book now"),
            "intents": intents.iter().map(|i| json!({
                "side": i.side.as_str(), "symbol": i.symbol, "shares": i.shares,
                "shares_src": format!("worked out now from table books and positions, rows strategy={name} mode={m}, at the {signal_day} close in table targets"),
                "est_price": i.est_price, "value": i.value(), "stop": i.stop,
                "kind": "market on open",
                "price_src": format!("table targets, row strategy={name} session_day={session}: the {signal_day} close"),
            })).collect::<Vec<_>>(),
        }));
        }

        let env = station_core::Env::load(&app.root)?;
        let free = engine::free_bytes(&app.root).ok();
        let bars_problem = store
            .host_state("host", mode, host::BARS_PROBLEM)?
            .and_then(|v| serde_json::from_str::<Value>(&v).ok());
        let mut settings_notes = vec![];
        match SystemSettings::read(&app.root) {
            Ok(f) => settings_notes.extend(app.host.engine.file_differences(&f)),
            Err(e) => settings_notes.push(format!(
                "config/system.yaml cannot be read ({e}); the last copy that read cleanly is in use"
            )),
        }
        if let Ok((_, Some(why))) = app.host.engine.exclusions() {
            settings_notes.push(why);
        }
        Ok(json!({
            "now": now.to_rfc3339(),
            "mode": m,
            "mode_src": "the engine's mode, decided when the service started from config/system.yaml, the LIVE file and .env (changed by hand only; not on the screen)",
            "pause": app.root.join("PAUSE").exists(),
            "disk": free.map(|f| json!({
                "free_gb": f as f64 / 1073741824.0,
                "state": if f < engine::MIN_FREE_FOR_ENTRY { "full" } else if f < 1073741824 { "low" } else if f < 5 * 1073741824 { "warn" } else { "ok" },
                "src": format!("free space on the disk holding {}, read now", app.root.display()),
            })),
            "bars_problem": bars_problem.map(|v| json!({"since": v["since"], "detail": v["detail"],
                "words": "Daily bars cannot be read: nothing is decided on old bars. The run is tried again every few minutes while its window is open, then at the pre-open (catch-up) until 9:12. Stops already at the broker stay live; orders already saved for an open still go.",
                "src": format!("table host_state, row strategy=host mode={m} key={}", host::BARS_PROBLEM)})),
            "settings_notes": settings_notes,
            "connection": {
                "ok": conn.is_ok(),
                "ibkr_off": station_core::ibkr_off(&app.root),
            "checking": conn.as_ref().err().is_some_and(|e| e == CHECKING),
                "account": conn.as_ref().ok().map(|a| station_core::live::mask(a)),
                "problem": conn.as_ref().err(),
                "src": format!("IBKR Gateway (port 4002, the service's own connection): account check at {checked_at}"),
            },
            "telegram": if alerts::telegram_missing(&env).is_empty() { "set" } else { "not set" },
            "books": books,
            "halts": halts,
            "reconcile": reconcile::desk_part(app)?,
            "plans": plans,
            "refused": refused,
        }))
    }
}

fn borrow_words(system: &SystemSettings, strategy: &str, money: Option<f64>) -> Option<String> {
    system.borrow.get(strategy)?;
    let b = system.bot1.as_ref()?;
    let n = b.sleeves.iter().filter(|s| s.enabled).count() as f64;
    let slot = b.slot?;
    let money = money.unwrap_or(0.0);
    Some(format!(
        "Borrows as tested: ${:.0} can hold about ${:.0}, the rest from your account.",
        money,
        money * (1.0 + n * slot)
    ))
}

#[derive(Deserialize)]
struct SearchQ {
    q: String,
}

fn symbol_ok(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 12
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
}

fn crypto_pair_syntax_ok(s: &str) -> bool {
    let Some((base, "USD")) = s.split_once('/') else {
        return false;
    };
    (2..=10).contains(&base.len())
        && base.starts_with(|c: char| c.is_ascii_uppercase())
        && base
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
}

pub(crate) fn crypto_pair_of(s: &str) -> Option<String> {
    let s = s.trim().to_ascii_uppercase();
    if crypto_pair_syntax_ok(&s) {
        return Some(s);
    }
    if let Some((base, "USD")) = s.split_once('-') {
        let pair = format!("{base}/USD");
        if crypto_pair_syntax_ok(&pair) {
            return Some(pair);
        }
    }
    if s.len() >= 6 && !s.contains('.') && !s.contains('/') && s.ends_with("USD") {
        let pair = format!("{}/USD", &s[..s.len() - 3]);
        if crypto_pair_syntax_ok(&pair) {
            return Some(pair);
        }
    }
    None
}

pub(crate) fn webull_crypto_of(s: &str) -> Option<String> {
    crypto_pair_of(s).map(|p| p.replace('/', ""))
}

pub(crate) fn chart_symbol_ok(s: &str) -> bool {
    symbol_ok(s) || crypto_pair_of(s).is_some()
}

fn market_symbol_ok(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 16
        && !s.contains("..")
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '/' | '$'))
}

fn schwab_sec_type(main: Option<&str>) -> &'static str {
    match main {
        Some("EQUITY" | "MUTUAL_FUND") => "STK",
        Some("FUTURE") => "FUT",
        Some("INDEX") => "IND",
        Some("OPTION" | "FUTURE_OPTION") => "OPT",
        Some("FOREX") => "CASH",
        _ => "STK",
    }
}

fn schwab_quote_json(sym: &str, q: Option<&::schwab::market::Quote>, at: &str) -> Value {
    if let Some(q) = q
        && q.last.or(q.mark).or(q.prev_close).or(q.bid).is_some()
    {
        let state = if q.realtime == Some(false) {
            "delayed"
        } else {
            "live"
        };
        return json!({
            "state": state,
            "words": format!("From Schwab: {state}."),
            "last": q.last.or(q.mark),
            "bid": q.bid,
            "ask": q.ask,
            "close": q.prev_close,
            "src": format!("Schwab quote at {at}"),
        });
    }
    json!({
        "state": "missing",
        "words": format!("No quote from Schwab for {sym}."),
        "src": format!("Schwab quote at {at}"),
    })
}

fn kind_of(sec_type: &str, stock_type: &str) -> &'static str {
    match (sec_type, stock_type) {
        ("STK", "ETF" | "ETN" | "ETC" | "ETP") => "fund",
        ("STK", "") => "stock or fund",
        ("STK", _) => "stock",
        ("FUND", _) => "fund",
        ("OPT", _) | ("FOP", _) => "option",
        ("FUT", _) | ("CONTFUT", _) => "future",
        ("CRYPTO", _) => "crypto",
        ("PERP", _) => "perp",
        ("CASH", _) => "fx",
        ("EVENT", _) => "event",
        ("IND", _) => "index",
        _ => "other",
    }
}

async fn market_search<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<SearchQ>,
) -> Answer {
    app.require(&headers)?;
    let q = q.q.trim().to_string();
    if q.is_empty()
        || q.len() > 40
        || !q
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || " .-&/$:".contains(c))
    {
        return Err(ApiError::bad(
            "search for a symbol or a name: letters, digits, spaces",
        ));
    }
    let at = chrono::Utc::now().to_rfc3339();
    let found = app.read("symbol search", app.host.engine.search(&q)).await;
    let ibkr_err = match &found {
        Ok(v) if v.iter().any(|m| !m.symbol.is_empty()) => {
            return Ok(Json(json!({
                "matches": v.iter().filter(|m| !m.symbol.is_empty()).map(|m| json!({
                    "symbol": m.symbol, "sec_type": m.sec_type, "kind": kind_of(&m.sec_type, ""),
                    "exchange": m.primary_exchange, "currency": m.currency,
                    "description": m.description, "derivatives": m.derivatives,
                })).collect::<Vec<_>>(),
                "src": format!("IBKR symbol search (matching symbols) for \"{q}\" at {at}"),
            })));
        }
        Ok(_) => None,
        Err(e) => Some(e.clone()),
    };
    if !q.contains(' ') {
        let upper = q.to_ascii_uppercase();
        if let Some(n) = app.schwab_named(&upper).await {
            let sec_type = schwab_sec_type(n.main_type.as_deref());
            let kind = ::schwab::market::kind_words(n.main_type.as_deref(), n.sub_type.as_deref())
                .unwrap_or_else(|| kind_of(sec_type, "").to_string())
                .to_lowercase();
            let mut out = json!({
                "matches": [{
                    "symbol": n.symbol,
                    "sec_type": sec_type,
                    "kind": kind,
                    "exchange": n.exchange.unwrap_or_default(),
                    "currency": "USD",
                    "description": n.name.unwrap_or_default(),
                    "derivatives": "",
                }],
                "src": format!("Schwab instrument lookup for \"{q}\" at {at}"),
            });
            if let Some(e) = ibkr_err {
                out["ibkr_problem"] = json!(e);
            }
            return Ok(Json(out));
        }
    }
    Ok(Json(match ibkr_err {
        Some(e) => json!({"matches": [], "ibkr_offline": true, "problem": e}),
        None => json!({
            "matches": [],
            "src": format!("IBKR symbol search (matching symbols) for \"{q}\" at {at}"),
        }),
    }))
}

#[derive(Deserialize)]
struct InfoQ {
    symbol: String,
    #[serde(default)]
    sec_type: Option<String>,
}

async fn market_info<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<InfoQ>,
) -> Answer {
    app.require(&headers)?;
    let sym = q.symbol.trim().to_ascii_uppercase();
    if !market_symbol_ok(&sym) {
        return Err(ApiError::bad("not a symbol"));
    }
    let ty = q
        .sec_type
        .unwrap_or_else(|| "STK".into())
        .to_ascii_uppercase();
    let at = chrono::Utc::now().to_rfc3339();
    let excluded = Exclusions::load(&app.root)
        .ok()
        .and_then(|x| x.blocking(&sym).map(|i| i.name.clone()));
    let crypto_pair = crypto_pair_of(&sym);
    if ty == "CRYPTO" || (ty == "STK" && crypto_pair.is_some()) {
        let pair = crypto_pair.unwrap_or_else(|| sym.clone());
        let wb_sym = pair.replace('/', "");
        let has_px = |v: &Value| {
            ["last", "bid", "ask"]
                .iter()
                .any(|k| v[k].as_f64().is_some_and(|x| x.is_finite() && x > 0.0))
        };
        let to_quote = |v: &Value, who: &str| {
            json!({
                "state": "live",
                "words": format!("From {who}: live 24/7 spot crypto."),
                "last": v["last"],
                "bid": v["bid"],
                "ask": v["ask"],
                "close": v["close"],
                "open": v["open"],
                "high": v["high"],
                "low": v["low"],
                "volume": v["volume"],
                "src": v["src"],
                "at": v["read_at"].as_str().unwrap_or(&at),
            })
        };
        let alpaca_q = app
            .alpaca_quotes_json(std::slice::from_ref(&pair))
            .await
            .ok()
            .and_then(|(list, _)| list.into_iter().next())
            .filter(has_px);
        let q = if let Some(v) = alpaca_q {
            to_quote(&v, "Alpaca")
        } else {
            let webull_q = app
                .webull_crypto_quotes_json(std::slice::from_ref(&wb_sym))
                .await
                .ok()
                .and_then(|list| list.into_iter().next())
                .filter(has_px);
            if let Some(v) = webull_q {
                to_quote(&v, "Webull")
            } else {
                json!({
                    "state": "missing",
                    "words": "No live crypto quote yet: connect Alpaca or Webull API keys on Setup.",
                })
            }
        };
        return Ok(Json(json!({
            "symbol": pair,
            "sec_type": "CRYPTO",
            "kind": "crypto",
            "details_src": format!("Spot crypto quote at {at}"),
            "quote": q,
            "brokers": {
                "alpaca": format!("Alpaca trades 24/7 spot crypto ({pair}) — whole coins, fractional coins, or dollars."),
                "webull": format!("Webull trades 24/7 spot crypto ({wb_sym}) — whole coins, fractional coins, or dollars."),
                "ibkr": "Interactive Brokers stock ticket does not place spot crypto; use Alpaca or Webull.",
                "kalshi": "Kalshi trades event contracts and perpetuals, not spot crypto.",
            },
            "ticket": "yes",
            "excluded": excluded,
        })));
    }
    if ty != "STK" && ty != "IND" {
        if let Some(n) = app.schwab_named(&sym).await {
            let kind = ::schwab::market::kind_words(n.main_type.as_deref(), n.sub_type.as_deref())
                .unwrap_or_else(|| kind_of(&ty, "x").to_string())
                .to_lowercase();
            let q = schwab_quote_json(&sym, n.quote.as_ref(), &at);
            let words = n.words();
            return Ok(Json(json!({
                "symbol": sym,
                "sec_type": ty,
                "kind": kind,
                "name": n.name,
                "exchange": n.exchange,
                "details_src": format!("Schwab instrument reference at {at}"),
                "quote": q,
                "brokers": {
                    "ibkr": "Interactive Brokers lists it. The order ticket takes stocks and funds now; options and futures are coming.",
                    "schwab": format!("Schwab lists it ({words})."),
                    "kalshi": "Kalshi trades event contracts, not this.",
                },
                "ticket": "coming",
                "excluded": excluded,
            })));
        }
        return Ok(Json(json!({
            "symbol": sym, "sec_type": ty, "kind": kind_of(&ty, "x"),
            "quote": {"state": "missing", "words": "Quotes and charts for this type are coming."},
            "brokers": {"ibkr": "Interactive Brokers lists it. The order ticket takes stocks and funds now; options and futures are coming.", "kalshi": "Kalshi trades event contracts, not this."},
            "ticket": "coming", "excluded": excluded,
        })));
    }
    let details = if symbol_ok(&sym) {
        app.read("contract details", app.host.engine.details(&sym, &ty))
            .await
    } else {
        Err("IBKR symbol format differs".into())
    };
    let quote = if ty == "STK" && symbol_ok(&sym) {
        app.read("quote", app.host.engine.quote(&sym)).await
    } else if ty == "STK" {
        Err("IBKR symbol format differs".into())
    } else {
        Err("quotes for indexes are not read".into())
    };
    if let Ok(x) = &quote {
        app.saw_quote(&sym, x.last, x.close, "IBKR quote, Market page");
    }
    let d = details.as_ref().ok().and_then(|v| v.first());
    let schwab_n = if details.is_err() || quote.is_err() {
        app.schwab_named(&sym).await
    } else {
        None
    };
    let mut kind = d
        .map(|d| kind_of(&d.sec_type, &d.stock_type))
        .unwrap_or("unknown");
    let mut name = d.map(|d| d.long_name.clone());
    let mut details_src = format!("IBKR contract details at {at}");
    let mut q = quote_json(&sym, &quote, &at);
    let mut brokers = json!({
        "ibkr": match &details {
            Ok(v) if !v.is_empty() => format!(
                "Interactive Brokers can trade it ({} on {}, in {}).",
                d.map(|d| d.long_name.as_str()).unwrap_or(""),
                d.map(|d| d.primary_exchange.as_str()).unwrap_or(""),
                d.map(|d| d.currency.as_str()).unwrap_or("")
            ),
            Ok(_) => "Interactive Brokers lists no such contract.".to_string(),
            Err(e) => format!("Interactive Brokers could not be asked: {e}"),
        },
        "kalshi": "Kalshi trades event contracts, not stocks or funds.",
    });
    if let Some(n) = schwab_n {
        if quote.is_err() && n.quote.is_some() {
            q = schwab_quote_json(&sym, n.quote.as_ref(), &at);
        }
        if name.is_none() {
            name = n.name.clone();
        }
        if details.is_err() {
            details_src = format!("Schwab instrument reference at {at}");
            if kind == "unknown" {
                kind = match (n.main_type.as_deref(), n.sub_type.as_deref()) {
                    (_, Some("ETF" | "ETN" | "CEF")) => "fund",
                    (Some("EQUITY"), _) => "stock",
                    (Some("INDEX"), _) => "index",
                    (Some("FUTURE"), _) => "future",
                    _ => "unknown",
                };
            }
        }
        brokers["schwab"] = json!(format!("Schwab lists it ({}).", n.words()));
    }
    let ticket = if ty == "STK" && matches!(kind, "stock" | "fund" | "stock or fund" | "unknown") {
        "yes"
    } else {
        "coming"
    };
    Ok(Json(json!({
        "symbol": sym, "sec_type": ty, "kind": kind,
        "name": name,
        "stock_type": d.map(|d| d.stock_type.clone()),
        "category": d.map(|d| d.category.clone()),
        "details_src": details_src,
        "quote": q,
        "brokers": brokers,
        "ticket": ticket,
        "excluded": excluded,
    })))
}

pub(crate) fn quote_json(sym: &str, quote: &Result<::broker::Quote, String>, at: &str) -> Value {
    match quote {
        Ok(q) => {
            let has = q.last.or(q.close).or(q.bid).is_some();
            let delayed = q
                .data_type
                .as_deref()
                .is_some_and(|t| t.starts_with("delayed"));
            let state = if !has {
                "missing"
            } else if delayed {
                "delayed"
            } else {
                "live"
            };
            let words = match state {
                "missing" => format!(
                    "No quote: the broker sent no price for {sym}{}.",
                    if q.notices.is_empty() {
                        String::new()
                    } else {
                        format!(" ({})", q.notices.join("; "))
                    }
                ),
                "delayed" => format!(
                    "Delayed: the account has no live data for {sym}; these prices are 15 to 20 minutes old or the last delayed values."
                ),
                _ => format!(
                    "From IBKR: {}.",
                    q.data_type.clone().unwrap_or_else(|| "live".into())
                ),
            };
            json!({
                "state": state, "words": words, "last": q.last, "bid": q.bid, "ask": q.ask,
                "close": q.close, "data_type": q.data_type, "notices": q.notices,
                "src": format!("IBKR market data snapshot at {at}"),
            })
        }
        Err(e) => {
            json!({"state": "missing", "words": format!("No quote: {e}"), "src": format!("IBKR market data snapshot at {at}")})
        }
    }
}

#[derive(Deserialize)]
struct BarsQ {
    symbol: String,
    #[serde(default)]
    days: Option<u32>,
    #[serde(default)]
    size: Option<String>,
    #[serde(default)]
    span: Option<String>,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    ext: Option<String>,
    #[serde(default)]
    ind: Option<String>,
}

async fn market_bars<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<BarsQ>,
) -> Answer {
    app.require(&headers)?;
    let sym = q.symbol.trim().to_ascii_uppercase();
    if !chart_symbol_ok(&sym) {
        return Err(ApiError::bad("not a symbol"));
    }
    let wanted = scanner::view::wanted_indicators(q.ind.as_deref()).map_err(ApiError::bad)?;
    match q.source.as_deref() {
        None | Some("ibkr") => {
            if crypto_pair_of(&sym).is_some() {
                return Ok(Json(json!({
                    "symbol": sym,
                    "bars": [],
                    "problem": "IBKR stock bars do not cover spot crypto: use Alpaca or Webull",
                })));
            }
        }
        Some("schwab") => {
            let (Some(size), Some(span)) = (q.size.as_deref(), q.span.as_deref()) else {
                return Err(ApiError::bad("Schwab's bars need a size and a span"));
            };
            let ext = q.ext.as_deref() == Some("1");
            let mut v = app.schwab_bars_json(&sym, size, span, ext).await?;
            scanner::view::add_indicators(&mut v, &wanted);
            return Ok(Json(v));
        }
        Some("webull") => {
            let (Some(size), Some(span)) = (q.size.as_deref(), q.span.as_deref()) else {
                return Err(ApiError::bad("Webull's bars need a size and a span"));
            };
            let ext = q.ext.as_deref() == Some("1");
            let mut v = app.webull_bars_json(&sym, size, span, ext).await?;
            scanner::view::add_indicators(&mut v, &wanted);
            return Ok(Json(v));
        }
        Some("moomoo") => {
            let (Some(size), Some(span)) = (q.size.as_deref(), q.span.as_deref()) else {
                return Err(ApiError::bad("Moomoo's bars need a size and a span"));
            };
            let ext = q.ext.as_deref() == Some("1");
            let mut v = app.moomoo_bars_json(&sym, size, span, ext).await?;
            scanner::view::add_indicators(&mut v, &wanted);
            return Ok(Json(v));
        }
        Some("alpaca") => {
            let (Some(size), Some(span)) = (q.size.as_deref(), q.span.as_deref()) else {
                return Err(ApiError::bad("Alpaca's bars need a size and a span"));
            };
            let ext = q.ext.as_deref() == Some("1");
            let mut v = app.alpaca_bars_json(&sym, size, span, ext).await?;
            scanner::view::add_indicators(&mut v, &wanted);
            return Ok(Json(v));
        }
        Some(_) => {
            return Err(ApiError::bad(
                "source: ibkr, schwab, webull, moomoo or alpaca",
            ));
        }
    }
    if let Some(size) = &q.size {
        let pair = chart_pair(size, q.span.as_deref().unwrap_or(""))
            .ok_or_else(|| ApiError::bad("not a bar size and span the chart reads"))?;
        let mut v = app.history_json(&sym, pair, "terminal chart").await;
        scanner::view::add_indicators(&mut v, &wanted);
        return Ok(Json(v));
    }
    let days = q.days.unwrap_or(365);
    if days > 365 {
        return Err(ApiError::bad(
            "days: at most 365 (IBKR refuses more given in days)",
        ));
    }
    Ok(Json(
        app.bars_json(&sym, days.max(20), "terminal chart").await,
    ))
}

pub fn read_before_the_close(read_at: Option<&str>, now: chrono::DateTime<chrono::Utc>) -> bool {
    let Some(r) = read_at.and_then(|r| chrono::DateTime::parse_from_rfc3339(r).ok()) else {
        return false;
    };
    let (rd, rt) = calendar::ny(r.with_timezone(&chrono::Utc));
    let (nd, nt) = calendar::ny(now);
    rd == nd
        && calendar::is_trading_day(nd)
        && rt < calendar::close_time(nd)
        && nt >= calendar::close_time(nd)
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    pub(crate) async fn bars_json(&self, sym: &str, days: u32, purpose: &str) -> Value {
        let key = format!("{sym}:{days}");
        let now = self.host.now();
        let kept = || {
            self.charts
                .lock()
                .expect("charts")
                .get(&key)
                .filter(|(at, v)| {
                    at.elapsed() < CHART_FOR
                        && !read_before_the_close(v["read_at_utc"].as_str(), now)
                })
                .map(|(_, v)| v.clone())
        };
        if let Some(v) = kept() {
            return v;
        }
        let gate = self.chart_gate(&key);
        let _one = gate.lock().await;
        if let Some(v) = kept() {
            return v;
        }
        let read_at = chrono::Utc::now().to_rfc3339();
        let bars = self
            .read(
                "daily bars",
                self.host.engine.daily_bars(
                    sym,
                    days,
                    &format!("{purpose} (shown only: not kept, never used for signals)"),
                ),
            )
            .await;
        let (bars, kind) = match bars {
            Err(e) if e.contains("162") => {
                let adj = self
                    .read(
                        "adjusted daily bars",
                        self.host.engine.adjusted_daily_bars(
                            sym,
                            ::broker::BarSpan::Days(days),
                            &format!(
                                "{purpose} (shown only, as-traded bars refused with error 162)"
                            ),
                        ),
                    )
                    .await;
                match adj {
                    Ok(b) => (
                        Ok(b),
                        "dividend-adjusted (IBKR refused the as-traded bars with error 162: another session holds this account's market data)",
                    ),
                    Err(_) => (Err(e), ""),
                }
            }
            other => (other, "as traded, split-adjusted"),
        };
        let v = match bars {
            Ok(b) => json!({
                "symbol": sym,
                "bars": b.iter().map(|x| json!({"time": x.date.to_string(), "open": x.open, "high": x.high, "low": x.low, "close": x.close, "volume": x.volume})).collect::<Vec<_>>(),
                "src": format!("IBKR daily bars ({kind}), {days} days, read at {read_at}; the read is logged in logs/{}/bars_log.jsonl", self.mode),
                "adjusted": kind.starts_with("dividend"),
                "read_at_utc": now.to_rfc3339(),
            }),
            Err(e) => {
                self.chart_reads.lock().expect("charts").remove(&key);
                return json!({"symbol": sym, "bars": [], "problem": e});
            }
        };
        self.keep_chart(key, v.clone());
        v
    }

    fn chart_gate(&self, key: &str) -> Arc<tokio::sync::Mutex<()>> {
        self.chart_reads
            .lock()
            .expect("charts")
            .entry(key.to_string())
            .or_default()
            .clone()
    }

    fn keep_chart(&self, key: String, v: Value) {
        let mut c = self.charts.lock().expect("charts");
        c.retain(|_, (at, _)| at.elapsed() < CHART_FOR);
        while c.len() >= CHARTS_KEPT {
            let Some(oldest) = c
                .iter()
                .min_by_key(|(_, (at, _))| *at)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            c.remove(&oldest);
        }
        c.insert(key.clone(), (Instant::now(), v));
        drop(c);
        self.chart_reads.lock().expect("charts").remove(&key);
    }

    pub fn charts_kept(&self) -> usize {
        self.charts.lock().expect("charts").len()
    }

    pub(crate) async fn history_json(
        &self,
        sym: &str,
        pair: ::broker::Pair,
        purpose: &str,
    ) -> Value {
        let (size, span) = (pair.size, pair.span);
        let key = format!("{sym}:{}:{}", size.name(), span.sent());
        let now = self.host.now();
        let kept = || {
            let c = self.charts.lock().expect("charts");
            let (at, v) = c.get(&key)?;
            let keep = if size.intraday() {
                INTRADAY_FOR
            } else {
                CHART_FOR
            };
            let refused_day = !size.intraday() && v.get("problem").is_some();
            (!refused_day
                && at.elapsed() < keep
                && !read_before_the_close(v["read_at_utc"].as_str(), now))
            .then(|| v.clone())
        };
        if let Some(mut v) = kept() {
            self.attach_pm_levels(sym, &mut v);
            self.attach_volume_stats(sym, &mut v);
            return v;
        }
        let gate = self.chart_gate(&key);
        let _one = gate.lock().await;
        if let Some(mut v) = kept() {
            self.attach_pm_levels(sym, &mut v);
            self.attach_volume_stats(sym, &mut v);
            return v;
        }
        let read_at = chrono::Utc::now().to_rfc3339();
        let shown = format!("{purpose} (shown only: not kept, never used for signals)");
        let what = format!("{} bars", size.sent());
        let bars = self
            .read(
                &what,
                self.host.engine.history_bars(sym, size, span, &shown),
            )
            .await;
        let (bars, kind) = match bars {
            Err(e) if e.contains("162") => match span.as_bar_span().filter(|_| !size.intraday()) {
                Some(s) => {
                    let adj = self
                        .read(
                            "adjusted daily bars",
                            self.host.engine.adjusted_daily_bars(
                                sym,
                                s,
                                &format!(
                                    "{purpose} (shown only, as-traded bars refused with error 162)"
                                ),
                            ),
                        )
                        .await;
                    match adj {
                        Ok(b) => (
                            Ok(b.iter()
                                .map(|x| ::broker::TimedBar {
                                    at: ::broker::BarTime::Day(x.date),
                                    open: x.open,
                                    high: x.high,
                                    low: x.low,
                                    close: x.close,
                                    volume: x.volume,
                                })
                                .collect::<Vec<_>>()),
                            "dividend-adjusted (IBKR refused the as-traded bars with error 162: another session holds this account's market data)",
                        ),
                        Err(_) => (Err(e), ""),
                    }
                }
                None => (Err(refused_162(&e)), ""),
            },
            other => (other, "as traded, split-adjusted"),
        };
        let v = match bars {
            Ok(b) => json!({
                "symbol": sym,
                "size": size.name(),
                "span": span.sent(),
                "intraday": size.intraday(),
                "bars": b.iter().map(bar_json).collect::<Vec<_>>(),
                "src": format!(
                    "IBKR {} bars ({kind}, regular hours), {} as sent, read at {read_at}{}; the read is logged in logs/{}/bars_log.jsonl",
                    size.sent(),
                    span.sent(),
                    if size.intraday() { "; times are New York's" } else { "" },
                    self.mode
                ),
                "adjusted": kind.starts_with("dividend"),
                "read_at_utc": now.to_rfc3339(),
                "session": session_json(now),
            }),
            Err(e) => json!({
                "symbol": sym,
                "size": size.name(),
                "span": span.sent(),
                "bars": [],
                "problem": e,
                "read_at_utc": now.to_rfc3339(),
            }),
        };
        let mut v = v;
        scanner::view::add_session_marks(&mut v);
        self.keep_chart(key, v.clone());
        self.attach_pm_levels(sym, &mut v);
        self.attach_volume_stats(sym, &mut v);
        v
    }
}

pub(crate) fn session_json(now: chrono::DateTime<chrono::Utc>) -> Value {
    let (d, _) = calendar::ny(now);
    json!({
        "day": d.to_string(),
        "trading": calendar::is_trading_day(d),
        "close": calendar::close_time(d).format("%H:%M").to_string(),
    })
}

const INTRADAY_FOR: Duration = Duration::from_secs(45);

pub fn chart_pair(size: &str, span: &str) -> Option<::broker::Pair> {
    let size = ::broker::BarSize::parse(size)?;
    let span = ::broker::Span::parse(span).ok()?;
    ::broker::PROBE
        .iter()
        .find(|p| p.size == size && p.span == span)
        .copied()
}

fn refused_162(e: &str) -> String {
    format!(
        "IBKR refused these bars with error 162: another session (TWS or the IBKR app, logged in elsewhere) holds this account's market data, or IBKR's limit on history reads was reached. Nothing more was asked. ({e})"
    )
}

pub fn ny_wall(t: i64) -> i64 {
    match chrono::DateTime::from_timestamp(t, 0) {
        Some(dt) => {
            let (d, tm) = calendar::ny(dt);
            d.and_time(tm).and_utc().timestamp()
        }
        None => t,
    }
}

fn bar_json(x: &::broker::TimedBar) -> Value {
    let (time, utc) = match x.at {
        ::broker::BarTime::Day(d) => (json!(d.to_string()), Value::Null),
        ::broker::BarTime::At(t) => (json!(ny_wall(t)), json!(t)),
    };
    json!({"time": time, "utc": utc, "open": x.open, "high": x.high, "low": x.low, "close": x.close, "volume": x.volume})
}

// ---------------------------------------------------------------- ticket

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
struct TicketBody {
    symbol: String,
    side: String,
    shares: u32,
    /// "moo" (market on open) or "limit" (a day limit while the market is open).
    order_type: String,
    #[serde(default)]
    limit_price: Option<f64>,
    /// "regular" (none given) or "extended" (a limit, pre-market and after
    /// hours). IBKR has no overnight session here.
    #[serde(default)]
    session: Option<String>,
    /// Jeszie's Go ahead on an excluded ticker.
    #[serde(default)]
    go_ahead: bool,
    /// Jeszie's tick to go on while an earlier order of the same symbol and
    /// side today has no clear answer.
    #[serde(default)]
    unclear_ok: bool,
    /// What Jeszie typed when the order was said in dollars ("500.00"),
    /// for the record and the Preview's check only: the order is in shares.
    #[serde(default)]
    dollars: Option<String>,
    /// At a Send, the mode its Preview ran in ("paper" or "live"); a Send
    /// without it, or in another mode now, sends nothing.
    #[serde(default)]
    expected_mode: Option<String>,
}

/// The most one ticket takes in dollars, in cents.
const DOLLARS_MAX_CENTS: i64 = 100_000_000;

/// Dollars as typed ("500", "500.5", "1,000.00", "$500") in whole cents.
fn dollars_cents(typed: &str) -> Result<i64, String> {
    let t: String = typed
        .trim()
        .trim_start_matches('$')
        .chars()
        .filter(|c| *c != ',')
        .collect();
    let bad = || {
        format!(
            "Dollars: an amount like 500 or 500.25 (\"{}\" is not one).",
            typed.trim()
        )
    };
    let (whole, frac) = t.split_once('.').unwrap_or((t.as_str(), ""));
    let digits = |s: &str| s.chars().all(|c| c.is_ascii_digit());
    if whole.is_empty() || whole.len() > 9 || frac.len() > 2 || !digits(whole) || !digits(frac) {
        return Err(bad());
    }
    let c = whole.parse::<i64>().map_err(|_| bad())? * 100
        + format!("{frac:0<2}").parse::<i64>().map_err(|_| bad())?;
    if c == 0 {
        return Err("Dollars: more than $0.00.".into());
    }
    if c > DOLLARS_MAX_CENTS {
        return Err("Dollars: at most $1,000,000.00 on one order.".into());
    }
    Ok(c)
}

/// A price in ten-thousandths of a dollar, so a quote's fourth decimal is
/// kept and money stays in whole numbers.
fn price_units(p: f64) -> Option<i64> {
    (p.is_finite() && p > 0.0 && p < 1_000_000.0)
        .then(|| (p * 10_000.0).round() as i64)
        .filter(|u| *u > 0)
}

/// Whole shares the dollars come to at a price: rounded down.
fn shares_for(cents: i64, units: i64) -> i64 {
    cents * 100 / units
}

/// "$1,000.00"
fn money_words(cents: i64) -> String {
    let d = (cents / 100).to_string();
    let mut s = String::new();
    for (n, c) in d.chars().enumerate() {
        if n > 0 && (d.len() - n).is_multiple_of(3) {
            s.push(',');
        }
        s.push(c);
    }
    format!("${s}.{:02}", cents % 100)
}

/// "320.60", or four decimals where the price has them.
fn price_words(units: i64) -> String {
    if units % 100 == 0 {
        format!("{}.{:02}", units / 10_000, (units % 10_000) / 100)
    } else {
        format!("{}.{:04}", units / 10_000, units % 10_000)
    }
}

fn shares_words(n: i64) -> String {
    if n == 1 {
        "1 share".into()
    } else {
        format!("{n} shares")
    }
}

/// The price a ticket's dollars become shares at, in words and
/// ten-thousandths: the limit itself, exact; for a market-on-open order the
/// ask of IBKR's quote for a buy and the bid for a sale, an estimate.
fn sizing_price(
    side: Side,
    limit: Option<f64>,
    quote: Option<&Result<::broker::Quote, String>>,
    read_at: &str,
) -> Result<(i64, String, bool), String> {
    if let Some(p) = limit {
        let units = ((p * 100.0).round() as i64) * 100;
        if units <= 0 {
            return Err(
                "A limit under 0.01 is 0.00 in whole cents, so dollars are not turned into shares: a limit price is at least 0.01.".into(),
            );
        }
        return Ok((units, format!("LIMIT {}", price_words(units)), false));
    }
    let (word, pick): (&str, fn(&::broker::Quote) -> Option<f64>) = match side {
        Side::Buy => ("ask", |q| q.ask),
        Side::Sell => ("bid", |q| q.bid),
    };
    let q = match quote {
        Some(Ok(q)) => q,
        Some(Err(e)) => {
            return Err(format!(
                "IBKR's quote could not be read ({e}), so dollars are not turned into shares for a market order. Type a share count, or pick a limit and its price."
            ));
        }
        None => {
            return Err("No quote was read, so dollars are not turned into shares for a market order. Type a share count, or pick a limit and its price.".into());
        }
    };
    match pick(q).and_then(price_units) {
        Some(units) => Ok((
            units,
            format!(
                "the {word} of {} (IBKR, {}, read {})",
                price_words(units),
                ownorders::quote_kind(q.data_type.as_deref()),
                ownorders::ny_seconds(read_at)
            ),
            true,
        )),
        None => Err(format!(
            "IBKR's quote has no {word} now, so dollars are not turned into shares for a market order (a {} by dollars is worked out at the {word}). Type a share count, or pick a limit and its price.",
            if side == Side::Buy { "buy" } else { "sale" }
        )),
    }
}

/// " (you asked for $500.00)" in a log line, when dollars were checked.
fn asked_words(cents: Option<i64>) -> String {
    match cents {
        Some(c) => format!(" (you asked for {})", money_words(c)),
        None => String::new(),
    }
}

/// How long a passed preview lets the same ticket be sent.
const PREVIEW_FOR: Duration = Duration::from_secs(600);

/// What a preview is of: the ticket's own fields (not Go ahead).
/// What a passed preview was for, mode included: a paper preview never
/// lets a live ticket be sent, nor the other way round.
/// A Send goes only in the mode its Preview ran in, named by the page.
fn mode_as_previewed(b: &TicketBody, now: Mode) -> Result<(), ApiError> {
    match b.expected_mode.as_deref() {
        Some(m) if m == now.as_str() => Ok(()),
        Some("paper" | "live") => Err(ApiError::bad(format!(
            "The mode is now {}: preview again.",
            now.as_str().to_ascii_uppercase()
        ))),
        _ => Err(ApiError::bad(
            "This Send did not say the mode its Preview ran in: nothing is sent; preview again.",
        )),
    }
}

fn preview_key(b: &TicketBody, mode: Mode) -> String {
    format!(
        "{mode}|{}|{}|{}|{}|{:?}|{}",
        b.symbol.trim().to_ascii_uppercase(),
        b.side.to_ascii_uppercase(),
        b.shares,
        b.order_type,
        b.limit_price.map(|p| (p * 100.0).round() as i64),
        b.session.as_deref().unwrap_or("regular")
    )
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    /// The intent for Jeszie's own book. Always `me`.
    async fn ticket_intent(&self, b: &TicketBody) -> Result<(Intent, String), ApiError> {
        self.ticket_intent_q(b).await.map(|(i, src, _)| (i, src))
    }

    /// The intent, and for a market-on-open order the quote it was priced
    /// from with when it was read.
    #[allow(clippy::type_complexity)]
    async fn ticket_intent_q(
        &self,
        b: &TicketBody,
    ) -> Result<
        (
            Intent,
            String,
            Option<(Result<::broker::Quote, String>, String)>,
        ),
        ApiError,
    > {
        let sym = b.symbol.trim().to_ascii_uppercase();
        if !symbol_ok(&sym) {
            return Err(ApiError::bad("not a symbol"));
        }
        let side = Side::parse(&b.side.to_ascii_uppercase())
            .ok_or_else(|| ApiError::bad("side is BUY or SELL"))?;
        if b.shares == 0 || b.shares > 100_000 {
            return Err(ApiError::bad("shares: a whole number from 1 to 100,000"));
        }
        let mut quote = None;
        let session = match b.session.as_deref().unwrap_or("regular") {
            "regular" => engine::sessions::Session::Regular,
            "extended" => engine::sessions::Session::Extended,
            "overnight" => {
                return Err(ApiError::bad(
                    "IBKR's ticket has no overnight session: IBKR closed its OVERNIGHT venue on Dec 6, 2026; use Regular or Extended",
                ));
            }
            _ => return Err(ApiError::bad("session is regular or extended")),
        };
        if session != engine::sessions::Session::Regular && b.order_type != "limit" {
            return Err(ApiError::bad(
                "outside the regular session an order is a limit, for the day",
            ));
        }
        let (kind, est, src) = match b.order_type.as_str() {
            "limit" => {
                let p = b
                    .limit_price
                    .filter(|p| p.is_finite() && *p > 0.0 && *p < 1_000_000.0)
                    .ok_or_else(|| ApiError::bad("a limit order needs a limit price above zero"))?;
                let p = (p * 100.0).round() / 100.0;
                let kind = if session == engine::sessions::Session::Extended {
                    OrderKind::ExtendedLimit(p)
                } else {
                    OrderKind::Limit(p)
                };
                (kind, p, "your limit price".to_string())
            }
            "moo" => {
                if b.limit_price.is_some() {
                    return Err(ApiError::bad("a market-on-open order has no limit price"));
                }
                let q = self.read("quote", self.host.engine.quote(&sym)).await;
                let at = chrono::Utc::now().to_rfc3339();
                let price = q.as_ref().ok().and_then(|q| q.last.or(q.close));
                let (p, src) = match price {
                    Some(p) => (
                        p,
                        format!(
                            "IBKR quote at {at} ({})",
                            q.as_ref()
                                .ok()
                                .and_then(|q| q.data_type.clone())
                                .unwrap_or_default()
                        ),
                    ),
                    None => {
                        let last = self.store().bars(&sym)?.last().cloned();
                        match last {
                            Some(b) => (
                                b.close,
                                format!("table bars, row symbol={sym} date={}", b.date),
                            ),
                            None => {
                                return Err(ApiError::bad(format!(
                                    "no price for {sym} to run the checks on (no quote); use a limit order"
                                )));
                            }
                        }
                    }
                };
                quote = Some((q, at));
                (OrderKind::MarketOnOpen, p, src)
            }
            _ => {
                return Err(ApiError::bad(
                    "order type is moo (market on open) or limit; others are coming",
                ));
            }
        };
        let version = self.system()?.version_of("me")?;
        Ok((
            Intent {
                strategy: "me".into(),
                version,
                symbol: sym,
                side,
                shares: b.shares,
                kind,
                est_price: est,
                stop: None,
                sleeve: false,
                slot: None,
            },
            src,
            quote,
        ))
    }

    /// Dollars typed on the ticket, worked out again here from the limit or
    /// from this Preview's own quote: Err (nothing previewed) when the
    /// shares differ from the page's, when they come to no whole share, or
    /// when a sale would be more than the book holds free. Ok: the
    /// Preview's line, both ways in full.
    fn ticket_sized(
        &self,
        b: &TicketBody,
        typed: &str,
        i: &Intent,
        quote: Option<&(Result<::broker::Quote, String>, String)>,
        mode: Mode,
    ) -> Result<Value, ApiError> {
        let cents = dollars_cents(typed).map_err(ApiError::bad)?;
        let limit = match i.kind {
            OrderKind::Limit(p) | OrderKind::ExtendedLimit(p) => Some(p),
            _ => None,
        };
        let (units, at, estimate) = sizing_price(
            i.side,
            limit,
            quote.map(|q| &q.0),
            quote.map_or("", |q| q.1.as_str()),
        )
        .map_err(ApiError::bad)?;
        let n = shares_for(cents, units);
        let asked = money_words(cents);
        let about = if estimate { "about " } else { "" };
        if n == 0 {
            let (verb, one) = match i.side {
                Side::Buy => ("buys", "costs"),
                Side::Sell => ("sells", "brings"),
            };
            return Err(ApiError::bad(format!(
                "{asked} {verb} 0 shares of {} at {about}{at}: one share {one} {about}{}. Nothing to preview.",
                i.symbol,
                money_words((units + 50) / 100)
            )));
        }
        if i.side == Side::Sell {
            let s = self.store();
            let held = s.position("me", mode, &i.symbol)?;
            let selling = s.working_sell_shares("me", mode, &i.symbol)?;
            let free = (held - selling + 1e-9).floor().max(0.0) as i64;
            if n > free {
                return Err(ApiError::bad(format!(
                    "{asked} of {} at {about}{at} is {}; your book holds {} free to sell ({} held, {} in working sales). A sale is never more than the book holds: type at most {free}.",
                    i.symbol,
                    shares_words(n),
                    shares_words(free),
                    held,
                    selling
                )));
            }
        }
        let page = i64::from(b.shares);
        if n != page {
            // The page works the shares out again from the quote this
            // Preview read, so its next Preview agrees.
            if estimate && let Some((q @ Ok(_), at)) = quote {
                self.keep_quote(&i.symbol, q, at);
            }
            let moved = if n < page {
                format!("{} now cost more than {asked}", shares_words(page))
            } else {
                format!("{asked} now comes to {}", shares_words(n))
            };
            return Err(ApiError::bad(format!(
                "The price moved: {moved} (at {about}{at}). Preview again."
            )));
        }
        let cost = (n * units + 50) / 100;
        let left = cents - cost;
        let words = format!(
            "{} {} of {} (you asked for {asked}) at {about}{at} = {about}{}; {about}{} of your {asked} {}.{}",
            i.side,
            shares_words(n),
            i.symbol,
            money_words(cost),
            money_words(left),
            if i.side == Side::Buy {
                "is not used"
            } else {
                "is not reached"
            },
            if estimate {
                " The fill may differ: a market-on-open order fills at the opening price."
            } else {
                ""
            }
        );
        Ok(json!({
            "typed": format!("{}.{:02}", cents / 100, cents % 100),
            "shares": n, "price": units as f64 / 10_000.0, "estimate": estimate,
            "cost": cost as f64 / 100.0, "left": left as f64 / 100.0,
            "words": words,
            "src": if estimate {
                "the ask (a buy) or the bid (a sale) of this Preview's IBKR quote; whole shares, rounded down"
            } else {
                "your limit price; whole shares, rounded down"
            },
        }))
    }

    /// The book's cash and shares, and whether this order only reduces or
    /// closes a position (nothing stops that).
    fn ticket_book(&self, i: &Intent, mode: Mode) -> Result<Value, ApiError> {
        let s = self.store();
        let held = s.position("me", mode, &i.symbol)?;
        let selling = s.working_sell_shares("me", mode, &i.symbol)?;
        let book = s.book("me", mode)?;
        let reduces = i.side == Side::Sell && (i.shares as f64) <= held - selling;
        Ok(json!({
            "cash": book.as_ref().map(|b| b.cash),
            "held": held,
            "reduces": reduces,
            "closes": reduces && (i.shares as f64 - (held - selling)).abs() < 1e-9,
            "src": format!("table books, row strategy=me mode={mode}; table positions, row strategy=me symbol={}", i.symbol),
        }))
    }
}

/// The ticket's side: the paper engine and the screen's `me` key, or, when
/// Jeszie set the me book live, the live engine and its `me` key. Err with
/// an answer for the page when the live Gateway is not logged in yet (it is
/// asked for, for the live ticket).
#[allow(clippy::type_complexity)]
fn ticket_side<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
) -> Result<Result<(Mode, Option<(Arc<Host<P, M>>, Arc<BookKey>)>), Value>, ApiError> {
    let mode = app.host.engine.strategy_mode("me")?;
    if mode == Mode::Paper {
        return Ok(Ok((Mode::Paper, None)));
    }
    *app.live.wanted_until.lock().expect("live") = Some(chrono::Utc::now() + live::TICKET_HOLD);
    app.live
        .release
        .store(false, std::sync::atomic::Ordering::SeqCst);
    engine::live_gateway::clear_released(&app.root);
    match app.live.host() {
        Some(x) => {
            // Limits as they are now (live autonomy is read fresh anyway).
            let _ = x.0.engine.reload(&app.host.engine.settings_now());
            Ok(Ok((Mode::Live, Some(x))))
        }
        None => Ok(Err(json!({
            "passed": false, "sent": false, "reason": "live_gateway_starting",
            "detail": "your book is live: the live Gateway is starting for the ticket (it holds your IBKR login until you release it or 30 minutes after your last use; approve on your phone if IBKR asks). Try again in a minute.",
        }))),
    }
}

fn previewed_json(p: &Previewed, i: &Intent, price_src: &str, book: Value) -> Value {
    match p {
        Previewed::Passed {
            order_ref,
            preview,
            est_cost,
            notices,
        } => json!({
            "passed": true, "order_ref": order_ref,
            "value": i.value(), "est_price": i.est_price, "price_src": price_src,
            "est_cost": est_cost,
            "est_cost_src": "station_core::CostModel::ibkr_pro() in crates/core/src/costs.rs (slippage 0.03% of value plus $0.005 a share, min $1.00, max 1%: CLAUDE.md's cost)",
            "broker": {
                "status": preview.status, "commission": preview.commission,
                "initial_margin_change": preview.initial_margin_change,
                "warning": preview.warning, "notices": preview.notices,
                "src": "IBKR what-if preview (nothing placed)",
            },
            "notices": notices, "book": book,
        }),
        Previewed::Refused { reason, detail } => json!({
            "passed": false, "reason": reason.as_str(), "detail": detail,
            "value": i.value(), "est_price": i.est_price, "price_src": price_src, "book": book,
        }),
    }
}

async fn ticket_preview<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Result<Json<TicketBody>, axum::extract::rejection::JsonRejection>,
) -> Answer {
    app.require(&headers)?;
    // Only these fields: a ticket cannot name a book (it is always `me`).
    let Json(b) =
        body.map_err(|e| ApiError::bad(format!("not an order ticket: {}", e.body_text())))?;
    let (mode, live) = match ticket_side(&app)? {
        Ok(x) => x,
        Err(v) => return Ok(Json(v)),
    };
    if live.is_none() {
        app.me_read_back().await;
    }
    let (i, src, quote) = app.ticket_intent_q(&b).await?;
    // Dollars typed: worked out again here before anything is asked of the
    // engine; the order itself is in shares.
    let cents = b.dollars.as_deref().and_then(|d| dollars_cents(d).ok());
    let sized = match &b.dollars {
        Some(d) => match app.ticket_sized(&b, d, &i, quote.as_ref(), mode) {
            Ok(v) => Some(v),
            Err(e) => {
                app.log(
                    "/api/ticket/preview",
                    peer,
                    &format!(
                        "{} {} {}{}: refused: {}",
                        i.side,
                        i.shares,
                        i.symbol,
                        asked_words(cents),
                        e.1
                    ),
                );
                return Err(e);
            }
        },
        None => None,
    };
    // Read before the engine's Preview: an order that turns unclear after
    // this was not shown, and a Send anyway does not count for it.
    let unclear = match &live {
        Some((h, _)) => h.engine.own_unclear_refs(&i.symbol, i.side)?,
        None => app.host.engine.own_unclear_refs(&i.symbol, i.side)?,
    };
    let p = match &live {
        Some((h, k)) => h.engine.preview_own(k, &i).await?,
        None => app.host.engine.preview_own(&app.me, &i).await?,
    };
    if matches!(p, Previewed::Passed { .. }) {
        let at = Instant::now();
        let key = preview_key(&b, mode);
        let mut pv = app.previews.lock().expect("previews");
        pv.retain(|_, t| t.elapsed() < PREVIEW_FOR);
        pv.insert(key.clone(), at);
        let mut shown = app.ticket_shown.lock().expect("ticket shown");
        shown.retain(|_, (t, _, _)| t.elapsed() < PREVIEW_FOR);
        shown.insert(key, (at, unclear.clone(), cents));
    }
    app.log(
        "/api/ticket/preview",
        peer,
        &format!(
            "{} {} {}{}: {}",
            i.side,
            i.shares,
            i.symbol,
            asked_words(cents),
            if matches!(p, Previewed::Passed { .. }) {
                "passed"
            } else {
                "refused"
            }
        ),
    );
    let mut v = previewed_json(&p, &i, &src, app.ticket_book(&i, mode)?);
    v["mode"] = json!(mode.as_str());
    // An earlier order of this symbol and side with no clear answer: Send
    // needs Jeszie's own tick.
    v["need_unclear_ok"] = json!(!unclear.is_empty());
    if let Some(s) = sized {
        v["dollars"] = s;
    }
    Ok(Json(v))
}

async fn ticket_send<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Result<Json<TicketBody>, axum::extract::rejection::JsonRejection>,
) -> Answer {
    app.require(&headers)?;
    // Only these fields: a ticket cannot name a book (it is always `me`).
    let Json(b) =
        body.map_err(|e| ApiError::bad(format!("not an order ticket: {}", e.body_text())))?;
    let now = app.host.engine.strategy_mode("me")?;
    mode_as_previewed(&b, now)?;
    // The server, not only the page, wants a preview of this same ticket
    // first.
    let (mode, live) = match ticket_side(&app)? {
        Ok(x) => x,
        Err(v) => return Ok(Json(v)),
    };
    mode_as_previewed(&b, mode)?;
    let fresh = app
        .previews
        .lock()
        .expect("previews")
        .get(&preview_key(&b, mode))
        .is_some_and(|t| t.elapsed() < PREVIEW_FOR);
    if !fresh {
        return Err(ApiError::bad(
            "preview this ticket first (Preview runs every check and IBKR's what-if); then send",
        ));
    }
    if live.is_none() {
        app.me_read_back().await;
    }
    let (i, _src) = app.ticket_intent(&b).await?;
    let book = app.ticket_book(&i, mode)?;
    let reduces = book["reduces"].as_bool().unwrap_or(false);
    // An excluded ticker: a notice, and Jeszie may go ahead (one allowance).
    let excluded = app
        .host
        .engine
        .exclusions()
        .ok()
        .and_then(|(x, _)| x.blocking(&i.symbol).map(|it| it.name.clone()));
    let allowed = app
        .store()
        .open_allowance("me", mode, &i.symbol, app.host.engine.now())?
        .is_some();
    if excluded.is_some() && !reduces && !allowed && !b.go_ahead {
        return Ok(Json(json!({
            "sent": false, "need_go_ahead": true,
            "detail": format!("{} is on your exclusion list \"{}\". Press Go ahead to trade it once.", i.symbol, excluded.unwrap_or_default()),
        })));
    }
    let (unclear, words) = match &live {
        Some((h, _)) => (
            h.engine.own_unclear_refs(&i.symbol, i.side)?,
            h.engine.own_unclear(&i.symbol, i.side)?,
        ),
        None => (
            app.host.engine.own_unclear_refs(&i.symbol, i.side)?,
            app.host.engine.own_unclear(&i.symbol, i.side)?,
        ),
    };
    let key = preview_key(&b, mode);
    // What this Preview showed: the tick is the server's to judge, and the
    // dollars it checked are the ones logged.
    let (shown, cents) = {
        let pv = app.previews.lock().expect("previews");
        let sh = app.ticket_shown.lock().expect("ticket shown");
        match (pv.get(&key), sh.get(&key)) {
            (Some(t), Some((at, l, c))) if t == at => (l.clone(), *c),
            _ => (vec![], None),
        }
    };
    let seen = !shown.is_empty() && unclear.iter().all(|r| shown.contains(r));
    let words = words.unwrap_or_default();
    if !seen && (b.unclear_ok || !unclear.is_empty()) {
        // A tick the Preview did not draw, or an order turned unclear since
        // it: this Preview is spent, nothing is sent.
        app.previews.lock().expect("previews").remove(&key);
        let detail = if unclear.is_empty() {
            "Preview again: \"Send anyway\" came with this Send, but no earlier order of yours is unclear and this Preview showed none.".to_string()
        } else {
            format!("{} {words}", engine::UNSEEN)
        };
        app.log(
            "/api/ticket/send",
            peer,
            &format!(
                "{} {} {}{}: refused: working_order ({})",
                i.side,
                i.shares,
                i.symbol,
                asked_words(cents),
                if b.unclear_ok {
                    "a tick this Preview did not draw"
                } else {
                    "an order turned unclear after the Preview"
                }
            ),
        );
        return Ok(Json(json!({
            "sent": false, "reason": "working_order", "detail": detail.trim_end(),
        })));
    }
    if !unclear.is_empty() && !b.unclear_ok {
        return Ok(Json(json!({
            "sent": false, "need_unclear_ok": true,
            "detail": format!("{words} Tick \"Send anyway\" on the Preview to go on."),
        })));
    }
    // The Preview is spent here, taken under one lock: of two Sends with one
    // Preview (two windows, a double tap) only one goes on.
    let taken = app
        .previews
        .lock()
        .expect("previews")
        .remove(&key)
        .is_some_and(|t| t.elapsed() < PREVIEW_FOR);
    if !taken {
        return Err(ApiError::bad(
            "preview this ticket first (Preview runs every check and IBKR's what-if); then send",
        ));
    }
    // The rest runs on its own task: a phone that drops the connection
    // cannot leave the allowance, the order row or the log half done.
    let go_ahead = excluded.is_some() && !reduces && !allowed;
    let unclear_ok = if b.unclear_ok {
        engine::OwnTick::Shown(shown)
    } else {
        engine::OwnTick::No
    };
    let asked = asked_words(cents);
    let app2 = app.clone();
    let side = live.clone();
    let task = tokio::spawn(async move {
        let app = app2;
        // The engine of the me book's mode, with its own key.
        let (h, k) = match side {
            Some((h, k)) => (h, Some(k)),
            None => (app.host.clone(), None),
        };
        let key: &BookKey = k.as_deref().unwrap_or(&app.me);
        let mut given = None;
        if go_ahead {
            // Only once the engine's checks pass, so a refused order leaves no
            // allowance behind.
            if let Previewed::Refused { reason, detail } = h.engine.preview_own(key, &i).await? {
                return Ok::<Value, anyhow::Error>(
                    json!({"sent": false, "reason": reason.as_str(), "detail": detail}),
                );
            }
            let (id, _, _) =
                h.engine
                    .add_allowance("me", &i.symbol, "Go ahead on the order ticket", BY)?;
            given = Some(id);
        }
        let out = match h.engine.submit_own(key, &i, unclear_ok).await {
            Ok(o) => o,
            Err(e) => {
                // A send that failed with an error (a store error, say)
                // takes its Go ahead back too.
                if let Some(id) = given {
                    let _ = h.engine.revoke_allowance(
                        id,
                        &format!("allowance id {id} taken back: the send it was for failed"),
                        BY,
                    );
                }
                return Err(e);
            }
        };
        // A send the engine refused takes its Go ahead back: the next order
        // in that ticker asks again.
        if let (Some(id), Outcome::Skipped { reason, .. }) = (given, &out) {
            let _ = h.engine.revoke_allowance(
                id,
                &format!(
                    "allowance id {id} taken back: the send it was for was refused ({})",
                    reason.as_str()
                ),
                BY,
            );
        }
        let v = match &out {
            Outcome::Sent {
                order_ref,
                broker_order_id,
                status,
            } => json!({
                "sent": true, "order_ref": order_ref, "broker_order_id": broker_order_id, "status": status,
                "src": format!("table orders, row order_ref={order_ref} mode={}", mode),
            }),
            Outcome::Skipped {
                order_ref,
                reason,
                detail,
                ..
            } => json!({
                "sent": false, "order_ref": order_ref, "reason": reason.as_str(), "detail": detail,
                "src": format!("table skips, rows order_ref={order_ref}"),
            }),
            Outcome::Unknown { order_ref, detail } => json!({
                "sent": true, "unknown": true, "order_ref": order_ref, "detail": detail,
                "src": format!("table orders, row order_ref={order_ref} mode={}", mode),
            }),
        };
        app.log(
            "/api/ticket/send",
            peer,
            &format!(
                "{} {} {}{}: {}",
                i.side,
                i.shares,
                i.symbol,
                asked,
                match &out {
                    Outcome::Sent {
                        order_ref, status, ..
                    } => format!("sent {order_ref} ({status})"),
                    Outcome::Skipped {
                        order_ref, reason, ..
                    } => format!("refused {order_ref}: {}", reason.as_str()),
                    Outcome::Unknown { order_ref, .. } =>
                        format!("sent {order_ref}, answer unknown"),
                }
            ),
        );
        Ok(v)
    });
    let v = task
        .await
        .map_err(|_| ApiError::bad("the send did not finish"))??;
    Ok(Json(v))
}

// ---------------------------------------------------------------- strategies

async fn strategies<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    app.strategies_json()
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    pub(crate) fn strategies_json(&self) -> Answer {
        let app = self;
        let system = app.system()?;
        // A file that does not read is why the bots are refused, said below.
        let pins = host::tested_versions(&app.root).unwrap_or_default();
        let now: BTreeMap<String, String> = station_core::Settings::load(&app.root)
            .and_then(|s| host::bot1_strategies(&s))
            .map(|v| {
                v.iter()
                    .map(|s| (s.name().to_string(), s.version().to_string()))
                    .collect()
            })
            .unwrap_or_default();
        let refused = app.host.refused();
        let mode = app.mode;
        let rows = app.store().limit_settings()?;
        let row_src = |key: &str| {
            rows.iter()
                .find(|r| r.0 == key)
                .map(|r| {
                    format!(
                        "table limit_settings, row key={key} (set by {} at {})",
                        r.2, r.3
                    )
                })
                .unwrap_or_else(|| {
                    "no row: alerts (a strategy with no autonomy line sends nothing)".into()
                })
        };
        let mut out = vec![];
        for s in app.host.strategies() {
            let name = s.name();
            let a = system.autonomy.get(name);
            out.push(json!({
            "name": name,
            "running_version": s.version(),
            "running_src": "the rules the service loaded at its start",
            "config_version": now.get(name),
            "config_src": "config/system.yaml's rules as the service would load them now (the id the version pin checks)",
            "tested_version": pins.get(name),
            "tested_src": "config/tested.yaml",
            "trading": !refused.contains_key(name),
            "refused": refused.get(name),
            "mode": mode.as_str(),
            "autonomy": {"paper": a.map(|a| a.paper.as_str()), "live": a.map(|a| a.live.as_str())},
            "autonomy_src": row_src(&format!("autonomy_paper.{name}")),
            "autonomy_live_src": format!("table strategy_modes, row strategy={name} (no row: alerts); set on Limits, alerts when it goes live"),
            "tickers": s.tickers(),
            "sleeves": s.sleeve_names(),
            "settings": system.strategy_settings(name).ok(),
            "drift_points": (strategies::account::DRIFT_POINTS * 100.0 * 1e6).round() / 1e6,
            "drift_src": "crates/strategies/src/account.rs, DRIFT_POINTS (as points of the book's weight)",
        }));
        }
        for (name, words) in [
            (
                "claude",
                "Claude's own trades: not trading yet (build step 6). Its book is cash only.",
            ),
            ("me", "Your own trades from the order ticket. No rules."),
        ] {
            let a = system.autonomy.get(name);
            out.push(json!({
            "name": name, "about": words, "mode": mode.as_str(),
            "config_version": system.version_of(name).ok(),
            "autonomy": {"paper": a.map(|a| a.paper.as_str()), "live": a.map(|a| a.live.as_str())},
            "autonomy_src": row_src(&format!("autonomy_paper.{name}")),
            "autonomy_live_src": format!("table strategy_modes, row strategy={name} (no row: alerts); set on Limits, alerts when it goes live"),
            "settings": system.strategy_settings(name).ok(),
        }));
        }
        Ok(Json(
            json!({"strategies": out, "claude_money": system.claude_money}),
        ))
    }
}

async fn limits_get<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    app.limits_get_json()
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    pub(crate) fn limits_get_json(&self) -> Answer {
        let app = self;
        let system = app.system()?;
        let rows = app.store().limit_settings()?;
        let src = |key: String| {
            rows.iter()
                .find(|r| r.0 == key)
                .map(|r| {
                    format!(
                        "table limit_settings, row key={key} (set by {} at {})",
                        r.2, r.3
                    )
                })
                .unwrap_or_else(|| format!("table limit_settings, no row {key}"))
        };
        let books: Vec<Value> = BOOKS
        .iter()
        .map(|s| {
            let l = system.limits.get(*s);
            let a = system.autonomy.get(*s);
            json!({
                "strategy": s,
                "per_order": l.map(|l| l.per_order), "per_day": l.map(|l| l.per_day),
                "limits_src": src(format!("limits.{s}")),
                "paper": a.map(|a| a.paper.as_str()), "live": a.map(|a| a.live.as_str()),
                "autonomy_src": src(format!("autonomy_paper.{s}")),
                "live_src": format!("table strategy_modes, row strategy={s} (no row: alerts)"),
                "live_mode": app.host.engine.strategy_mode(s).map(|m| m.as_str()).unwrap_or("paper"),
                "live_money": app.store().book(s, Mode::Live).ok().flatten().map(|b| b.money),
                "live_money_src": format!("table books, row strategy={s} mode=live"),
                "live_borrow": borrow_words(&system, s, app.store().book(s, Mode::Live).ok().flatten().map(|b| b.money)),
            })
        })
        .collect();
        let me = app.store().book("me", app.mode)?;
        let exclusions = app.host.engine.exclusions();
        let m = app.mode.as_str();
        let file_notes = SystemSettings::read(&app.root)
            .map(|f| app.host.engine.file_differences(&f))
            .unwrap_or_default();
        Ok(Json(json!({
            "mode": m,
            "books": books,
            "approve_ready": false,
            "approve_words": "Approve is not ready: nothing reads a Telegram YES yet. It cannot be picked.",
            "settings_src": "table limit_settings: the one place limits and paper autonomy are kept; config/system.yaml's lines only seed a strategy's first row",
            "file_notes": file_notes,
            "me_money": me.as_ref().map(|b| b.money),
            "me_money_src": format!("table books, row strategy=me mode={m}"),
            "exclusions": exclusions.as_ref().map(|x| x.0.items.clone()).ok(),
            "exclusions_note": exclusions.as_ref().ok().and_then(|x| x.1.clone()),
            "exclusions_problem": exclusions.as_ref().err().map(|e| format!("{e}")),
            "exclusions_src": "config/exclusions.yaml",
            "allowances": app.store().query_json(
                "SELECT id, strategy, symbol, created_at, expires_at, used_ref, used_at, revoked_at,              CASE WHEN used_at IS NOT NULL THEN 'used' WHEN revoked_at IS NOT NULL THEN 'taken back'                   WHEN expires_at IS NOT NULL AND expires_at <= ?2 THEN 'ended' ELSE 'open' END AS state              FROM allowances WHERE mode = ?1 ORDER BY id DESC LIMIT 50", &[&m, &store::stamp(app.host.engine.now())])?,
            "changes": app.store().query_json(
                "SELECT id, what, before, after, by, created_at FROM changes ORDER BY id DESC LIMIT 50", &[])?,
        })))
    }
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
struct LimitsBody {
    #[serde(default)]
    limits: BTreeMap<String, Limits>,
    #[serde(default)]
    autonomy_paper: BTreeMap<String, Autonomy>,
    #[serde(default)]
    me_money: Option<f64>,
}

const MAX_DOLLARS: f64 = 1_000_000.0;

fn limits_problems(b: &LimitsBody) -> Vec<String> {
    let mut out = vec![];
    for (s, l) in &b.limits {
        if !BOOKS.contains(&s.as_str()) {
            out.push(format!("{s} is not a book the screen sets"));
            continue;
        }
        for (what, v) in [("per-order", l.per_order), ("per-day", l.per_day)] {
            if !v.is_finite() || v <= 0.0 || v > MAX_DOLLARS {
                out.push(format!(
                    "{s}: the {what} limit must be above $0 and at most $1,000,000"
                ));
            }
        }
        if l.per_order > l.per_day {
            out.push(format!(
                "{s}: the per-order limit is over the per-day limit"
            ));
        }
    }
    for (s, a) in &b.autonomy_paper {
        if !BOOKS.contains(&s.as_str()) {
            out.push(format!("{s} is not a book the screen sets"));
        }
        if *a == Autonomy::Approve {
            out.push(format!(
                "{s}: approve cannot be picked yet (nothing reads a Telegram YES until the live Gateway step)"
            ));
        }
    }
    if let Some(m) = b.me_money
        && (!m.is_finite() || m <= 0.0 || m > MAX_DOLLARS)
    {
        out.push("the me book's money must be above $0 and at most $1,000,000".into());
    }
    out
}

fn write_checked(path: &Path, text: &str, check: impl Fn(&str) -> Result<()>) -> Result<()> {
    check(text).map_err(|e| e.context("not saved: the program could not read it back"))?;
    let tmp = path.with_extension("yaml.tmp-station");
    let written = (|| -> Result<()> {
        use std::io::Write;
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.context("not saved: the new file could not be written (is the disk full?); the old one is unchanged"));
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
}

async fn limits_post<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Result<Json<LimitsBody>, axum::extract::rejection::JsonRejection>,
) -> Answer {
    app.require(&headers)?;
    let Json(b) = body.map_err(|e| {
        app.log("/api/limits", peer, "refused: not a Limits change");
        ApiError::bad(format!("not a Limits change: {}", e.body_text()))
    })?;
    let problems = limits_problems(&b);
    if !problems.is_empty() {
        app.log("/api/limits", peer, "refused: did not validate");
        return Err(ApiError::bad(problems.join("; ")));
    }
    let mut changed = app
        .host
        .engine
        .change_limits(&b.limits, &b.autonomy_paper, BY)
        .map_err(|e| {
            eprintln!("screen: refused: {e:#}");
            ApiError::bad(e.to_string())
        })?;
    if let Some((h, _)) = app.live.host() {
        let _ = h.engine.reload(&app.host.engine.settings_now());
    }
    if let Some(m) = b.me_money {
        let book = app.store().book("me", app.mode)?;
        match book {
            Some(bk) if (bk.money - m).abs() > 1e-9 => {
                let (old, new) = app
                    .host
                    .engine
                    .set_book_money(&app.me, m, BY)
                    .map_err(|e| {
                        eprintln!("screen: refused: {e:#}");
                        ApiError::bad(e.to_string())
                    })?;
                changed.push(format!(
                    "me {} money ${new:.2} (cash moved by ${:.2})",
                    app.mode,
                    new - old
                ));
            }
            Some(_) => {}
            None => return Err(ApiError::bad("the me book does not exist yet")),
        }
    }
    app.log(
        "/api/limits",
        peer,
        &format!(
            "saved: {}",
            if changed.is_empty() {
                "no change".to_string()
            } else {
                changed.join("; ")
            }
        ),
    );
    Ok(Json(json!({"saved": true, "changed": changed})))
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
struct ExclusionsBody {
    items: Vec<ExclusionItem>,
}

fn exclusions_problems(items: &[ExclusionItem]) -> Vec<String> {
    let mut out = vec![];
    if items.len() > 200 {
        out.push("at most 200 items".into());
    }
    for (n, i) in items.iter().enumerate() {
        let name = i.name.trim();
        if name.is_empty() || name.len() > 80 || name.chars().any(|c| c.is_control() || c == '"') {
            out.push(format!(
                "item {}: a name of 1 to 80 characters, no quotes",
                n + 1
            ));
        }
        if i.tickers.is_empty() || i.tickers.len() > 500 {
            out.push(format!("item {}: 1 to 500 tickers", n + 1));
        }
        for t in &i.tickers {
            if !symbol_ok(t.trim()) {
                out.push(format!(
                    "item {}: \"{}\" is not a ticker",
                    n + 1,
                    t.chars().take(20).collect::<String>()
                ));
            }
        }
    }
    out
}

async fn exclusions_post<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Result<Json<ExclusionsBody>, axum::extract::rejection::JsonRejection>,
) -> Answer {
    app.require(&headers)?;
    let Json(b) =
        body.map_err(|e| ApiError::bad(format!("not an exclusion list: {}", e.body_text())))?;
    let problems = exclusions_problems(&b.items);
    if !problems.is_empty() {
        app.log("/api/exclusions", peer, "refused: did not validate");
        return Err(ApiError::bad(problems.join("; ")));
    }
    let items: Vec<ExclusionItem> = b
        .items
        .into_iter()
        .map(|i| ExclusionItem {
            name: i.name.trim().to_string(),
            tickers: i
                .tickers
                .iter()
                .map(|t| t.trim().to_ascii_uppercase())
                .collect(),
            on: i.on,
        })
        .collect();
    let before = app.host.engine.exclusions().ok().map(|x| x.0);
    let after = Exclusions { items };
    if before.as_ref() == Some(&after) {
        return Ok(Json(json!({"saved": true, "changed": []})));
    }
    let mut text = String::from(
        "# My exclusion checklist. Format: see config/exclusions.example.yaml.\n# Written by the terminal's Limits page.\nitems:\n",
    );
    for i in &after.items {
        text.push_str(&format!(
            "  - name: {}\n    tickers: [{}]\n    \"on\": {}\n",
            serde_json::to_string(&i.name).map_err(anyhow::Error::from)?,
            i.tickers
                .iter()
                .map(|t| format!("\"{t}\""))
                .collect::<Vec<_>>()
                .join(", "),
            i.on
        ));
    }
    let expect = after.clone();
    let show = |x: &Option<Exclusions>| {
        x.as_ref()
            .map(|x| {
                x.items
                    .iter()
                    .map(|i| {
                        format!(
                            "{} [{}] {}",
                            i.name,
                            i.tickers.join(" "),
                            if i.on { "on" } else { "off" }
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("; ")
            })
            .unwrap_or_else(|| "(unreadable)".into())
    };
    let now = show(&Some(after));
    app.change("exclusions", &show(&before), &now)?;
    if let Err(e) = write_checked(&Exclusions::path(&app.root), &text, |t| {
        if Exclusions::parse(t)? != expect {
            anyhow::bail!("it read back different");
        }
        Ok(())
    }) {
        let _ = app.change(
            "exclusions",
            &now,
            &format!("not written: config/exclusions.yaml could not be saved ({e}); the file is as it was"),
        );
        return Err(e.into());
    }
    let _ = app.store().save_last_good("config/exclusions.yaml", &text);
    app.log("/api/exclusions", peer, "saved");
    Ok(Json(json!({"saved": true, "changed": [now]})))
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
struct AllowBody {
    strategy: String,
    symbol: String,
}

async fn allow_post<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Result<Json<AllowBody>, axum::extract::rejection::JsonRejection>,
) -> Answer {
    app.require(&headers)?;
    let Json(b) =
        body.map_err(|e| ApiError::bad(format!("not an allowance: {}", e.body_text())))?;
    let sym = b.symbol.trim().to_ascii_uppercase();
    if !BOOKS.contains(&b.strategy.as_str()) {
        return Err(ApiError::bad(format!(
            "{} is not a book the screen sets",
            b.strategy
        )));
    }
    if !symbol_ok(&sym) {
        return Err(ApiError::bad("not a ticker"));
    }
    let (id, list, ends) = app
        .host
        .engine
        .add_allowance(&b.strategy, &sym, "Allow once on the Limits page", BY)
        .map_err(|e| {
            eprintln!("screen: refused: {e:#}");
            ApiError::bad(e.to_string())
        })?;
    let words = format!(
        "{} may trade {sym} once in {} (on \"{list}\") until {ends} (allowance id {id})",
        b.strategy, app.mode
    );
    app.log("/api/exclusions/allow", peer, &words);
    Ok(Json(
        json!({"saved": true, "id": id, "excluded_now": list, "expires_at": ends, "changed": [words]}),
    ))
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
struct RevokeBody {
    id: i64,
}

async fn allow_revoke<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Result<Json<RevokeBody>, axum::extract::rejection::JsonRejection>,
) -> Answer {
    app.require(&headers)?;
    let Json(b) =
        body.map_err(|e| ApiError::bad(format!("not an allowance id: {}", e.body_text())))?;
    let done = app.host.engine.revoke_allowance(
        b.id,
        &format!("allowance id {} taken back on the Limits page", b.id),
        BY,
    )?;
    if !done {
        return Err(ApiError::bad(format!(
            "allowance id {} is not open (used, taken back or never given)",
            b.id
        )));
    }
    app.log(
        "/api/exclusions/allow/revoke",
        peer,
        &format!("allowance id {} taken back", b.id),
    );
    Ok(Json(json!({"saved": true, "id": b.id})))
}

async fn logs<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    app.logs_json()
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    pub(crate) fn logs_json(&self) -> Answer {
        let app = self;
        let m = app.mode.as_str();
        let s = app.store();
        let tag = |rows: Vec<serde_json::Map<String, Value>>, table: &str| -> Vec<Value> {
            rows.into_iter()
                .map(|r| {
                    let id = r.get("id").cloned().unwrap_or(Value::Null);
                    let mut r = Value::Object(r);
                    r["src"] = format!("table {table}, row id={id}").into();
                    r
                })
                .collect()
        };
        let runs: Vec<Value> = s
        .query_json(
            "SELECT key, value AS done_at, updated_at FROM host_state WHERE strategy = 'host' AND mode = ?1 AND key != 'bars_problem' ORDER BY updated_at DESC LIMIT 100",
            &[&m],
        )?
        .into_iter()
        .map(|r| {
            let k = r.get("key").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let mut r = Value::Object(r);
            r["src"] = format!("table host_state, row strategy=host mode={m} key={k}").into();
            r
        })
        .collect();
        let skips = tag(s.query_json(
        "SELECT id, created_at, strategy, order_ref, symbol, side, shares, reason, detail FROM skips WHERE mode = ?1 ORDER BY id DESC LIMIT 200",
        &[&m],
    )?, "skips");
        let alerts = tag(s.query_json(
        "SELECT id, created_at, strategy, kind, ref, text FROM notes WHERE mode = ?1 AND kind IN ('alert', 'alert_not_sent') ORDER BY id DESC LIMIT 200",
        &[&m],
    )?, "notes");
        let notes = tag(s.query_json(
        "SELECT id, created_at, strategy, kind, ref, text FROM notes WHERE mode = ?1 AND kind NOT IN ('alert', 'alert_not_sent', 'telegram_offset') ORDER BY id DESC LIMIT 200",
        &[&m],
    )?, "notes");
        let changes = tag(s.query_json(
        "SELECT id, created_at, what, before, after, by FROM changes ORDER BY id DESC LIMIT 100",
        &[],
    )?, "changes");
        let dir = app.root.join("logs").join(m).join("host");
        let mut reports = vec![];
        if let Ok(entries) = std::fs::read_dir(&dir) {
            let mut files: Vec<(std::time::SystemTime, PathBuf)> = entries
                .flatten()
                .filter(|e| e.path().extension().is_some_and(|x| x == "txt"))
                .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
                .collect();
            files.sort_by_key(|f| std::cmp::Reverse(f.0));
            for (t, p) in files.into_iter().take(40) {
                let mut text = std::fs::read_to_string(&p).unwrap_or_default();
                if text.len() > 64 * 1024 {
                    text.truncate(64 * 1024);
                }
                let name = p
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default();
                reports.push(json!({
                    "name": name,
                    "modified": chrono::DateTime::<chrono::Utc>::from(t).to_rfc3339(),
                    "text": text,
                    "src": format!("logs/{m}/host/{name}"),
                }));
            }
        }
        Ok(Json(json!({
            "runs": runs, "runs_src": format!("table host_state, rows strategy=host mode={m}"),
            "skips": skips, "alerts": alerts, "notes": notes, "changes": changes, "reports": reports,
        })))
    }
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct FillsQ {
    #[serde(default)]
    mode: Option<String>,
}

fn fill_mode(m: Option<&str>) -> Result<Mode, ApiError> {
    match m.unwrap_or("paper") {
        "paper" => Ok(Mode::Paper),
        "live" => Ok(Mode::Live),
        _ => Err(ApiError::bad("mode: paper or live")),
    }
}

fn fill_engine<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    mode: Mode,
) -> Result<Arc<engine::Engine<P, M>>, ApiError> {
    match mode {
        Mode::Paper => Ok(app.host.engine.clone()),
        Mode::Live => app.live.host().map(|h| h.0.engine.clone()).ok_or_else(|| {
            ApiError::bad(
                "the live Gateway is not logged in: press LOG IN LIVE (approve on your phone), then book it",
            )
        }),
    }
}

async fn fill_candidates<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<FillsQ>,
) -> Answer {
    app.require(&headers)?;
    let mode = fill_mode(q.mode.as_deref())?;
    let m = mode.as_str();
    let mut rows = vec![];
    for o in app.store().manual_fill_candidates(mode)? {
        let booked: f64 = app
            .store()
            .fills(mode, &o.order_ref)?
            .iter()
            .map(|f| f.shares)
            .sum();
        rows.push(json!({
            "id": o.id, "order_ref": o.order_ref, "strategy": o.strategy, "side": o.side.as_str(),
            "symbol": o.symbol, "shares": o.shares, "status": o.status, "session_day": o.session_day,
            "booked": booked, "limit_price": o.limit_price, "est_price": o.est_price,
            "src": format!("table orders, row id={} (with table fills summed)", o.id),
        }));
    }
    let tag = |rows: Vec<serde_json::Map<String, Value>>, table: &str| -> Vec<Value> {
        rows.into_iter()
            .map(|r| {
                let id = r.get("id").cloned().unwrap_or(Value::Null);
                let mut r = Value::Object(r);
                r["src"] = format!("table {table}, row id={id}").into();
                r
            })
            .collect()
    };
    let halts = tag(app.store().query_json(
        "SELECT id, strategy, reason, detail, since FROM halts WHERE mode = ?1 AND cleared_at IS NULL ORDER BY id",
        &[&m],
    )?, "halts");
    let by_hand = tag(app.store().query_json(
        "SELECT id, strategy, order_ref, exec_id, side, symbol, shares, price, commission, filled_at FROM fills WHERE mode = ?1 AND exec_id LIKE 'manual-%' ORDER BY id DESC LIMIT 20",
        &[&m],
    )?, "fills");
    let taken_back = tag(app.store().query_json(
        "SELECT id, strategy, order_ref, exec_id, side, symbol, shares, price, taken_back_by, why, taken_back_at FROM fills_taken_back WHERE mode = ?1 ORDER BY id DESC LIMIT 20",
        &[&m],
    )?, "fills_taken_back");
    Ok(Json(json!({
        "mode": m,
        "live_logged_in": app.live.host().is_some(),
        "orders": rows, "orders_src": format!("table orders (with table fills summed), mode={m}"),
        "halts": halts, "halts_src": format!("table halts, mode={m}"),
        "by_hand": by_hand, "taken_back": taken_back,
    })))
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
struct ManualFillBody {
    order_ref: String,
    shares: f64,
    price: f64,
    commission: f64,
    filled_at: String,
    #[serde(default)]
    again: bool,
    #[serde(default)]
    statement_ref: Option<String>,
    #[serde(default)]
    mode: Option<String>,
}

fn manual_json(r: &engine::ManualFill) -> Value {
    json!({
        "order_ref": r.order_ref,
        "exec_id": r.exec_id,
        "outcome": format!("{:?}", r.outcome),
        "read_back": r.reconcile.is_some(),
        "mismatches": r.reconcile,
        "books_match": r.reconcile.as_ref().is_some_and(|v| v.is_empty()),
        "halts": r.halts,
        "src": format!("table fills, rows order_ref={}; table halts", r.order_ref),
    })
}

async fn manual_fill<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Result<Json<ManualFillBody>, axum::extract::rejection::JsonRejection>,
) -> Answer {
    app.require(&headers)?;
    let Json(b) = body.map_err(|e| ApiError::bad(format!("not a fill: {}", e.body_text())))?;
    let eng = fill_engine(&app, fill_mode(b.mode.as_deref())?)?;
    let app2 = app.clone();
    let r = tokio::spawn(async move {
        let r = eng
            .book_manual_fill(
                b.order_ref.trim(),
                b.shares,
                b.price,
                b.commission,
                b.filled_at.trim(),
                b.again,
                b.statement_ref.as_deref().filter(|r| !r.trim().is_empty()),
                BY,
            )
            .await;
        app2.log(
            "/api/fills/manual",
            peer,
            &match &r {
                Ok(m) => format!("booked {} ({:?})", m.exec_id, m.outcome),
                Err(e) => format!("refused: {e}"),
            },
        );
        r
    })
    .await
    .map_err(|_| ApiError::bad("the booking did not finish"))?
    .map_err(|e| {
        eprintln!("screen: refused: {e:#}");
        ApiError::bad(e.to_string())
    })?;
    Ok(Json(manual_json(&r)))
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
struct TakeBackBody {
    exec_id: String,
    why: String,
    #[serde(default)]
    mode: Option<String>,
}

async fn take_back<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Result<Json<TakeBackBody>, axum::extract::rejection::JsonRejection>,
) -> Answer {
    app.require(&headers)?;
    let Json(b) = body.map_err(|e| ApiError::bad(format!("not a take-back: {}", e.body_text())))?;
    let why = b.why.trim().to_string();
    if why.is_empty() || why.chars().count() > 200 || why.chars().any(|c| c.is_control()) {
        return Err(ApiError::bad("say why in 1 to 200 characters"));
    }
    let eng = fill_engine(&app, fill_mode(b.mode.as_deref())?)?;
    let app2 = app.clone();
    let r = tokio::spawn(async move {
        let r = eng.take_back_manual_fill(b.exec_id.trim(), &why, BY).await;
        app2.log(
            "/api/fills/manual/take-back",
            peer,
            &match &r {
                Ok(m) => format!("took back {}", m.exec_id),
                Err(e) => format!("refused: {e}"),
            },
        );
        r
    })
    .await
    .map_err(|_| ApiError::bad("the take-back did not finish"))?
    .map_err(|e| {
        eprintln!("screen: refused: {e:#}");
        ApiError::bad(e.to_string())
    })?;
    Ok(Json(manual_json(&r)))
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    fn overlays(&self, sym: &str) -> Result<Vec<Value>, ApiError> {
        let system = self.system()?;
        let Some(b) = system.bot1.as_ref() else {
            return Ok(vec![]);
        };
        let follows: Vec<String> = self
            .host
            .strategies()
            .iter()
            .filter(|s| s.tickers().iter().any(|t| t.eq_ignore_ascii_case(sym)))
            .map(|s| s.name().to_string())
            .collect();
        let traded_as = |t: &str| b.trade_as.get(t).cloned().unwrap_or(t.to_string());
        let mut out = vec![];
        let line = |ticker: &str, days: usize| -> Result<Vec<Value>, ApiError> {
            let bars = self.store().bars(ticker)?;
            let closes: Vec<f64> = bars.iter().map(|x| x.close).collect();
            Ok(strategies::indicators::sma(&closes, days)
                .iter()
                .zip(&bars)
                .filter_map(|(v, x)| v.map(|v| json!({"time": x.date.to_string(), "value": v})))
                .collect())
        };
        let bars_src = |ticker: &str, days: usize| {
            format!(
                "table bars, rows symbol={ticker} (IBKR's adjusted daily bars, as the bots see them), averaged over {days} days by strategies::indicators::sma; the chart's candles are as traded, so the line can sit a little off them"
            )
        };
        if b.core.engine.eq_ignore_ascii_case(sym) && !follows.is_empty() {
            let days = b.core.line_days;
            out.push(json!({
                "name": format!("{} {days}-day average ({}: the core's trend switch)", b.core.engine, follows.join(" and ")),
                "strategy": follows.join(","),
                "kind": "line",
                "points": line(&b.core.engine, days)?,
                "src": bars_src(&b.core.engine, days),
            }));
        }
        for s in b.sleeves.iter().filter(|s| s.enabled) {
            let traded = traded_as(&s.ticker);
            if !(s.ticker.eq_ignore_ascii_case(sym) || traded.eq_ignore_ascii_case(sym)) {
                continue;
            }
            for name in &follows {
                let held = self.store().position(name, self.mode, &traded)?;
                if held <= 0.0 {
                    continue;
                }
                if let Some(days) = s.params.get("exit_above_avg_days").map(|d| *d as usize)
                    && s.ticker.eq_ignore_ascii_case(sym)
                {
                    out.push(json!({
                        "name": format!("{} {days}-day average ({name}'s {}: its exit line)", s.ticker, s.name),
                        "strategy": name, "kind": "line",
                        "points": line(&s.ticker, days)?,
                        "src": bars_src(&s.ticker, days),
                    }));
                }
                for st in self.store().working_stops(name, self.mode, &traded)? {
                    if let Some(p) = st.stop_price {
                        out.push(json!({
                            "name": format!("{name}'s stop on {traded} ({})", s.name),
                            "strategy": name, "kind": "level", "price": p,
                            "src": format!("table orders, row id={} ({}, {})", st.id, st.order_ref, st.status),
                        }));
                    }
                }
            }
        }
        Ok(out)
    }
}

fn mime(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "ico" => "image/x-icon",
        "json" | "webmanifest" => "application/json",
        "wasm" => "application/wasm",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        _ => "application/octet-stream",
    }
}

async fn static_file(req: Request) -> Response {
    let path = req.uri().path().to_string();
    let find = |p: &str| files::FILES.iter().find(|(n, _)| *n == p);
    let hit = find(&path).or_else(|| (!path.contains('.')).then(|| find("/index.html")).flatten());
    match hit {
        Some((name, bytes)) => {
            let mut r = if *name == "/index.html" {
                String::from_utf8_lossy(bytes)
                    .replacen(
                        "<head>",
                        &format!("<head>\n    <meta name=\"station-build\" content=\"{BUILD}\" />"),
                        1,
                    )
                    .into_response()
            } else {
                (*bytes).into_response()
            };
            let h = r.headers_mut();
            h.insert(header::CONTENT_TYPE, HeaderValue::from_static(mime(name)));
            h.insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static(if name.starts_with("/assets/") {
                    "public, max-age=31536000, immutable"
                } else {
                    "no-cache"
                }),
            );
            r
        }
        None if files::FILES.is_empty() => (
            StatusCode::SERVICE_UNAVAILABLE,
            [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
            "The screen was not built into this program (screen/dist was empty at build time). tools/install.sh builds it.",
        )
            .into_response(),
        None => (StatusCode::NOT_FOUND, "not found").into_response(),
    }
}

#[cfg(test)]
mod dollars_tests {
    use super::*;

    #[test]
    fn dollars_are_read_in_whole_cents() {
        assert_eq!(dollars_cents("1000"), Ok(100_000));
        assert_eq!(dollars_cents("1,000.00"), Ok(100_000));
        assert_eq!(dollars_cents(" $999.99 "), Ok(99_999));
        assert_eq!(dollars_cents("0.01"), Ok(1));
        assert_eq!(dollars_cents("500.5"), Ok(50_050));
        assert_eq!(dollars_cents("1000000"), Ok(DOLLARS_MAX_CENTS));
        assert_eq!(dollars_cents("5."), Ok(500));
        for bad in [
            "", "-1", "1e3", "NaN", "Infinity", ".5", "5.001", "1.2.3", "12a",
        ] {
            assert!(dollars_cents(bad).is_err(), "{bad}");
        }
        assert_eq!(dollars_cents("0"), Err("Dollars: more than $0.00.".into()));
        assert_eq!(
            dollars_cents("1000000.01"),
            Err("Dollars: at most $1,000,000.00 on one order.".into())
        );
        assert!(dollars_cents("999999999999").is_err());
    }

    #[test]
    fn shares_are_whole_and_rounded_down() {
        let at = |p: f64| price_units(p).unwrap();
        assert_eq!(shares_for(64_120, at(320.6)), 2);
        assert_eq!(shares_for(64_119, at(320.6)), 1);
        assert_eq!(shares_for(10_000, at(320.6)), 0);
        assert_eq!(shares_for(100_000, at(100.0)), 10);
        assert_eq!(shares_for(100_000, at(0.1234)), 8_103);
        assert_eq!(shares_for(DOLLARS_MAX_CENTS, at(0.0001)), 10_000_000_000);
        assert_eq!(price_units(0.0), None);
        assert_eq!(price_units(-1.0), None);
        assert_eq!(price_units(f64::NAN), None);
        assert_eq!(price_units(0.00004), None);
        assert_eq!(money_words(100_000), "$1,000.00");
        assert_eq!(money_words(99_999), "$999.99");
        assert_eq!(money_words(5), "$0.05");
        assert_eq!(money_words(DOLLARS_MAX_CENTS), "$1,000,000.00");
        assert_eq!(price_words(at(320.6)), "320.60");
        assert_eq!(price_words(at(0.1234)), "0.1234");
    }

    #[test]
    fn the_price_used_is_the_limit_or_the_side_of_the_quote() {
        let q = Ok(::broker::Quote {
            bid: Some(99.5),
            ask: Some(100.25),
            data_type: Some("live".into()),
            ..Default::default()
        });
        let at = "2026-11-30T15:00:03Z";
        let (u, w, est) = sizing_price(Side::Buy, Some(320.6), Some(&q), at).unwrap();
        assert_eq!((u, w.as_str(), est), (3_206_000, "LIMIT 320.60", false));
        let (u, w, est) = sizing_price(Side::Buy, None, Some(&q), at).unwrap();
        assert_eq!(u, 1_002_500);
        assert_eq!(w, "the ask of 100.25 (IBKR, live, read 10:00:03 am)");
        assert!(est);
        let (u, w, _) = sizing_price(Side::Sell, None, Some(&q), at).unwrap();
        assert_eq!(u, 995_000);
        assert!(w.starts_with("the bid of 99.50"));
        let one_side = Ok(::broker::Quote {
            ask: Some(100.25),
            ..Default::default()
        });
        assert!(
            sizing_price(Side::Sell, None, Some(&one_side), at)
                .unwrap_err()
                .starts_with("IBKR's quote has no bid now")
        );
        let zero = Ok(::broker::Quote {
            ask: Some(0.0),
            ..Default::default()
        });
        assert!(sizing_price(Side::Buy, None, Some(&zero), at).is_err());
        assert!(
            sizing_price(Side::Buy, None, Some(&Err("no answer".into())), at)
                .unwrap_err()
                .starts_with("IBKR's quote could not be read (no answer)")
        );
        assert!(sizing_price(Side::Buy, None, None, at).is_err());
    }

    #[test]
    fn market_symbol_ok_accepts_futures_crypto_index_and_rejects_bad_inputs() {
        for ok in ["GLD", "/MGC", "/GC", "BTC/USD", "$SPX", "BRK.B", "XAU-PERP"] {
            assert!(market_symbol_ok(ok), "expected ok for {ok}");
        }
        for bad in ["", "A B", "..", "/MGC..", "ABCDEFGHIJKLMNOPQ", "GLD?x=1"] {
            assert!(!market_symbol_ok(bad), "expected reject for {bad}");
        }
        assert_eq!(schwab_sec_type(Some("EQUITY")), "STK");
        assert_eq!(schwab_sec_type(Some("FUTURE")), "FUT");
        assert_eq!(schwab_sec_type(Some("INDEX")), "IND");
        assert_eq!(schwab_sec_type(Some("OPTION")), "OPT");
        assert_eq!(schwab_sec_type(Some("FOREX")), "CASH");
        let q = schwab::market::Quote {
            last: Some(2650.5),
            bid: Some(2650.0),
            ask: Some(2651.0),
            prev_close: Some(2640.0),
            realtime: Some(true),
            ..Default::default()
        };
        let v = schwab_quote_json("/MGC", Some(&q), "2026-12-18T20:00:00Z");
        assert_eq!(v["state"], "live");
        assert_eq!(v["last"], 2650.5);
        assert!(v["src"].as_str().unwrap().contains("Schwab quote"));
        assert_eq!(
            schwab_quote_json("/MGC", None, "2026-12-18T20:00:00Z")["state"],
            "missing"
        );
    }

    #[test]
    fn crypto_pair_and_chart_symbol_helpers_accept_spot_pairs_and_keep_symbol_ok_strict() {
        assert_eq!(crypto_pair_of("BTC/USD").as_deref(), Some("BTC/USD"));
        assert_eq!(crypto_pair_of("btc-usd").as_deref(), Some("BTC/USD"));
        assert_eq!(crypto_pair_of("BTCUSD").as_deref(), Some("BTC/USD"));
        assert_eq!(crypto_pair_of("ETHUSD").as_deref(), Some("ETH/USD"));
        assert_eq!(crypto_pair_of("DOGEUSD").as_deref(), Some("DOGE/USD"));
        assert_eq!(crypto_pair_of("PAXG/USD").as_deref(), Some("PAXG/USD"));
        assert_eq!(webull_crypto_of("BTC/USD").as_deref(), Some("BTCUSD"));
        assert_eq!(crypto_pair_of("AAPL"), None);
        assert_eq!(crypto_pair_of("AUSD"), None);
        assert_eq!(crypto_pair_of("SPY"), None);
        assert!(chart_symbol_ok("BTC/USD"));
        assert!(chart_symbol_ok("BTCUSD"));
        assert!(chart_symbol_ok("AAPL"));
        assert!(!symbol_ok("BTC/USD"));
    }
}
