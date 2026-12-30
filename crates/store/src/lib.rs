use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::Mutex;

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OptionalExtension, params};
use station_core::{Mode, Side, SkipReason};

mod account_days;
pub use account_days::AccountDay;
pub mod alpaca;
pub mod alpaca_exits;
pub mod askj_evals;
pub use askj_evals::{
    ASKJ_EVAL_ROLES, AskjEvalRun, AskjEvalSummary, ChatThreadInfo, NewAskjEvalRun,
};
pub mod askj_memory;
pub use askj_memory::{ASKJ_MEMORY_CAP, ASKJ_MEMORY_KINDS, AskjMemoryRow, NewAskjMemory};
pub mod asset;
/// Bots typed in words, their signals and pretend trades.
pub mod bots;
pub mod dev_pins;
pub use dev_pins::{DevPinRow, NewDevPin};
pub mod pattern_bot;
pub use pattern_bot::{ClosePatternTrade, NewPatternTrade, PatternBotConfig, PatternBotTrade};
pub mod crypto;
pub mod exits;
pub mod journal;
pub use journal::{
    CHECKLIST_ITEMS_MAX, CHECKLIST_LABEL_MAX, DEFAULT_CHECKLIST_ITEMS, EntryGradeRow, GOAL_MAX,
    GradeBucket, LETTER_GRADES, REPORT_GRADES, REPORT_NOTES_MAX, ReportCardInput, ReportCardRow,
    STOP_PRICE_MAX, TRADE_GRADES, checklist_items_ok, grade_ok, r_multiple, report_card_ok,
    report_grade_ok, results_by_grade, stop_ok,
};
mod futures;
pub use futures::FuturesCap;
mod kalshi;
pub use kalshi::{
    KALSHI_LIMITS_START, KalshiEventCap, KalshiFill, KalshiIntent, KalshiLimits, KalshiOrderRow,
    KalshiStop,
};
mod options;
pub mod picks;
pub use options::{
    HandDealt, MISSED_FILL, MissedOptionFill, NewOptionOrder, OPTION_ADJUSTMENT,
    OPTION_ADJUSTMENT_UNDONE, OPTION_DID_NOT_FILL, OPTION_GONE_UNFILLED, OPTION_HAND_FILL_BESIDE,
    OPTION_HAND_FILL_SWAPPED, OPTION_HAND_FILL_TAKEN_OUT, OPTION_MISSED_FILL,
    OPTION_MISSED_FILL_TAKEN_BACK, OPTION_SETTINGS, OptionAdjust, OptionAdjustKind, OptionContract,
    OptionFill, OptionFillOutcome, OptionHalt, OptionInsert, OptionOrderRow, OptionPosition,
    OptionSettings, OwnWrite,
};
mod reconcile;
pub use reconcile::{
    ADJUSTMENT_NOTE, ADJUSTMENT_UNDONE, BOOK_CASH, BOOKS_FOLLOW, BookTarget, CashHow, CashReason,
    CashRule, NewReconcileOrder, ReconcileOrder,
};
pub mod replays;
pub use replays::*;
mod research;
pub use research::{Finished, NewTry};
mod scan_daily;
pub use scan_daily::{DailyList, DailyName};
mod scan_hits;
pub use scan_hits::{
    AlertRow, AuditHitRow, CachedFloat, DailyOhlc, Hit, NewAlert, PriorHitDay, ScannerBar,
    TradeCandidate,
};
mod scanner;
pub use scanner::{
    LogFill, RoundTrip, TIME_FRAMES, TradePicks, TradeRow, WeekStrip, picks_ok, round_trip,
    week_strip,
};
mod schwab;
pub use schwab::{SchwabDraft, SchwabLimits, SchwabRow, Signed};
mod signin;
pub use signin::SigninKey;
mod layouts;
pub use layouts::LayoutRow;
pub mod moomoo;
mod ticket_orders;
pub mod webull;
pub mod webull_exits;

/// Warnings collected while committing a `MarkUpdate`.
pub type MarkWarnings = Vec<(&'static str, String)>;
pub type SixWords = (String, String, String, String, String, String);

/// A deferred change-log row and list of `screen_marks` updates committed atomically after work.
#[derive(Default)]
pub struct MarkUpdate {
    pub change: Option<(String, String, String, String)>,
    pub marks: Vec<(&'static str, String, Option<String>)>,
}

fn write_mark(conn: &Connection, key: &str, value: Option<&str>) -> Result<()> {
    match value {
        Some(v) => conn.execute(
            "INSERT INTO screen_marks (key, value, created_at) VALUES (?1, ?2, ?3) \
             ON CONFLICT (key) DO UPDATE SET value = ?2, created_at = ?3",
            params![key, v, now()],
        )?,
        None => conn.execute("DELETE FROM screen_marks WHERE key = ?1", params![key])?,
    };
    Ok(())
}

pub const MIGRATIONS: &[(i64, &str)] = &[
    (1, include_str!("../migrations/0001_init.sql")),
    (2, include_str!("../migrations/0002_fix2.sql")),
    (3, include_str!("../migrations/0003_host.sql")),
    (4, include_str!("../migrations/0004_screen.sql")),
    (5, include_str!("../migrations/0005_fix6.sql")),
    (6, include_str!("../migrations/0006_drawings.sql")),
    (7, include_str!("../migrations/0007_watchlists.sql")),
    (8, include_str!("../migrations/0008_news.sql")),
    (9, include_str!("../migrations/0009_claude_chat.sql")),
    (10, include_str!("../migrations/0010_feedback.sql")),
    (11, include_str!("../migrations/0011_news_providers.sql")),
    (12, include_str!("../migrations/0012_seal.sql")),
    (13, include_str!("../migrations/0013_vendors.sql")),
    (14, include_str!("../migrations/0014_bot_instructions.sql")),
    (15, include_str!("../migrations/0015_watches_ideas.sql")),
    (16, include_str!("../migrations/0016_askj_pack.sql")),
    (17, include_str!("../migrations/0017_watch_marks.sql")),
    (18, include_str!("../migrations/0018_watch_past.sql")),
    (19, include_str!("../migrations/0019_live.sql")),
    (20, include_str!("../migrations/0020_mode_switches.sql")),
    (21, include_str!("../migrations/0021_kalshi.sql")),
    (22, include_str!("../migrations/0022_research.sql")),
    (23, include_str!("../migrations/0023_schwab.sql")),
    (24, include_str!("../migrations/0024_schwab_marks.sql")),
    (25, include_str!("../migrations/0025_reconcile.sql")),
    (26, include_str!("../migrations/0026_commission.sql")),
    (27, include_str!("../migrations/0027_signin_keys.sql")),
    (28, include_str!("../migrations/0028_options.sql")),
    (29, include_str!("../migrations/0029_alpaca.sql")),
    (30, include_str!("../migrations/0030_layouts.sql")),
    (31, include_str!("../migrations/0031_scanner.sql")),
    (32, include_str!("../migrations/0032_news_source_time.sql")),
    (33, include_str!("../migrations/0033_webull.sql")),
    (34, include_str!("../migrations/0034_scanner_hits.sql")),
    (
        35,
        include_str!("../migrations/0035_scanner_alert_snapshot.sql"),
    ),
    (36, include_str!("../migrations/0036_alpaca_live.sql")),
    (37, include_str!("../migrations/0037_order_sessions.sql")),
    (38, include_str!("../migrations/0038_scanner_bars.sql")),
    (40, include_str!("../migrations/0040_journal.sql")),
    (41, include_str!("../migrations/0041_chart_settings.sql")),
    (42, include_str!("../migrations/0042_webull_live.sql")),
    (43, include_str!("../migrations/0043_ticket_guards.sql")),
    (44, include_str!("../migrations/0044_ticket_guard_risk.sql")),
    (
        45,
        include_str!("../migrations/0045_ticket_guard_daily.sql"),
    ),
    (46, include_str!("../migrations/0046_kalshi_event_cap.sql")),
    (47, include_str!("../migrations/0047_futures_caps.sql")),
    (48, include_str!("../migrations/0048_scanner_daily.sql")),
    (
        49,
        include_str!("../migrations/0049_scanner_copy_asked.sql"),
    ),
    (50, include_str!("../migrations/0050_orders_ended.sql")),
    (
        51,
        include_str!("../migrations/0051_alpaca_account_key.sql"),
    ),
    (52, include_str!("../migrations/0052_alpaca_scope_salt.sql")),
    (53, include_str!("../migrations/0053_webull_quote_time.sql")),
    (54, include_str!("../migrations/0054_crypto_rows.sql")),
    (55, include_str!("../migrations/0055_crypto_switches.sql")),
    (56, include_str!("../migrations/0056_moomoo_live.sql")),
    (57, include_str!("../migrations/0057_replays.sql")),
    (58, include_str!("../migrations/0058_askj_memory.sql")),
    (59, include_str!("../migrations/0059_askj_evals.sql")),
    (
        60,
        include_str!("../migrations/0060_alpaca_live_session.sql"),
    ),
    (61, include_str!("../migrations/0061_alpaca_exits.sql")),
    (62, include_str!("../migrations/0062_account_days.sql")),
    (63, include_str!("../migrations/0063_webull_exits.sql")),
    (64, include_str!("../migrations/0064_bots.sql")),
    (66, include_str!("../migrations/0066_watch_picks.sql")),
    (
        67,
        include_str!("../migrations/0067_scanner_float_cache.sql"),
    ),
    (68, include_str!("../migrations/0068_dev_pins.sql")),
    (69, include_str!("../migrations/0069_pattern_bot.sql")),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TicketGuardsRow {
    pub stop_required: bool,
    pub no_avg_down: bool,
    pub default_risk_dollars: Option<String>,
    pub default_stop_offset: Option<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TicketGuardRiskRow {
    pub daily_loss_on: bool,
    pub daily_loss_dollars: Option<String>,
    pub max_trades_on: bool,
    pub max_trades_per_day: Option<i64>,
    pub cooldown_on: bool,
    pub cooldown_minutes: Option<i64>,
    pub fat_finger_on: bool,
    pub fat_finger_pct: Option<String>,
    pub fat_finger_dollars: Option<String>,
    pub stale_quote_on: bool,
    pub stale_quote_seconds: Option<i64>,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TicketGuardRiskInput<'a> {
    pub daily_loss_on: bool,
    pub daily_loss_dollars: Option<&'a str>,
    pub max_trades_on: bool,
    pub max_trades_per_day: Option<i64>,
    pub cooldown_on: bool,
    pub cooldown_minutes: Option<i64>,
    pub fat_finger_on: bool,
    pub fat_finger_pct: Option<&'a str>,
    pub fat_finger_dollars: Option<&'a str>,
    pub stale_quote_on: bool,
    pub stale_quote_seconds: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TicketGuardDailyRow {
    pub giveback_on: bool,
    pub giveback_pct: Option<String>,
    pub giveback_min_peak: Option<String>,
    pub strikes_on: bool,
    pub strikes: Option<i64>,
    pub morning_check_on: bool,
    pub morning_check_day: Option<String>,
    pub trading_hours_on: bool,
    pub no_buys_before: Option<String>,
    pub no_buys_after: Option<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TicketGuardDailyInput<'a> {
    pub giveback_on: bool,
    pub giveback_pct: Option<&'a str>,
    pub giveback_min_peak: Option<&'a str>,
    pub strikes_on: bool,
    pub strikes: Option<i64>,
    pub morning_check_on: bool,
    pub trading_hours_on: bool,
    pub no_buys_before: Option<&'a str>,
    pub no_buys_after: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TicketGuardBook {
    AlpacaPaper,
    AlpacaReal,
    WebullPaper,
    WebullLive,
    Schwab,
    MoomooLive,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TicketGuardActivity {
    pub sent_buys: i64,
    pub last_loss_at: Option<String>,
    pub cooldown_unchecked: bool,
    /// P&L of each sell order today, in order (giveback).
    pub realized: Option<Vec<f64>>,
    /// P&L of each round trip closed today, in order (three strikes).
    pub closed_trades: Option<Vec<f64>>,
}

#[derive(Debug)]
struct TicketGuardFill {
    symbol: String,
    side: String,
    status: String,
    qty: Option<String>,
    price: Option<String>,
    sent_at: String,
    read_at: String,
}

fn ticket_guard_fill(r: &rusqlite::Row<'_>) -> rusqlite::Result<TicketGuardFill> {
    Ok(TicketGuardFill {
        symbol: r.get(0)?,
        side: r.get(1)?,
        status: r.get(2)?,
        qty: r.get(3)?,
        price: r.get(4)?,
        sent_at: r.get(5)?,
        read_at: r.get(6)?,
    })
}

fn risk_activity(
    mut rows: Vec<TicketGuardFill>,
    since: &str,
    after_close: &str,
    broker_costs: &BTreeMap<String, f64>,
) -> TicketGuardActivity {
    let sent_buys = rows
        .iter()
        .filter(|r| {
            r.side == "buy"
                && matches!(r.status.as_str(), "sending" | "sent" | "unclear")
                && r.sent_at.as_str() >= since
        })
        .count() as i64;
    rows.retain(|r| r.status == "sent");
    let mut lots: BTreeMap<String, Option<(f64, f64)>> = BTreeMap::new();
    let mut last_loss_at = None;
    let mut cooldown_unchecked = false;
    let mut realized = Some(vec![]);
    let mut closed_trades = Some(vec![]);
    let mut trips: BTreeMap<String, Option<f64>> = BTreeMap::new();
    for r in rows {
        // Orders are DAY orders: sent today, or sent after the last close (queued for this
        // open) and read today. A re-read of an older fill does not move it to today.
        let today = r.sent_at.as_str() >= since
            || (r.sent_at.as_str() >= after_close && r.read_at.as_str() >= since);
        let parsed = r
            .qty
            .as_deref()
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|q| q.is_finite() && *q >= 0.0);
        let Some(q) = parsed.filter(|q| *q > 0.0) else {
            // A valid 0 is an order with no fill yet: skip it. Missing data makes the rules unchecked.
            if parsed.is_none() && r.side == "sell" && today {
                realized = None;
                closed_trades = None;
            }
            continue;
        };
        let price = r
            .price
            .as_deref()
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|p| p.is_finite() && *p > 0.0);
        let entry = lots.entry(r.symbol.clone()).or_insert(Some((0.0, 0.0)));
        let Some((held, cost)) = *entry else {
            if r.side == "sell" && today {
                realized = None;
                closed_trades = None;
            }
            continue;
        };
        match r.side.as_str() {
            "buy" => {
                let Some(p) = price else {
                    *entry = None;
                    continue;
                };
                *entry = Some((held + q, cost + q * p));
            }
            "sell" => {
                let mut trade = None;
                let shut = if q > held + 1e-9 {
                    let avg = broker_costs
                        .get(&r.symbol)
                        .copied()
                        .filter(|c| c.is_finite() && *c > 0.0);
                    match (price, avg) {
                        (Some(p), Some(avg)) => {
                            trade = Some((p - avg) * q);
                            if p < avg {
                                last_loss_at = Some(r.read_at.clone());
                            }
                        }
                        _ => cooldown_unchecked |= today,
                    }
                    // Sold past the tracked lot: the lot is closed; later days start flat.
                    *entry = Some((0.0, 0.0));
                    true
                } else {
                    let avg = if held > 0.0 { cost / held } else { 0.0 };
                    if let Some(p) = price {
                        trade = Some((p - avg) * q);
                        if p < avg {
                            last_loss_at = Some(r.read_at.clone());
                        }
                    }
                    let left = (held - q).max(0.0);
                    *entry = Some((left, if left == 0.0 { 0.0 } else { cost - avg * q }));
                    left <= 1e-9
                };
                let trip = trips.entry(r.symbol.clone()).or_insert(Some(0.0));
                *trip = trip.zip(trade).map(|(a, b)| a + b);
                if shut {
                    let total = trips.remove(&r.symbol).flatten();
                    if today {
                        match total {
                            Some(t) => closed_trades.iter_mut().for_each(|c| c.push(t)),
                            None => closed_trades = None,
                        }
                    }
                }
                if today {
                    match trade {
                        Some(pnl) => {
                            if let Some(days) = realized.as_mut() {
                                days.push(pnl);
                            }
                        }
                        None => realized = None,
                    }
                }
            }
            _ => {}
        }
    }
    TicketGuardActivity {
        sent_buys,
        last_loss_at,
        cooldown_unchecked,
        realized,
        closed_trades,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChartSettingsRow {
    pub version: i64,
    pub body: String,
    pub updated_at: String,
}

pub const WORKING: &[&str] = &["sending", "working", "unknown"];

pub const STATUSES: &[&str] = &[
    "sending",
    "working",
    "unknown",
    "filled",
    "cancelled",
    "rejected",
    "gone",
];

pub fn now() -> String {
    stamp(chrono::Utc::now())
}

pub fn outside_session_working(path: &Path) -> Result<Vec<String>> {
    session_lines(
        path,
        "orders",
        "SELECT 'IBKR ' || mode || ' ' || order_ref || ' ' || session || ' ' || status FROM orders \
         WHERE session != 'regular' AND status IN ('sending', 'working', 'unknown') ORDER BY id",
    )
}

pub(crate) fn session_lines(path: &Path, table: &str, sql: &str) -> Result<Vec<String>> {
    session_lines_since(path, table, sql, None)
}

pub(crate) fn session_lines_since(
    path: &Path,
    table: &str,
    sql: &str,
    since: Option<&str>,
) -> Result<Vec<String>> {
    let c = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .with_context(|| format!("open {} read only", path.display()))?;
    let n: i64 = c.query_row(
        "SELECT COUNT(*) FROM pragma_table_info(?1) WHERE name = 'session'",
        [table],
        |r| r.get(0),
    )?;
    if n == 0 {
        return Ok(vec![]);
    }
    let mut st = c.prepare(sql)?;
    let rows = st.query_map(rusqlite::params_from_iter(since), |r| r.get::<_, String>(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub const OUTSIDE_LIVE_DAYS: i64 = 5;

pub fn stamp(t: chrono::DateTime<chrono::Utc>) -> String {
    t.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

const SESSION_PREFIX: &str = "session:";
const SESSION_LIKE: &str = "session:%";

#[derive(Debug, Clone, PartialEq)]
pub struct SessionRow {
    pub key_hash: String,
    pub started: String,
    pub ends: String,
    pub password: String,
}

fn session_row(key_hash: &str, value: &str, started: String) -> SessionRow {
    let v: serde_json::Value = serde_json::from_str(value).unwrap_or_default();
    let field = |k: &str| v[k].as_str().unwrap_or_default().to_string();
    SessionRow {
        key_hash: key_hash.to_string(),
        started,
        ends: field("ends"),
        password: field("password"),
    }
}

fn prune_sessions_in(tx: &rusqlite::Transaction<'_>, now: &str, password: &str) -> Result<usize> {
    let rows: Vec<(String, String, String)> = {
        let mut st =
            tx.prepare("SELECT key, value, created_at FROM screen_marks WHERE key LIKE ?1")?;
        st.query_map(params![SESSION_LIKE], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?
        .collect::<rusqlite::Result<_>>()?
    };
    let mut n = 0;
    for (key, value, started) in rows {
        let s = session_row(&key[SESSION_PREFIX.len()..], &value, started);
        if s.ends.as_str() <= now || s.password != password {
            n += tx.execute("DELETE FROM screen_marks WHERE key = ?1", params![key])?;
        }
    }
    Ok(n)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Book {
    pub strategy: String,
    pub mode: Mode,
    pub money: f64,
    pub cash: f64,
}

impl Book {
    pub fn borrowed(&self) -> f64 {
        (-self.cash).max(0.0)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Halt {
    pub strategy: String,
    pub mode: Mode,
    pub reason: String,
    pub detail: String,
    pub since: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Position {
    pub symbol: String,
    pub shares: f64,
    pub avg_price: f64,
}

pub const BOOKS_RESET: &str = "paper_books_reset";

#[derive(Debug, Clone, PartialEq)]
pub struct BookReset {
    pub strategy: String,
    pub money: f64,
    pub cash: f64,
    pub held: Vec<Position>,
}

impl BookReset {
    pub fn held_words(&self) -> String {
        if self.held.is_empty() {
            return "holds nothing".into();
        }
        self.held
            .iter()
            .map(|p| format!("{} {} at ${:.2} average", p.shares, p.symbol, p.avg_price))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewOrder {
    pub strategy: String,
    pub mode: Mode,
    pub version: String,
    pub order_ref: String,
    pub parent_ref: Option<String>,
    pub session_day: String,
    pub symbol: String,
    pub side: Side,
    pub shares: f64,
    pub order_type: String,
    pub limit_price: Option<f64>,
    pub stop_price: Option<f64>,
    pub est_price: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OrderRow {
    pub id: i64,
    pub strategy: String,
    pub mode: Mode,
    pub version: String,
    pub order_ref: String,
    pub parent_ref: Option<String>,
    pub session_day: String,
    pub symbol: String,
    pub side: Side,
    pub shares: f64,
    pub order_type: String,
    pub limit_price: Option<f64>,
    pub stop_price: Option<f64>,
    pub est_price: f64,
    pub broker_order_id: Option<i64>,
    pub status: String,
    pub detail: String,
    pub stop_frac: Option<f64>,
    pub created_at: String,
    pub sent_day: String,
}

impl OrderRow {
    pub fn is_working(&self) -> bool {
        WORKING.contains(&self.status.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Insert {
    Inserted(i64),
    Duplicate,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Skip {
    pub strategy: String,
    pub mode: Mode,
    pub version: String,
    pub order_ref: String,
    pub symbol: String,
    pub side: Side,
    pub shares: f64,
    pub reason: SkipReason,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Fill {
    pub mode: Mode,
    pub order_ref: String,
    pub exec_id: String,
    pub symbol: String,
    pub side: Side,
    pub shares: f64,
    pub price: f64,
    pub commission: f64,
    pub filled_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FillOutcome {
    Booked,
    AlreadyBooked,
    UnknownOrder,
    WouldGoNegative { held: f64 },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Note {
    pub id: i64,
    pub strategy: String,
    pub mode: Mode,
    pub kind: String,
    pub r#ref: String,
    pub text: String,
    pub created_at: String,
}

#[derive(Default)]
struct LockTurn {
    waiting: usize,
    served: usize,
}

struct NewsSymIndex {
    rev: u64,
    total_changes: u64,
    max_id: i64,
    row_count: i64,
    by_sym: HashMap<String, Vec<(u32, i64)>>,
}

pub struct Store {
    conn: Mutex<Connection>,
    turn: (Mutex<LockTurn>, std::sync::Condvar),
    news_rev: std::sync::atomic::AtomicU64,
    news_index: Mutex<Option<NewsSymIndex>>,
}

fn mode_of(s: String) -> rusqlite::Result<Mode> {
    match s.as_str() {
        "paper" => Ok(Mode::Paper),
        "live" => Ok(Mode::Live),
        _ => Err(rusqlite::Error::InvalidColumnType(
            0,
            "mode".into(),
            rusqlite::types::Type::Text,
        )),
    }
}

fn side_of(s: String) -> rusqlite::Result<Side> {
    Side::parse(&s).ok_or(rusqlite::Error::InvalidColumnType(
        0,
        "side".into(),
        rusqlite::types::Type::Text,
    ))
}

const ORDER_COLS: &str = "id, strategy, mode, version, order_ref, parent_ref, session_day, symbol, side, shares, order_type, limit_price, stop_price, est_price, broker_order_id, status, detail, stop_frac, created_at, CASE WHEN session = 'extended' THEN COALESCE(limit_day, session_day) ELSE session_day END";

fn order_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<OrderRow> {
    Ok(OrderRow {
        id: r.get(0)?,
        strategy: r.get(1)?,
        mode: mode_of(r.get(2)?)?,
        version: r.get(3)?,
        order_ref: r.get(4)?,
        parent_ref: r.get(5)?,
        session_day: r.get(6)?,
        symbol: r.get(7)?,
        side: side_of(r.get(8)?)?,
        shares: r.get(9)?,
        order_type: r.get(10)?,
        limit_price: r.get(11)?,
        stop_price: r.get(12)?,
        est_price: r.get(13)?,
        broker_order_id: r.get(14)?,
        status: r.get(15)?,
        detail: r.get(16)?,
        stop_frac: r.get(17)?,
        created_at: r.get(18)?,
        sent_day: r.get(19)?,
    })
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        let conn = Connection::open(path).with_context(|| format!("opening {}", path.display()))?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self> {
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        let store = Self {
            conn: Mutex::new(conn),
            turn: Default::default(),
            news_rev: std::sync::atomic::AtomicU64::new(1),
            news_index: Mutex::new(None),
        };
        store.migrate()?;
        Ok(store)
    }

    fn conn(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.turn
            .0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .waiting += 1;
        let c = self.conn.lock().unwrap_or_else(|p| p.into_inner());
        let mut t = self.turn.0.lock().unwrap_or_else(|p| p.into_inner());
        t.waiting -= 1;
        t.served = t.served.wrapping_add(1);
        self.turn.1.notify_all();
        drop(t);
        c
    }

    fn give_way(&self) {
        let _ = self.give_way_waits();
    }

    fn give_way_waits(&self) -> usize {
        let mut t = self.turn.0.lock().unwrap_or_else(|p| p.into_inner());
        if t.waiting == 0 {
            return 0;
        }
        let need = t.waiting;
        let from = t.served;
        let deadline = std::time::Instant::now() + GIVE_WAY_MOST;
        let mut waits = 0;
        while t.waiting > 0 && t.served.wrapping_sub(from) < need {
            let Some(left) = deadline.checked_duration_since(std::time::Instant::now()) else {
                break;
            };
            waits += 1;
            let (next, out) = self
                .turn
                .1
                .wait_timeout(t, left)
                .unwrap_or_else(|p| p.into_inner());
            t = next;
            if out.timed_out() {
                break;
            }
        }
        waits
    }

    fn migrate(&self) -> Result<()> {
        let mut c = self.conn();
        c.execute_batch(
            "CREATE TABLE IF NOT EXISTS schema_migrations (version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL);",
        )?;
        for (version, sql) in MIGRATIONS {
            let done: Option<i64> = c
                .query_row(
                    "SELECT version FROM schema_migrations WHERE version = ?1",
                    [version],
                    |r| r.get(0),
                )
                .optional()?;
            if done.is_some() {
                continue;
            }
            let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let again: Option<i64> = tx
                .query_row(
                    "SELECT version FROM schema_migrations WHERE version = ?1",
                    [version],
                    |r| r.get(0),
                )
                .optional()?;
            if again.is_some() {
                continue;
            }
            tx.execute_batch(sql)
                .with_context(|| format!("migration {version}"))?;
            tx.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, ?2)",
                params![version, now()],
            )?;
            tx.commit()?;
        }
        Ok(())
    }

    pub fn schema_version(&self) -> Result<i64> {
        Ok(self.conn().query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
            [],
            |r| r.get(0),
        )?)
    }

    pub fn chart_settings(&self) -> Result<Option<ChartSettingsRow>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT version, body, updated_at FROM chart_settings WHERE id = 1",
                [],
                |r| {
                    Ok(ChartSettingsRow {
                        version: r.get(0)?,
                        body: r.get(1)?,
                        updated_at: r.get(2)?,
                    })
                },
            )
            .optional()?)
    }

    pub fn set_chart_settings(&self, version: i64, body: &str) -> Result<ChartSettingsRow> {
        let t = now();
        let c = self.conn();
        c.execute(
            "INSERT INTO chart_settings (id, version, body, updated_at) VALUES (1, ?1, ?2, ?3) \
             ON CONFLICT(id) DO UPDATE SET version = excluded.version, body = excluded.body, updated_at = excluded.updated_at",
            params![version, body, t],
        )?;
        c.query_row(
            "SELECT version, body, updated_at FROM chart_settings WHERE id = 1",
            [],
            |r| {
                Ok(ChartSettingsRow {
                    version: r.get(0)?,
                    body: r.get(1)?,
                    updated_at: r.get(2)?,
                })
            },
        )
        .map_err(Into::into)
    }

    pub fn ticket_guards(&self) -> Result<Option<TicketGuardsRow>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT stop_required, no_avg_down, default_risk_dollars, \
                 default_stop_offset, updated_at FROM ticket_guards WHERE id = 1",
                [],
                |r| {
                    Ok(TicketGuardsRow {
                        stop_required: r.get::<_, i64>(0)? != 0,
                        no_avg_down: r.get::<_, i64>(1)? != 0,
                        default_risk_dollars: r.get(2)?,
                        default_stop_offset: r.get(3)?,
                        updated_at: r.get(4)?,
                    })
                },
            )
            .optional()?)
    }

    pub fn set_ticket_guards(
        &self,
        stop_required: bool,
        no_avg_down: bool,
        default_risk_dollars: Option<&str>,
        default_stop_offset: Option<&str>,
    ) -> Result<TicketGuardsRow> {
        let t = now();
        let sr = i64::from(stop_required);
        let na = i64::from(no_avg_down);
        let c = self.conn();
        c.execute(
            "INSERT INTO ticket_guards \
             (id, stop_required, no_avg_down, default_risk_dollars, default_stop_offset, updated_at) \
             VALUES (1, ?1, ?2, ?3, ?4, ?5) \
             ON CONFLICT(id) DO UPDATE SET \
             stop_required = excluded.stop_required, \
             no_avg_down = excluded.no_avg_down, \
             default_risk_dollars = excluded.default_risk_dollars, \
             default_stop_offset = excluded.default_stop_offset, \
             updated_at = excluded.updated_at",
            params![sr, na, default_risk_dollars, default_stop_offset, t],
        )?;
        Ok(TicketGuardsRow {
            stop_required,
            no_avg_down,
            default_risk_dollars: default_risk_dollars.map(str::to_string),
            default_stop_offset: default_stop_offset.map(str::to_string),
            updated_at: t,
        })
    }

    pub fn set_ticket_guard_stop(&self, preview_ref: &str, stop_price: &str) -> Result<()> {
        let t = now();
        self.conn().execute(
            "INSERT OR REPLACE INTO ticket_guard_stops (preview_ref, stop_price, created_at) \
             VALUES (?1, ?2, ?3)",
            params![preview_ref, stop_price, t],
        )?;
        Ok(())
    }

    pub fn ticket_guard_stop(&self, preview_ref: &str) -> Result<Option<String>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT stop_price FROM ticket_guard_stops WHERE preview_ref = ?1",
                [preview_ref],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn ticket_guard_risk(&self) -> Result<Option<TicketGuardRiskRow>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT daily_loss_on, daily_loss_dollars, max_trades_on, max_trades_per_day, \
                 cooldown_on, cooldown_minutes, fat_finger_on, fat_finger_pct, \
                 fat_finger_dollars, stale_quote_on, stale_quote_seconds, updated_at \
                 FROM ticket_guard_risk WHERE id = 1",
                [],
                |r| {
                    Ok(TicketGuardRiskRow {
                        daily_loss_on: r.get::<_, i64>(0)? != 0,
                        daily_loss_dollars: r.get(1)?,
                        max_trades_on: r.get::<_, i64>(2)? != 0,
                        max_trades_per_day: r.get(3)?,
                        cooldown_on: r.get::<_, i64>(4)? != 0,
                        cooldown_minutes: r.get(5)?,
                        fat_finger_on: r.get::<_, i64>(6)? != 0,
                        fat_finger_pct: r.get(7)?,
                        fat_finger_dollars: r.get(8)?,
                        stale_quote_on: r.get::<_, i64>(9)? != 0,
                        stale_quote_seconds: r.get(10)?,
                        updated_at: r.get(11)?,
                    })
                },
            )
            .optional()?)
    }

    pub fn set_ticket_guard_risk(
        &self,
        v: &TicketGuardRiskInput<'_>,
    ) -> Result<TicketGuardRiskRow> {
        let t = now();
        let c = self.conn();
        c.execute(
            "INSERT INTO ticket_guard_risk \
             (id, daily_loss_on, daily_loss_dollars, max_trades_on, max_trades_per_day, \
              cooldown_on, cooldown_minutes, fat_finger_on, fat_finger_pct, \
              fat_finger_dollars, stale_quote_on, stale_quote_seconds, updated_at) \
             VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12) \
             ON CONFLICT(id) DO UPDATE SET \
             daily_loss_on = excluded.daily_loss_on, \
             daily_loss_dollars = excluded.daily_loss_dollars, \
             max_trades_on = excluded.max_trades_on, \
             max_trades_per_day = excluded.max_trades_per_day, \
             cooldown_on = excluded.cooldown_on, \
             cooldown_minutes = excluded.cooldown_minutes, \
             fat_finger_on = excluded.fat_finger_on, \
             fat_finger_pct = excluded.fat_finger_pct, \
             fat_finger_dollars = excluded.fat_finger_dollars, \
             stale_quote_on = excluded.stale_quote_on, \
             stale_quote_seconds = excluded.stale_quote_seconds, \
             updated_at = excluded.updated_at",
            params![
                i64::from(v.daily_loss_on),
                v.daily_loss_dollars,
                i64::from(v.max_trades_on),
                v.max_trades_per_day,
                i64::from(v.cooldown_on),
                v.cooldown_minutes,
                i64::from(v.fat_finger_on),
                v.fat_finger_pct,
                v.fat_finger_dollars,
                i64::from(v.stale_quote_on),
                v.stale_quote_seconds,
                t,
            ],
        )?;
        Ok(TicketGuardRiskRow {
            daily_loss_on: v.daily_loss_on,
            daily_loss_dollars: v.daily_loss_dollars.map(str::to_string),
            max_trades_on: v.max_trades_on,
            max_trades_per_day: v.max_trades_per_day,
            cooldown_on: v.cooldown_on,
            cooldown_minutes: v.cooldown_minutes,
            fat_finger_on: v.fat_finger_on,
            fat_finger_pct: v.fat_finger_pct.map(str::to_string),
            fat_finger_dollars: v.fat_finger_dollars.map(str::to_string),
            stale_quote_on: v.stale_quote_on,
            stale_quote_seconds: v.stale_quote_seconds,
            updated_at: t,
        })
    }

    pub fn ticket_guard_daily(&self) -> Result<Option<TicketGuardDailyRow>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT giveback_on, giveback_pct, giveback_min_peak, strikes_on, strikes, \
                 morning_check_on, morning_check_day, trading_hours_on, no_buys_before, \
                 no_buys_after, updated_at FROM ticket_guard_daily WHERE id = 1",
                [],
                |r| {
                    Ok(TicketGuardDailyRow {
                        giveback_on: r.get::<_, i64>(0)? != 0,
                        giveback_pct: r.get(1)?,
                        giveback_min_peak: r.get(2)?,
                        strikes_on: r.get::<_, i64>(3)? != 0,
                        strikes: r.get(4)?,
                        morning_check_on: r.get::<_, i64>(5)? != 0,
                        morning_check_day: r.get(6)?,
                        trading_hours_on: r.get::<_, i64>(7)? != 0,
                        no_buys_before: r.get(8)?,
                        no_buys_after: r.get(9)?,
                        updated_at: r.get(10)?,
                    })
                },
            )
            .optional()?)
    }

    pub fn set_ticket_guard_daily(
        &self,
        v: &TicketGuardDailyInput<'_>,
    ) -> Result<TicketGuardDailyRow> {
        self.conn().execute(
            "INSERT INTO ticket_guard_daily \
             (id, giveback_on, giveback_pct, giveback_min_peak, strikes_on, strikes, \
              morning_check_on, trading_hours_on, no_buys_before, no_buys_after, updated_at) \
             VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10) \
             ON CONFLICT(id) DO UPDATE SET \
             giveback_on = excluded.giveback_on, \
             giveback_pct = excluded.giveback_pct, \
             giveback_min_peak = excluded.giveback_min_peak, \
             strikes_on = excluded.strikes_on, \
             strikes = excluded.strikes, \
             morning_check_on = excluded.morning_check_on, \
             trading_hours_on = excluded.trading_hours_on, \
             no_buys_before = excluded.no_buys_before, \
             no_buys_after = excluded.no_buys_after, \
             updated_at = excluded.updated_at",
            params![
                i64::from(v.giveback_on),
                v.giveback_pct,
                v.giveback_min_peak,
                i64::from(v.strikes_on),
                v.strikes,
                i64::from(v.morning_check_on),
                i64::from(v.trading_hours_on),
                v.no_buys_before,
                v.no_buys_after,
                now(),
            ],
        )?;
        Ok(self
            .ticket_guard_daily()?
            .expect("ticket_guard_daily was just written"))
    }

    pub fn set_ticket_guard_morning_check(&self, day: &str) -> Result<TicketGuardDailyRow> {
        self.conn().execute(
            "INSERT INTO ticket_guard_daily (id, morning_check_day, updated_at) \
             VALUES (1, ?1, ?2) ON CONFLICT(id) DO UPDATE SET \
             morning_check_day = excluded.morning_check_day, updated_at = excluded.updated_at",
            params![day, now()],
        )?;
        Ok(self
            .ticket_guard_daily()?
            .expect("ticket_guard_daily was just written"))
    }

    pub fn ticket_guard_activity(
        &self,
        book: TicketGuardBook,
        account: &str,
        since: &str,
        after_close: &str,
        broker_costs: &BTreeMap<String, f64>,
    ) -> Result<TicketGuardActivity> {
        match book {
            TicketGuardBook::AlpacaPaper | TicketGuardBook::AlpacaReal => {
                self.alpaca_activity(book, since, after_close, broker_costs)
            }
            TicketGuardBook::WebullPaper | TicketGuardBook::WebullLive => {
                self.webull_activity(book, account, since, after_close, broker_costs)
            }
            TicketGuardBook::Schwab => self.schwab_activity(account, since),
            TicketGuardBook::MoomooLive => {
                self.moomoo_activity(account, since, after_close, broker_costs)
            }
        }
    }

    pub fn seed_books(&self, mode: Mode, money: &BTreeMap<String, f64>) -> Result<()> {
        let c = self.conn();
        for (strategy, m) in money {
            c.execute(
                "INSERT OR IGNORE INTO books (strategy, mode, money, cash, created_at) VALUES (?1, ?2, ?3, ?3, ?4)",
                params![strategy, mode.as_str(), m, now()],
            )?;
        }
        Ok(())
    }

    pub fn book(&self, strategy: &str, mode: Mode) -> Result<Option<Book>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT strategy, mode, money, cash FROM books WHERE strategy = ?1 AND mode = ?2",
                params![strategy, mode.as_str()],
                |r| {
                    Ok(Book {
                        strategy: r.get(0)?,
                        mode: mode_of(r.get(1)?)?,
                        money: r.get(2)?,
                        cash: r.get(3)?,
                    })
                },
            )
            .optional()?)
    }

    pub fn books(&self, mode: Mode) -> Result<Vec<Book>> {
        let c = self.conn();
        let mut st = c.prepare(
            "SELECT strategy, mode, money, cash FROM books WHERE mode = ?1 ORDER BY strategy",
        )?;
        let rows = st.query_map([mode.as_str()], |r| {
            Ok(Book {
                strategy: r.get(0)?,
                mode: mode_of(r.get(1)?)?,
                money: r.get(2)?,
                cash: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn position(&self, strategy: &str, mode: Mode, symbol: &str) -> Result<f64> {
        Ok(self
            .conn()
            .query_row(
                "SELECT shares FROM positions WHERE strategy = ?1 AND mode = ?2 AND symbol = ?3",
                params![strategy, mode.as_str(), symbol],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(0.0))
    }

    pub fn positions(&self, strategy: &str, mode: Mode) -> Result<Vec<Position>> {
        let c = self.conn();
        let mut st = c.prepare(
            "SELECT symbol, shares, avg_price FROM positions WHERE strategy = ?1 AND mode = ?2 AND shares != 0 ORDER BY symbol",
        )?;
        let rows = st.query_map(params![strategy, mode.as_str()], |r| {
            Ok(Position {
                symbol: r.get(0)?,
                shares: r.get(1)?,
                avg_price: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn order_by_ref(&self, mode: Mode, order_ref: &str) -> Result<Option<OrderRow>> {
        Ok(self
            .conn()
            .query_row(
                &format!("SELECT {ORDER_COLS} FROM orders WHERE mode = ?1 AND order_ref = ?2"),
                params![mode.as_str(), order_ref],
                order_row,
            )
            .optional()?)
    }

    pub fn working_order(
        &self,
        strategy: &str,
        mode: Mode,
        symbol: &str,
        side: Side,
    ) -> Result<Option<OrderRow>> {
        Ok(self
            .conn()
            .query_row(
                &format!(
                    "SELECT {ORDER_COLS} FROM orders WHERE strategy = ?1 AND mode = ?2 AND symbol = ?3 AND side = ?4 \
                     AND order_type != 'STP' AND status IN ('sending', 'working', 'unknown') ORDER BY id LIMIT 1"
                ),
                params![strategy, mode.as_str(), symbol, side.as_str()],
                order_row,
            )
            .optional()?)
    }

    pub fn orders_with_status(&self, mode: Mode, statuses: &[&str]) -> Result<Vec<OrderRow>> {
        let c = self.conn();
        let marks = vec!["?"; statuses.len()].join(", ");
        let mut st = c.prepare(&format!(
            "SELECT {ORDER_COLS} FROM orders WHERE mode = ? AND status IN ({marks}) ORDER BY id"
        ))?;
        let mut args: Vec<&dyn rusqlite::ToSql> = vec![];
        let m = mode.as_str();
        args.push(&m);
        for s in statuses {
            args.push(s);
        }
        let rows = st.query_map(args.as_slice(), order_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn day_value(&self, strategy: &str, mode: Mode, session_day: &str) -> Result<f64> {
        Ok(self.conn().query_row(
            "SELECT COALESCE(SUM(shares * est_price), 0) FROM orders WHERE strategy = ?1 AND mode = ?2 \
             AND session_day = ?3 AND order_type != 'STP' AND status != 'rejected'",
            params![strategy, mode.as_str(), session_day],
            |r| r.get(0),
        )?)
    }

    pub fn limit_day_value(&self, strategy: &str, mode: Mode, limit_day: &str) -> Result<f64> {
        Ok(self.conn().query_row(
            "SELECT COALESCE(SUM(shares * est_price), 0) FROM orders WHERE strategy = ?1 AND mode = ?2 \
             AND COALESCE(limit_day, session_day) = ?3 AND order_type != 'STP' AND status != 'rejected'",
            params![strategy, mode.as_str(), limit_day],
            |r| r.get(0),
        )?)
    }

    pub fn order_session(&self, mode: Mode, order_ref: &str) -> Result<Option<(String, String)>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT session, COALESCE(limit_day, session_day) FROM orders WHERE mode = ?1 AND order_ref = ?2",
                params![mode.as_str(), order_ref],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    }

    pub fn working_buy_value(&self, strategy: &str, mode: Mode) -> Result<f64> {
        Ok(self.conn().query_row(
            "SELECT COALESCE(SUM(shares * est_price), 0) FROM orders WHERE strategy = ?1 AND mode = ?2 \
             AND side = 'BUY' AND order_type != 'STP' AND status IN ('sending', 'working', 'unknown')",
            params![strategy, mode.as_str()],
            |r| r.get(0),
        )?)
    }

    pub fn working_sell_shares(&self, strategy: &str, mode: Mode, symbol: &str) -> Result<f64> {
        Ok(self.conn().query_row(
            "SELECT COALESCE(SUM(shares), 0) FROM orders WHERE strategy = ?1 AND mode = ?2 AND symbol = ?3 \
             AND side = 'SELL' AND order_type != 'STP' AND status IN ('sending', 'working', 'unknown')",
            params![strategy, mode.as_str(), symbol],
            |r| r.get(0),
        )?)
    }

    pub fn working_moo_sell_value(
        &self,
        strategy: &str,
        mode: Mode,
        session_day: &str,
    ) -> Result<f64> {
        Ok(self.conn().query_row(
            "SELECT COALESCE(SUM(shares * est_price), 0) FROM orders WHERE strategy = ?1 AND mode = ?2 \
             AND session_day = ?3 AND side = 'SELL' AND order_type = 'MOO' AND status IN ('sending', 'working', 'unknown')",
            params![strategy, mode.as_str(), session_day],
            |r| r.get(0),
        )?)
    }

    pub fn working_stops(&self, strategy: &str, mode: Mode, symbol: &str) -> Result<Vec<OrderRow>> {
        let c = self.conn();
        let mut st = c.prepare(&format!(
            "SELECT {ORDER_COLS} FROM orders WHERE strategy = ?1 AND mode = ?2 AND symbol = ?3 \
             AND order_type = 'STP' AND status IN ('sending', 'working', 'unknown') ORDER BY id"
        ))?;
        let rows = st.query_map(params![strategy, mode.as_str(), symbol], order_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn is_sleeve_order(&self, mode: Mode, order_ref: &str) -> Result<bool> {
        Ok(self
            .conn()
            .query_row(
                "SELECT sleeve FROM orders WHERE mode = ?1 AND order_ref = ?2",
                params![mode.as_str(), order_ref],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
            .is_some_and(|v| v != 0))
    }

    pub fn set_sleeve(&self, mode: Mode, order_ref: &str) -> Result<()> {
        self.conn().execute(
            "UPDATE orders SET sleeve = 1 WHERE mode = ?1 AND order_ref = ?2",
            params![mode.as_str(), order_ref],
        )?;
        Ok(())
    }

    pub fn sleeve_positions(&self, strategy: &str, mode: Mode) -> Result<Vec<(String, f64, f64)>> {
        let c = self.conn();
        let mut st = c.prepare(
            "SELECT p.symbol, p.shares, p.avg_price FROM positions p \
             WHERE p.strategy = ?1 AND p.mode = ?2 AND p.shares > 0 AND EXISTS ( \
               SELECT 1 FROM orders o WHERE o.strategy = p.strategy AND o.mode = p.mode \
               AND o.symbol = p.symbol AND o.side = 'BUY' AND o.sleeve = 1) ORDER BY p.symbol",
        )?;
        let rows = st.query_map(params![strategy, mode.as_str()], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn host_state(&self, strategy: &str, mode: Mode, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT value FROM host_state WHERE strategy = ?1 AND mode = ?2 AND key = ?3",
                params![strategy, mode.as_str(), key],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn set_host_state(&self, strategy: &str, mode: Mode, key: &str, value: &str) -> Result<()> {
        self.conn().execute(
            "INSERT INTO host_state (strategy, mode, key, value, updated_at) VALUES (?1, ?2, ?3, ?4, ?5) \
             ON CONFLICT (strategy, mode, key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params![strategy, mode.as_str(), key, value, now()],
        )?;
        Ok(())
    }

    pub fn clear_host_state(&self, strategy: &str, mode: Mode, key: &str) -> Result<()> {
        self.conn().execute(
            "DELETE FROM host_state WHERE strategy = ?1 AND mode = ?2 AND key = ?3",
            params![strategy, mode.as_str(), key],
        )?;
        Ok(())
    }

    pub fn save_targets(
        &self,
        strategy: &str,
        mode: Mode,
        signal_day: &str,
        session_day: &str,
        version: &str,
        signals: &str,
    ) -> Result<bool> {
        Ok(self.conn().execute(
            "INSERT OR IGNORE INTO targets (strategy, mode, signal_day, session_day, version, signals, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![strategy, mode.as_str(), signal_day, session_day, version, signals, now()],
        )? == 1)
    }

    pub fn targets_for(
        &self,
        strategy: &str,
        mode: Mode,
        session_day: &str,
    ) -> Result<Option<(String, String, String)>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT signal_day, version, signals FROM targets WHERE strategy = ?1 AND mode = ?2 \
                 AND session_day = ?3 ORDER BY signal_day DESC LIMIT 1",
                params![strategy, mode.as_str(), session_day],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?)
    }

    pub fn put_bars(&self, symbol: &str, bars: &[station_core::Bar]) -> Result<Vec<String>> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        let mut revised = vec![];
        for b in bars {
            let d = b.date.to_string();
            let old: Option<(f64, f64, f64, f64)> = tx
                .query_row(
                    "SELECT open, high, low, close FROM bars WHERE symbol = ?1 AND date = ?2",
                    params![symbol, d],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .optional()?;
            if let Some(o) = old
                && o != (b.open, b.high, b.low, b.close)
            {
                revised.push(d.clone());
            }
            tx.execute(
                "INSERT INTO bars (symbol, date, open, high, low, close, volume, read_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) ON CONFLICT (symbol, date) DO UPDATE SET \
                 open = excluded.open, high = excluded.high, low = excluded.low, close = excluded.close, \
                 volume = excluded.volume, read_at = excluded.read_at",
                params![symbol, d, b.open, b.high, b.low, b.close, b.volume, now()],
            )?;
        }
        tx.commit()?;
        Ok(revised)
    }

    pub fn replace_bars(&self, symbol: &str, bars: &[station_core::Bar]) -> Result<usize> {
        let old = self.bars(symbol)?;
        let mut c = self.conn();
        let tx = c.transaction()?;
        tx.execute("DELETE FROM bars WHERE symbol = ?1", params![symbol])?;
        let t = now();
        for b in bars {
            tx.execute(
                "INSERT INTO bars (symbol, date, open, high, low, close, volume, read_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    symbol,
                    b.date.to_string(),
                    b.open,
                    b.high,
                    b.low,
                    b.close,
                    b.volume,
                    t
                ],
            )?;
        }
        tx.commit()?;
        Ok(old
            .iter()
            .filter(|o| {
                bars.iter().any(|b| {
                    b.date == o.date
                        && (b.open, b.high, b.low, b.close) != (o.open, o.high, o.low, o.close)
                })
            })
            .count())
    }

    pub fn bars(&self, symbol: &str) -> Result<Vec<station_core::Bar>> {
        let c = self.conn();
        let mut st = c.prepare(
            "SELECT date, open, high, low, close, volume FROM bars WHERE symbol = ?1 ORDER BY date",
        )?;
        let rows = st.query_map(params![symbol], |r| {
            let d: String = r.get(0)?;
            Ok((d, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?))
        })?;
        let mut out = vec![];
        for row in rows {
            let (d, open, high, low, close, volume) = row?;
            out.push(station_core::Bar {
                date: d.parse().with_context(|| format!("bar date {d}"))?,
                open,
                high,
                low,
                close,
                volume,
            });
        }
        Ok(out)
    }

    #[allow(clippy::type_complexity)]
    pub fn fills_in(
        &self,
        strategy: &str,
        mode: Mode,
        symbol: &str,
    ) -> Result<Vec<(String, Side, f64, f64, String)>> {
        let c = self.conn();
        let mut st = c.prepare(
            "SELECT o.order_type, f.side, f.shares, f.price, o.session_day FROM fills f \
             JOIN orders o ON o.mode = f.mode AND o.order_ref = f.order_ref \
             WHERE o.strategy = ?1 AND f.mode = ?2 AND f.symbol = ?3 ORDER BY f.id",
        )?;
        let rows = st.query_map(params![strategy, mode.as_str(), symbol], |r| {
            let side: String = r.get(1)?;
            Ok((r.get(0)?, side, r.get(2)?, r.get(3)?, r.get(4)?))
        })?;
        let mut out = vec![];
        for row in rows {
            let (t, side, sh, px, day): (String, String, f64, f64, String) = row?;
            let side = if side == "BUY" { Side::Buy } else { Side::Sell };
            out.push((t, side, sh, px, day));
        }
        Ok(out)
    }

    pub fn orders_for_day(&self, mode: Mode, session_day: &str) -> Result<Vec<OrderRow>> {
        Ok(self
            .orders_with_status(mode, STATUSES)?
            .into_iter()
            .filter(|o| o.session_day == session_day)
            .collect())
    }

    pub fn set_stop_frac(&self, mode: Mode, order_ref: &str, frac: f64) -> Result<()> {
        self.conn().execute(
            "UPDATE orders SET stop_frac = ?3 WHERE mode = ?1 AND order_ref = ?2",
            params![mode.as_str(), order_ref, frac],
        )?;
        Ok(())
    }

    pub fn set_stop_price(
        &self,
        mode: Mode,
        order_ref: &str,
        price: f64,
        detail: &str,
    ) -> Result<()> {
        let n = self.conn().execute(
            "UPDATE orders SET stop_price = ?3, est_price = ?3, detail = ?4, updated_at = ?5 \
             WHERE mode = ?1 AND order_ref = ?2",
            params![mode.as_str(), order_ref, price, detail, now()],
        )?;
        if n != 1 {
            bail!("no order {order_ref} in {mode}");
        }
        Ok(())
    }

    pub fn set_limit_price(
        &self,
        mode: Mode,
        order_ref: &str,
        price: f64,
        detail: &str,
    ) -> Result<()> {
        let n = self.conn().execute(
            "UPDATE orders SET limit_price = ?3, est_price = ?3, detail = ?4, updated_at = ?5 \
             WHERE mode = ?1 AND order_ref = ?2 AND order_type = 'LMT'",
            params![mode.as_str(), order_ref, price, detail, now()],
        )?;
        if n != 1 {
            bail!("no limit order {order_ref} in {mode}");
        }
        Ok(())
    }

    pub fn all_positions(&self, mode: Mode) -> Result<Vec<(String, String, f64)>> {
        let c = self.conn();
        let mut st = c.prepare(
            "SELECT strategy, symbol, shares FROM positions WHERE mode = ?1 AND shares != 0 ORDER BY strategy, symbol",
        )?;
        let rows = st.query_map([mode.as_str()], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn strategies_in(&self, mode: Mode, symbol: &str) -> Result<Vec<String>> {
        let c = self.conn();
        let mut st = c.prepare(
            "SELECT DISTINCT strategy FROM orders WHERE mode = ?1 AND symbol = ?2 \
             UNION SELECT strategy FROM positions WHERE mode = ?1 AND symbol = ?2 AND shares != 0",
        )?;
        let rows = st.query_map(params![mode.as_str(), symbol], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn set_halt(&self, strategy: &str, mode: Mode, reason: &str, detail: &str) -> Result<bool> {
        let c = self.conn();
        let n = c.execute(
            "UPDATE halts SET detail = ?4 WHERE strategy = ?1 AND mode = ?2 AND reason = ?3 AND cleared_at IS NULL",
            params![strategy, mode.as_str(), reason, detail],
        )?;
        if n > 0 {
            return Ok(false);
        }
        c.execute(
            "INSERT INTO halts (strategy, mode, reason, detail, since) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![strategy, mode.as_str(), reason, detail, now()],
        )?;
        Ok(true)
    }

    pub fn clear_halt(&self, strategy: &str, mode: Mode, reason: &str, by: &str) -> Result<usize> {
        Ok(self.conn().execute(
            "UPDATE halts SET cleared_at = ?4, cleared_by = ?5 \
             WHERE strategy = ?1 AND mode = ?2 AND reason = ?3 AND cleared_at IS NULL",
            params![strategy, mode.as_str(), reason, now(), by],
        )?)
    }

    pub fn halts(&self, strategy: Option<&str>, mode: Mode) -> Result<Vec<Halt>> {
        let c = self.conn();
        let mut st = c.prepare(
            "SELECT strategy, mode, reason, detail, since FROM halts \
             WHERE (?1 IS NULL OR strategy = ?1) AND mode = ?2 AND cleared_at IS NULL ORDER BY id",
        )?;
        let rows = st.query_map(params![strategy, mode.as_str()], |r| {
            Ok(Halt {
                strategy: r.get(0)?,
                mode: mode_of(r.get(1)?)?,
                reason: r.get(2)?,
                detail: r.get(3)?,
                since: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn charge_interest(
        &self,
        strategy: &str,
        mode: Mode,
        night: &str,
        rate: f64,
        amount_for: impl Fn(f64) -> f64,
    ) -> Result<f64> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        let cash: f64 = tx.query_row(
            "SELECT cash FROM books WHERE strategy = ?1 AND mode = ?2",
            params![strategy, mode.as_str()],
            |r| r.get(0),
        )?;
        let borrowed = (-cash).max(0.0);
        if borrowed <= 0.0 {
            return Ok(0.0);
        }
        let amount = amount_for(borrowed);
        let n = tx.execute(
            "INSERT OR IGNORE INTO interest (strategy, mode, night, borrowed, rate, amount, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![strategy, mode.as_str(), night, borrowed, rate, amount, now()],
        )?;
        if n == 0 {
            return Ok(0.0);
        }
        tx.execute(
            "UPDATE books SET cash = cash - ?3 WHERE strategy = ?1 AND mode = ?2",
            params![strategy, mode.as_str(), amount],
        )?;
        tx.commit()?;
        Ok(amount)
    }

    pub fn insert_order(&self, o: &NewOrder) -> Result<Insert> {
        self.insert_order_in(o, "regular", &o.session_day)
    }

    pub fn insert_order_in(&self, o: &NewOrder, session: &str, limit_day: &str) -> Result<Insert> {
        let t = now();
        let c = self.conn();
        let res = c.execute(
            "INSERT INTO orders (strategy, mode, version, order_ref, parent_ref, session_day, symbol, side, shares, \
             order_type, limit_price, stop_price, est_price, status, created_at, updated_at, session, limit_day) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, 'sending', ?14, ?14, ?15, ?16)",
            params![
                o.strategy,
                o.mode.as_str(),
                o.version,
                o.order_ref,
                o.parent_ref,
                o.session_day,
                o.symbol,
                o.side.as_str(),
                o.shares,
                o.order_type,
                o.limit_price,
                o.stop_price,
                o.est_price,
                t,
                session,
                limit_day
            ],
        );
        match res {
            Ok(_) => Ok(Insert::Inserted(c.last_insert_rowid())),
            Err(rusqlite::Error::SqliteFailure(e, _))
                if e.code == rusqlite::ErrorCode::ConstraintViolation =>
            {
                Ok(Insert::Duplicate)
            }
            Err(e) => Err(e.into()),
        }
    }

    pub fn update_order(
        &self,
        mode: Mode,
        order_ref: &str,
        status: &str,
        broker_order_id: Option<i64>,
        detail: &str,
    ) -> Result<()> {
        let n = self.conn().execute(
            "UPDATE orders SET status = ?3, broker_order_id = COALESCE(?4, broker_order_id), detail = ?5, updated_at = ?6 \
             WHERE mode = ?1 AND order_ref = ?2",
            params![mode.as_str(), order_ref, status, broker_order_id, detail, now()],
        )?;
        if n != 1 {
            bail!("no order {order_ref} in {mode}");
        }
        Ok(())
    }

    pub fn record_fill(&self, f: &Fill) -> Result<FillOutcome> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        let out = record_fill_in(&tx, f)?;
        if out == FillOutcome::Booked {
            tx.commit()?;
        }
        Ok(out)
    }

    pub fn record_manual_fill(
        &self,
        f: &Fill,
        strategy: &str,
        note: &str,
        change: (&str, &str, &str, &str),
    ) -> Result<FillOutcome> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        let out = record_fill_in(&tx, f)?;
        if out == FillOutcome::Booked {
            tx.execute(
                "INSERT INTO notes (strategy, mode, kind, ref, text, created_at) VALUES (?1, ?2, 'manual_fill', ?3, ?4, ?5)",
                params![strategy, f.mode.as_str(), f.order_ref, note, now()],
            )?;
            insert_change_in(&tx, change)?;
            tx.commit()?;
        }
        Ok(out)
    }
}

fn write_tx(c: &mut Connection) -> Result<rusqlite::Transaction<'_>> {
    match c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate) {
        Ok(tx) => Ok(tx),
        Err(rusqlite::Error::SqliteFailure(e, _))
            if matches!(
                e.code,
                rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked
            ) =>
        {
            bail!(
                "the store was busy (another writer held it for 5 seconds); nothing was written: try again"
            )
        }
        Err(e) => Err(e.into()),
    }
}

fn insert_change_in(tx: &rusqlite::Transaction<'_>, ch: (&str, &str, &str, &str)) -> Result<i64> {
    tx.execute(
        "INSERT INTO changes (what, before, after, by, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![ch.0, ch.1, ch.2, ch.3, now()],
    )?;
    Ok(tx.last_insert_rowid())
}

fn record_fill_in(tx: &rusqlite::Transaction<'_>, f: &Fill) -> Result<FillOutcome> {
    {
        let order = tx
            .query_row(
                &format!("SELECT {ORDER_COLS} FROM orders WHERE mode = ?1 AND order_ref = ?2"),
                params![f.mode.as_str(), f.order_ref],
                order_row,
            )
            .optional()?;
        let Some(order) = order else {
            return Ok(FillOutcome::UnknownOrder);
        };
        let (old_shares, old_avg): (f64, f64) = tx
            .query_row(
                "SELECT shares, avg_price FROM positions WHERE strategy = ?1 AND mode = ?2 AND symbol = ?3",
                params![order.strategy, f.mode.as_str(), f.symbol],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .unwrap_or((0.0, 0.0));
        let inserted = tx.execute(
            "INSERT OR IGNORE INTO fills (strategy, mode, version, order_ref, exec_id, symbol, side, shares, price, commission, filled_at, shares_before, avg_before, status_before) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            params![
                order.strategy,
                f.mode.as_str(),
                order.version,
                f.order_ref,
                f.exec_id,
                f.symbol,
                f.side.as_str(),
                f.shares,
                f.price,
                f.commission,
                f.filled_at,
                old_shares,
                old_avg,
                order.status
            ],
        )?;
        if inserted == 0 {
            return Ok(FillOutcome::AlreadyBooked);
        }
        let (new_shares, new_avg, cash_change) = match f.side {
            Side::Buy => {
                let n = old_shares + f.shares;
                let avg = if n != 0.0 {
                    (old_shares * old_avg + f.shares * f.price) / n
                } else {
                    0.0
                };
                (n, avg, -(f.shares * f.price) - f.commission)
            }
            Side::Sell => {
                let n = old_shares - f.shares;
                if n < -1e-9 {
                    return Ok(FillOutcome::WouldGoNegative { held: old_shares });
                }
                let avg = if n == 0.0 { 0.0 } else { old_avg };
                (n, avg, f.shares * f.price - f.commission)
            }
        };
        let t = now();
        tx.execute(
            "INSERT INTO positions (strategy, mode, symbol, shares, avg_price, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
             ON CONFLICT (strategy, mode, symbol) DO UPDATE SET shares = ?4, avg_price = ?5, updated_at = ?6",
            params![order.strategy, f.mode.as_str(), f.symbol, new_shares, new_avg, t],
        )?;
        let n = tx.execute(
            "UPDATE books SET cash = cash + ?3 WHERE strategy = ?1 AND mode = ?2",
            params![order.strategy, f.mode.as_str(), cash_change],
        )?;
        if n != 1 {
            bail!("fill for {} has no book in {}", order.strategy, f.mode);
        }
        let filled: f64 = tx.query_row(
            "SELECT COALESCE(SUM(shares), 0) FROM fills WHERE mode = ?1 AND order_ref = ?2",
            params![f.mode.as_str(), f.order_ref],
            |r| r.get(0),
        )?;
        let status = if filled + 1e-9 >= order.shares {
            "filled"
        } else {
            order.status.as_str()
        };
        tx.execute(
            "UPDATE orders SET status = ?3, updated_at = ?4 WHERE mode = ?1 AND order_ref = ?2",
            params![f.mode.as_str(), f.order_ref, status, t],
        )?;
        Ok(FillOutcome::Booked)
    }
}

fn fill_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Fill> {
    Ok(Fill {
        mode: mode_of(r.get(0)?)?,
        order_ref: r.get(1)?,
        exec_id: r.get(2)?,
        symbol: r.get(3)?,
        side: side_of(r.get(4)?)?,
        shares: r.get(5)?,
        price: r.get(6)?,
        commission: r.get(7)?,
        filled_at: r.get(8)?,
    })
}

impl Store {
    pub fn fills_for_symbol(&self, symbol: &str, include_live: bool) -> Result<Vec<Fill>> {
        let c = self.conn();
        let mut st = c.prepare(
            "SELECT mode, order_ref, exec_id, symbol, side, shares, price, commission, filled_at FROM fills \
             WHERE UPPER(symbol) = UPPER(?1) AND (?2 = 1 OR mode = 'paper') ORDER BY id",
        )?;
        let rows = st.query_map(params![symbol, include_live], fill_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn fills(&self, mode: Mode, order_ref: &str) -> Result<Vec<Fill>> {
        let c = self.conn();
        let mut st = c.prepare(
            "SELECT mode, order_ref, exec_id, symbol, side, shares, price, commission, filled_at FROM fills \
             WHERE mode = ?1 AND order_ref = ?2 ORDER BY id",
        )?;
        let rows = st.query_map(params![mode.as_str(), order_ref], fill_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn insert_skip(&self, s: &Skip) -> Result<()> {
        self.conn().execute(
            "INSERT INTO skips (strategy, mode, version, order_ref, symbol, side, shares, reason, detail, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                s.strategy,
                s.mode.as_str(),
                s.version,
                s.order_ref,
                s.symbol,
                s.side.as_str(),
                s.shares,
                s.reason.as_str(),
                s.detail,
                now()
            ],
        )?;
        Ok(())
    }

    pub fn skips(&self, strategy: &str, mode: Mode) -> Result<Vec<(String, String, String)>> {
        let c = self.conn();
        let mut st = c.prepare(
            "SELECT order_ref, reason, detail FROM skips WHERE strategy = ?1 AND mode = ?2 ORDER BY id",
        )?;
        let rows = st.query_map(params![strategy, mode.as_str()], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn insert_note(
        &self,
        strategy: &str,
        mode: Mode,
        kind: &str,
        r#ref: &str,
        text: &str,
    ) -> Result<()> {
        self.conn().execute(
            "INSERT INTO notes (strategy, mode, kind, ref, text, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![strategy, mode.as_str(), kind, r#ref, text, now()],
        )?;
        Ok(())
    }

    pub fn notes(&self, kind: &str, r#ref: Option<&str>) -> Result<Vec<Note>> {
        let c = self.conn();
        let mut st = c.prepare(
            "SELECT id, strategy, mode, kind, ref, text, created_at FROM notes \
             WHERE kind = ?1 AND (?2 IS NULL OR ref = ?2) ORDER BY id",
        )?;
        let rows = st.query_map(params![kind, r#ref], |r| {
            Ok(Note {
                id: r.get(0)?,
                strategy: r.get(1)?,
                mode: mode_of(r.get(2)?)?,
                kind: r.get(3)?,
                r#ref: r.get(4)?,
                text: r.get(5)?,
                created_at: r.get(6)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn screen_hash(&self) -> Result<Option<String>> {
        Ok(self
            .conn()
            .query_row("SELECT hash FROM screen_auth WHERE id = 1", [], |r| {
                r.get(0)
            })
            .optional()?)
    }

    pub fn screen_hash_set_at(&self) -> Result<Option<String>> {
        Ok(self
            .conn()
            .query_row("SELECT created_at FROM screen_auth WHERE id = 1", [], |r| {
                r.get(0)
            })
            .optional()?)
    }

    pub fn password_ever_set(&self) -> Result<bool> {
        Ok(self
            .conn()
            .query_row(
                "SELECT 1 FROM screen_marks WHERE key = 'password_ever_set'",
                [],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    pub fn setup_test(&self, name: &str) -> Result<Option<String>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT value FROM screen_marks WHERE key = ?1",
                params![format!("setup_test:{name}")],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn set_setup_test(&self, name: &str, value: Option<&str>) -> Result<()> {
        let key = format!("setup_test:{name}");
        match value {
            Some(v) => self.conn().execute(
                "INSERT INTO screen_marks (key, value, created_at) VALUES (?1, ?2, ?3) \
                 ON CONFLICT (key) DO UPDATE SET value = ?2, created_at = ?3",
                params![key, v, now()],
            )?,
            None => self
                .conn()
                .execute("DELETE FROM screen_marks WHERE key = ?1", params![key])?,
        };
        Ok(())
    }

    pub fn mark(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT value FROM screen_marks WHERE key = ?1",
                params![key],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn set_mark(&self, key: &str, value: Option<&str>) -> Result<()> {
        write_mark(&self.conn(), key, value)
    }

    pub fn set_mark_if<F>(&self, key: &str, value: Option<&str>, check: F) -> Result<bool>
    where
        F: FnOnce(Option<&str>) -> bool,
    {
        let mut c = self.conn();
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let cur: Option<String> = tx
            .query_row(
                "SELECT value FROM screen_marks WHERE key = ?1",
                params![key],
                |r| r.get(0),
            )
            .optional()?;
        if !check(cur.as_deref()) {
            return Ok(false);
        }
        write_mark(&tx, key, value)?;
        tx.commit()?;
        Ok(true)
    }

    pub fn run_serialized_marks<T, E, F, M>(
        &self,
        work: F,
        finish: M,
    ) -> std::result::Result<(T, MarkWarnings), E>
    where
        F: FnOnce() -> std::result::Result<T, E>,
        M: FnOnce(&T) -> MarkUpdate,
        E: From<String>,
    {
        let mut c = self.conn();
        let tx = c
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|e| {
                E::from(format!(
                    "the store could not be locked ({e:#}); nothing was changed"
                ))
            })?;
        let out = work()?;
        let upd = finish(&out);
        let mut warnings = vec![];
        if let Some((what, before, after, by)) = upd.change
            && let Err(e) = insert_change_in(&tx, (&what, &before, &after, &by))
        {
            warnings.push(("the change", format!("{e:#}")));
        }
        for (label, key, val) in upd.marks {
            if let Err(e) = write_mark(&tx, &key, val.as_deref()) {
                warnings.push((label, format!("{e:#}")));
            }
        }
        if let Err(e) = tx.commit() {
            warnings.push(("the store commit", format!("{e:#}")));
        }
        Ok((out, warnings))
    }

    pub fn set_screen_hash_once(&self, hash: &str, by: &str) -> Result<bool> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        let ever: Option<i64> = tx
            .query_row(
                "SELECT 1 FROM screen_marks WHERE key = 'password_ever_set'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        if ever.is_some() {
            return Ok(false);
        }
        let t = now();
        let n = tx.execute(
            "INSERT OR IGNORE INTO screen_auth (id, hash, created_at) VALUES (1, ?1, ?2)",
            params![hash, t],
        )?;
        if n != 1 {
            return Ok(false);
        }
        tx.execute(
            "INSERT OR IGNORE INTO screen_marks (key, value, created_at) VALUES ('password_ever_set', ?1, ?1)",
            params![t],
        )?;
        insert_change_in(&tx, ("password", "", "set on the first-run setup page", by))?;
        tx.commit()?;
        Ok(true)
    }

    pub fn replace_screen_hash(&self, hash: &str, how: &str, by: &str) -> Result<()> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        let t = now();
        tx.execute(
            "INSERT INTO screen_auth (id, hash, created_at) VALUES (1, ?1, ?2) \
             ON CONFLICT (id) DO UPDATE SET hash = ?1, created_at = ?2",
            params![hash, t],
        )?;
        tx.execute(
            "INSERT OR IGNORE INTO screen_marks (key, value, created_at) VALUES ('password_ever_set', ?1, ?1)",
            params![t],
        )?;
        tx.execute(
            "DELETE FROM screen_marks WHERE key LIKE ?1",
            params![SESSION_LIKE],
        )?;
        insert_change_in(&tx, ("password", "", how, by))?;
        tx.commit()?;
        Ok(())
    }

    pub fn session_add(&self, s: &SessionRow, now: &str, max: usize) -> Result<()> {
        let mut c = self.conn();
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        prune_sessions_in(&tx, now, &s.password)?;
        let mut keys: Vec<(String, String)> = {
            let mut st = tx.prepare(
                "SELECT key, created_at FROM screen_marks WHERE key LIKE ?1 ORDER BY created_at, key",
            )?;
            st.query_map(params![SESSION_LIKE], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?
        };
        while keys.len() >= max.max(1) {
            let (k, _) = keys.remove(0);
            tx.execute("DELETE FROM screen_marks WHERE key = ?1", params![k])?;
        }
        tx.execute(
            "INSERT INTO screen_marks (key, value, created_at) VALUES (?1, ?2, ?3) \
             ON CONFLICT (key) DO UPDATE SET value = ?2, created_at = ?3",
            params![
                format!("{SESSION_PREFIX}{}", s.key_hash),
                serde_json::json!({"ends": s.ends, "password": s.password}).to_string(),
                s.started
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn session(&self, key_hash: &str) -> Result<Option<SessionRow>> {
        let row: Option<(String, String)> = self
            .conn()
            .query_row(
                "SELECT value, created_at FROM screen_marks WHERE key = ?1",
                params![format!("{SESSION_PREFIX}{key_hash}")],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        Ok(row.map(|(value, started)| session_row(key_hash, &value, started)))
    }

    pub fn session_end(&self, key_hash: &str) -> Result<()> {
        self.conn().execute(
            "DELETE FROM screen_marks WHERE key = ?1",
            params![format!("{SESSION_PREFIX}{key_hash}")],
        )?;
        Ok(())
    }

    pub fn sessions_end_all(&self) -> Result<usize> {
        Ok(self.conn().execute(
            "DELETE FROM screen_marks WHERE key LIKE ?1",
            params![SESSION_LIKE],
        )?)
    }

    pub fn sessions_prune(&self, now: &str, password: &str) -> Result<usize> {
        let mut c = self.conn();
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let n = prune_sessions_in(&tx, now, password)?;
        tx.commit()?;
        Ok(n)
    }

    pub fn insert_change(&self, what: &str, before: &str, after: &str, by: &str) -> Result<i64> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        let id = insert_change_in(&tx, (what, before, after, by))?;
        tx.commit()?;
        Ok(id)
    }

    pub fn limit_settings(&self) -> Result<Vec<(String, String, String, String)>> {
        let c = self.conn();
        let mut st =
            c.prepare("SELECT key, value, set_by, set_at FROM limit_settings ORDER BY key")?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn seed_limit_settings(
        &self,
        rows: &[(String, String)],
        from: &str,
    ) -> Result<Vec<String>> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        let mut out = vec![];
        let t = now();
        for (k, v) in rows {
            let n = tx.execute(
                "INSERT OR IGNORE INTO limit_settings (key, value, set_by, set_at) VALUES (?1, ?2, ?3, ?4)",
                params![k, v, from, t],
            )?;
            if n == 1 {
                insert_change_in(&tx, ("settings_seeded", "", &format!("{k} = {v}"), from))?;
                out.push(k.clone());
            }
        }
        tx.commit()?;
        Ok(out)
    }

    pub fn set_limit_settings(
        &self,
        rows: &[(String, String, String, String, String)],
        by: &str,
    ) -> Result<()> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        let t = now();
        for (k, v, what, before, after) in rows {
            tx.execute(
                "INSERT INTO limit_settings (key, value, set_by, set_at) VALUES (?1, ?2, ?3, ?4) \
                 ON CONFLICT (key) DO UPDATE SET value = ?2, set_by = ?3, set_at = ?4",
                params![k, v, by, t],
            )?;
            insert_change_in(&tx, (what, before, after, by))?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn save_last_good(&self, name: &str, text: &str) -> Result<()> {
        self.conn().execute(
            "INSERT INTO last_good (name, text, saved_at) VALUES (?1, ?2, ?3) \
             ON CONFLICT (name) DO UPDATE SET text = ?2, saved_at = ?3 WHERE last_good.text != ?2",
            params![name, text, now()],
        )?;
        Ok(())
    }

    pub fn last_good(&self, name: &str) -> Result<Option<(String, String)>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT text, saved_at FROM last_good WHERE name = ?1",
                params![name],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    }

    pub fn probe_write(&self) -> Result<()> {
        self.conn().execute(
            "INSERT INTO host_state (strategy, mode, key, value, updated_at) VALUES ('engine', 'paper', 'write_probe', ?1, ?1) \
             ON CONFLICT (strategy, mode, key) DO UPDATE SET value = ?1, updated_at = ?1",
            params![now()],
        )?;
        Ok(())
    }

    pub fn add_allowance(
        &self,
        strategy: &str,
        mode: Mode,
        symbol: &str,
        expires_at: &str,
        at: chrono::DateTime<chrono::Utc>,
        change: (&str, &str, &str, &str),
    ) -> Result<i64> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        let t = now();
        let sym = symbol.to_ascii_uppercase();
        let open: Option<i64> = tx
            .query_row(
                "SELECT id FROM allowances WHERE strategy = ?1 AND mode = ?2 AND symbol = ?3 AND used_at IS NULL AND revoked_at IS NULL AND (expires_at IS NULL OR expires_at > ?4) LIMIT 1",
                params![strategy, mode.as_str(), sym, stamp(at)],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(id) = open {
            bail!("{strategy} already has an open allowance for {sym} (id {id})");
        }
        tx.execute(
            "INSERT INTO allowances (strategy, mode, symbol, created_at, expires_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![strategy, mode.as_str(), sym, t, expires_at],
        )?;
        let id = tx.last_insert_rowid();
        let after = change.2.replace("{id}", &id.to_string());
        insert_change_in(&tx, (change.0, change.1, &after, change.3))?;
        tx.commit()?;
        Ok(id)
    }

    pub fn revoke_allowance(&self, id: i64, why: &str, by: &str) -> Result<bool> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        let t = now();
        let n = tx.execute(
            "UPDATE allowances SET revoked_at = ?2 WHERE id = ?1 AND used_at IS NULL AND revoked_at IS NULL",
            params![id, t],
        )?;
        if n == 1 {
            insert_change_in(
                &tx,
                ("allowance", &format!("allowance id {id} open"), why, by),
            )?;
            tx.commit()?;
        }
        Ok(n == 1)
    }

    pub fn open_allowance(
        &self,
        strategy: &str,
        mode: Mode,
        symbol: &str,
        at: chrono::DateTime<chrono::Utc>,
    ) -> Result<Option<i64>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT id FROM allowances WHERE strategy = ?1 AND mode = ?2 AND symbol = ?3 AND used_at IS NULL AND revoked_at IS NULL AND (expires_at IS NULL OR expires_at > ?4) ORDER BY id LIMIT 1",
                params![strategy, mode.as_str(), symbol.to_ascii_uppercase(), stamp(at)],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn manual_fill_candidates(&self, mode: Mode) -> Result<Vec<OrderRow>> {
        let c = self.conn();
        let mut st = c.prepare(&format!(
            "SELECT {ORDER_COLS} FROM orders o WHERE o.mode = ?1 \
             AND ((o.order_type != 'STP' AND o.status IN ('gone', 'unknown', 'filled', 'cancelled')) \
                  OR (o.order_type = 'STP' AND ?1 = 'live' AND o.status IN ('gone', 'unknown', 'filled'))) \
             AND COALESCE((SELECT SUM(f.shares) FROM fills f WHERE f.mode = o.mode AND f.order_ref = o.order_ref), 0) < o.shares \
             ORDER BY o.id DESC LIMIT 50"
        ))?;
        let rows = st.query_map(params![mode.as_str()], order_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn take_back_manual_fill(
        &self,
        mode: Mode,
        exec_id: &str,
        why: &str,
        by: &str,
        later_allowed: bool,
    ) -> Result<String> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        type Row = (
            i64,
            String,
            String,
            String,
            String,
            f64,
            f64,
            f64,
            String,
            Option<f64>,
            Option<f64>,
            Option<String>,
        );
        let row: Option<Row> = tx
            .query_row(
                "SELECT id, strategy, order_ref, symbol, side, shares, price, commission, filled_at, shares_before, avg_before, status_before \
                 FROM fills WHERE mode = ?1 AND exec_id = ?2",
                params![mode.as_str(), exec_id],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                        r.get(7)?,
                        r.get(8)?,
                        r.get(9)?,
                        r.get(10)?,
                        r.get(11)?,
                    ))
                },
            )
            .optional()?;
        let Some((
            id,
            strategy,
            order_ref,
            symbol,
            side,
            shares,
            price,
            commission,
            filled_at,
            sb,
            ab,
            stb,
        )) = row
        else {
            bail!("no fill {exec_id} in the {mode} store");
        };
        if !exec_id.starts_with("manual-") {
            bail!(
                "{exec_id} came from the broker, not from a hand; only a fill booked by hand can be taken back"
            );
        }
        let (Some(sb), Some(ab), Some(stb)) = (sb, ab, stb) else {
            bail!(
                "{exec_id} was booked before fills kept what they found; it cannot be taken back exactly"
            );
        };
        let latest: i64 = tx.query_row(
            "SELECT MAX(id) FROM fills WHERE strategy = ?1 AND mode = ?2 AND symbol = ?3",
            params![strategy, mode.as_str(), symbol],
            |r| r.get(0),
        )?;
        let mut later: Vec<(i64, String, f64, f64)> = vec![];
        if latest != id {
            if !later_allowed {
                bail!(
                    "a later {symbol} fill of the {strategy} book was booked after {exec_id}, and the session it was booked on has closed; it cannot be taken back here"
                );
            }
            let mut st = tx.prepare(
                "SELECT id, side, shares, price FROM fills WHERE strategy = ?1 AND mode = ?2 AND symbol = ?3 AND id > ?4 ORDER BY id",
            )?;
            later = st
                .query_map(params![strategy, mode.as_str(), symbol, id], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                })?
                .collect::<rusqlite::Result<_>>()?;
        }
        let (mut sh, mut avg) = (sb, ab);
        for (lid, lside, lsh, lpx) in &later {
            tx.execute(
                "UPDATE fills SET shares_before = ?2, avg_before = ?3 WHERE id = ?1",
                params![lid, sh, avg],
            )?;
            if lside == "BUY" {
                let n = sh + lsh;
                avg = if n != 0.0 {
                    (sh * avg + lsh * lpx) / n
                } else {
                    0.0
                };
                sh = n;
            } else {
                let n = sh - lsh;
                if n < -1e-9 {
                    bail!(
                        "without {exec_id}, a later sell of {lsh} {symbol} would sell shares the {strategy} book did not hold; it cannot be taken back"
                    );
                }
                avg = if n == 0.0 { 0.0 } else { avg };
                sh = n;
            }
        }
        let cash_back = if side == "BUY" {
            shares * price + commission
        } else {
            -(shares * price) + commission
        };
        let t = now();
        tx.execute(
            "UPDATE positions SET shares = ?4, avg_price = ?5, updated_at = ?6 WHERE strategy = ?1 AND mode = ?2 AND symbol = ?3",
            params![strategy, mode.as_str(), symbol, sh, avg, t],
        )?;
        tx.execute(
            "UPDATE books SET cash = cash + ?3 WHERE strategy = ?1 AND mode = ?2",
            params![strategy, mode.as_str(), cash_back],
        )?;
        tx.execute(
            "UPDATE orders SET status = ?3, updated_at = ?4 WHERE mode = ?1 AND order_ref = ?2",
            params![mode.as_str(), order_ref, stb, t],
        )?;
        tx.execute(
            "INSERT INTO fills_taken_back (fill_id, strategy, mode, order_ref, exec_id, symbol, side, shares, price, commission, filled_at, taken_back_by, why, taken_back_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            params![id, strategy, mode.as_str(), order_ref, exec_id, symbol, side, shares, price, commission, filled_at, by, why, t],
        )?;
        tx.execute("DELETE FROM fills WHERE id = ?1", params![id])?;
        let words = format!(
            "{order_ref}: took back {side} {shares} {symbol} at ${price} commission ${commission} filled {filled_at} ({exec_id}); {strategy} now {sh} shares. Why: {why}"
        );
        insert_change_in(
            &tx,
            (
                "manual_fill_taken_back",
                &format!("{exec_id} booked"),
                &words,
                by,
            ),
        )?;
        tx.commit()?;
        Ok(words)
    }

    pub fn manual_fill_booked_at(&self, exec_id: &str) -> Result<Option<String>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT created_at FROM changes WHERE what = 'manual_fill' AND after LIKE ?1 ORDER BY id DESC LIMIT 1",
                params![format!("%({exec_id})%")],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn use_allowance(&self, id: i64, order_ref: &str) -> Result<bool> {
        let n = self.conn().execute(
            "UPDATE allowances SET used_ref = ?2, used_at = ?3 WHERE id = ?1 AND used_at IS NULL",
            params![id, order_ref, now()],
        )?;
        Ok(n == 1)
    }

    pub fn set_book_money(
        &self,
        strategy: &str,
        mode: Mode,
        money: f64,
        by: &str,
    ) -> Result<(f64, f64)> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        let (old, cash): (f64, f64) = tx
            .query_row(
                "SELECT money, cash FROM books WHERE strategy = ?1 AND mode = ?2",
                params![strategy, mode.as_str()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .with_context(|| format!("{strategy} has no {mode} book"))?;
        let new_cash = cash + (money - old);
        if new_cash < -1e-9 {
            bail!(
                "{strategy}'s money cannot go to ${money:.2}: its cash would be ${new_cash:.2}, below zero (${:.2} is invested); nothing changed",
                old - cash
            );
        }
        tx.execute(
            "UPDATE books SET money = ?3, cash = cash + (?3 - money) WHERE strategy = ?1 AND mode = ?2",
            params![strategy, mode.as_str(), money],
        )?;
        insert_change_in(
            &tx,
            (
                "me_money",
                &format!("{strategy} {mode} money ${old:.2}"),
                &format!(
                    "{strategy} {mode} money ${money:.2} (cash moved by ${:.2})",
                    money - old
                ),
                by,
            ),
        )?;
        tx.commit()?;
        Ok((old, money))
    }

    pub fn reset_paper_books(
        &self,
        day: &str,
        resets: &[BookReset],
        why: &str,
        by: &str,
    ) -> Result<()> {
        let mut c = self.conn();
        let tx = write_tx(&mut c)?;
        let done: i64 = tx.query_row(
            "SELECT COUNT(*) FROM notes WHERE kind = ?1 AND ref = ?2",
            params![BOOKS_RESET, day],
            |r| r.get(0),
        )?;
        if done > 0 {
            bail!("the paper books were already reset on {day}; nothing written");
        }
        for b in resets {
            let (money, cash): (f64, f64) = tx
                .query_row(
                    "SELECT money, cash FROM books WHERE strategy = ?1 AND mode = 'paper'",
                    params![b.strategy],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?
                .with_context(|| format!("{} has no paper book", b.strategy))?;
            let held: Vec<(String, f64, f64)> = {
                let mut st = tx.prepare(
                    "SELECT symbol, shares, avg_price FROM positions WHERE strategy = ?1 AND mode = 'paper' AND shares != 0 ORDER BY symbol",
                )?;
                st.query_map(params![b.strategy], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })?
                .collect::<rusqlite::Result<_>>()?
            };
            let read: Vec<(String, f64, f64)> = b
                .held
                .iter()
                .map(|p| (p.symbol.clone(), p.shares, p.avg_price))
                .collect();
            if (money - b.money).abs() > 1e-9 || (cash - b.cash).abs() > 1e-9 || held != read {
                bail!(
                    "the {} book changed after it was read; nothing written",
                    b.strategy
                );
            }
            tx.execute(
                "UPDATE positions SET shares = 0, avg_price = 0, updated_at = ?2 WHERE strategy = ?1 AND mode = 'paper' AND shares != 0",
                params![b.strategy, now()],
            )?;
            tx.execute(
                "UPDATE books SET cash = money WHERE strategy = ?1 AND mode = 'paper'",
                params![b.strategy],
            )?;
            let words = b.held_words();
            let before = format!("{} paper: {words}, cash ${cash:.2}", b.strategy);
            let after = format!(
                "{} paper: holds nothing, cash ${money:.2} (its money). {why}",
                b.strategy
            );
            insert_change_in(&tx, (BOOKS_RESET, &before, &after, by))?;
            let text = serde_json::json!({
                "before": {"cash": cash, "money": money, "held": b.held.iter().map(|p| serde_json::json!({"symbol": p.symbol, "shares": p.shares, "avg_price": p.avg_price})).collect::<Vec<_>>()},
                "after": {"cash": money, "money": money, "held": []},
                "why": why,
                "by": by,
            });
            tx.execute(
                "INSERT INTO notes (strategy, mode, kind, ref, text, created_at) VALUES (?1, 'paper', ?2, ?3, ?4, ?5)",
                params![b.strategy, BOOKS_RESET, day, text.to_string(), now()],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn query_json(
        &self,
        sql: &str,
        args: &[&dyn rusqlite::ToSql],
    ) -> Result<Vec<serde_json::Map<String, serde_json::Value>>> {
        let t = sql.trim_start().to_ascii_lowercase();
        if !(t.starts_with("select") || t.starts_with("with")) || sql.contains(';') {
            bail!("only one SELECT may be read this way");
        }
        let c = self.conn();
        let mut st = c.prepare(sql)?;
        if !st.readonly() {
            bail!("only a read may be run this way");
        }
        let names: Vec<String> = st.column_names().iter().map(|s| s.to_string()).collect();
        let rows = st.query_map(args, |r| {
            let mut m = serde_json::Map::new();
            for (i, n) in names.iter().enumerate() {
                use rusqlite::types::ValueRef;
                let v = match r.get_ref(i)? {
                    ValueRef::Null => serde_json::Value::Null,
                    ValueRef::Integer(x) => x.into(),
                    ValueRef::Real(x) => serde_json::Number::from_f64(x)
                        .map(serde_json::Value::Number)
                        .unwrap_or(serde_json::Value::Null),
                    ValueRef::Text(t) => String::from_utf8_lossy(t).into_owned().into(),
                    ValueRef::Blob(_) => "(blob)".into(),
                };
                m.insert(n.clone(), v);
            }
            Ok(m)
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    #[doc(hidden)]
    pub fn refuse_writes_for_tests(&self, on: bool) -> Result<()> {
        self.conn()
            .pragma_update(None, "query_only", if on { "ON" } else { "OFF" })?;
        Ok(())
    }

    #[doc(hidden)]
    pub fn hold_lock_for_tests(&self, f: impl FnOnce()) {
        let _c = self.conn();
        f();
    }

    pub fn count(&self, table: &str) -> Result<i64> {
        const TABLES: &[&str] = &[
            "books",
            "positions",
            "orders",
            "fills",
            "skips",
            "notes",
            "runs",
            "halts",
            "interest",
            "changes",
            "allowances",
            "limit_settings",
            "fills_taken_back",
            "drawings",
            "drawing_changes",
            "watchlists",
            "watchlist_items",
            "news_items",
            "news_sources",
            "chat_conversations",
            "chat_messages",
            "chat_tool_calls",
            "claude_usage",
            "ticket_drafts",
            "chat_settings",
            "kalshi_orders",
            "kalshi_fills",
            "kalshi_stops",
            "book_adjustments",
            "reconcile_orders",
            "reconcile_fills",
        ];
        if !TABLES.contains(&table) {
            bail!("no table {table}");
        }
        Ok(self
            .conn()
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))?)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DrawingRow {
    pub id: i64,
    pub symbol: String,
    pub timeframe: String,
    pub kind: String,
    pub points: String,
    pub text: String,
    pub author: String,
    pub watch_id: Option<i64>,
    pub created_at: String,
    pub updated_at: String,
    pub hidden: bool,
}

const DRAWING_COLS: &str =
    "id, symbol, timeframe, kind, points, text, author, watch_id, created_at, updated_at, hidden";

fn drawing_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<DrawingRow> {
    Ok(DrawingRow {
        id: r.get(0)?,
        symbol: r.get(1)?,
        timeframe: r.get(2)?,
        kind: r.get(3)?,
        points: r.get(4)?,
        text: r.get(5)?,
        author: r.get(6)?,
        watch_id: r.get(7)?,
        created_at: r.get(8)?,
        updated_at: r.get(9)?,
        hidden: r.get::<_, i64>(10)? != 0,
    })
}

fn drawing_words(d: &DrawingRow) -> String {
    format!(
        "{} {} {} by {}: points {} text {:?}",
        d.symbol, d.timeframe, d.kind, d.author, d.points, d.text
    )
}

impl Store {
    pub fn drawings(&self, symbol: &str, timeframe: Option<&str>) -> Result<Vec<DrawingRow>> {
        let c = self.conn();
        let mut st = c.prepare(&format!(
            "SELECT {DRAWING_COLS} FROM drawings WHERE symbol = ?1 AND (?2 IS NULL OR timeframe = ?2) AND deleted_at IS NULL ORDER BY id"
        ))?;
        let rows = st.query_map(params![symbol, timeframe], drawing_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn drawing(&self, id: i64) -> Result<Option<DrawingRow>> {
        Ok(self
            .conn()
            .query_row(
                &format!(
                    "SELECT {DRAWING_COLS} FROM drawings WHERE id = ?1 AND deleted_at IS NULL"
                ),
                params![id],
                drawing_row,
            )
            .optional()?)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn add_drawing(
        &self,
        symbol: &str,
        timeframe: &str,
        kind: &str,
        points: &str,
        text: &str,
        author: &str,
        cap: usize,
    ) -> Result<DrawingRow> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        let n: i64 = tx.query_row(
            "SELECT COUNT(*) FROM drawings WHERE symbol = ?1 AND deleted_at IS NULL",
            params![symbol],
            |r| r.get(0),
        )?;
        if n as usize >= cap {
            bail!(
                "{symbol} already has {n} drawings, the most it may have ({cap}); delete one first"
            );
        }
        let t = now();
        tx.execute(
            "INSERT INTO drawings (symbol, timeframe, kind, points, text, author, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
            params![symbol, timeframe, kind, points, text, author, t],
        )?;
        let id = tx.last_insert_rowid();
        let row = tx.query_row(
            &format!("SELECT {DRAWING_COLS} FROM drawings WHERE id = ?1"),
            params![id],
            drawing_row,
        )?;
        tx.execute(
            "INSERT INTO drawing_changes (drawing_id, action, before, after, by, created_at) VALUES (?1, 'create', '', ?2, ?3, ?4)",
            params![id, drawing_words(&row), author, t],
        )?;
        tx.commit()?;
        Ok(row)
    }

    pub fn edit_drawing(&self, id: i64, points: &str, text: &str, by: &str) -> Result<DrawingRow> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        let before = tx
            .query_row(
                &format!(
                    "SELECT {DRAWING_COLS} FROM drawings WHERE id = ?1 AND deleted_at IS NULL"
                ),
                params![id],
                drawing_row,
            )
            .optional()?
            .with_context(|| format!("no drawing {id}"))?;
        if before.author != by {
            bail!(
                "drawing {id} is {}'s; only its author changes it",
                named(&before.author)
            );
        }
        let t = now();
        tx.execute(
            "UPDATE drawings SET points = ?2, text = ?3, updated_at = ?4 WHERE id = ?1",
            params![id, points, text, t],
        )?;
        let after = tx.query_row(
            &format!("SELECT {DRAWING_COLS} FROM drawings WHERE id = ?1"),
            params![id],
            drawing_row,
        )?;
        tx.execute(
            "INSERT INTO drawing_changes (drawing_id, action, before, after, by, created_at) VALUES (?1, 'edit', ?2, ?3, ?4, ?5)",
            params![id, drawing_words(&before), drawing_words(&after), by, t],
        )?;
        tx.commit()?;
        Ok(after)
    }

    pub fn delete_drawing(&self, id: i64, by: &str) -> Result<()> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        let before = tx
            .query_row(
                &format!(
                    "SELECT {DRAWING_COLS} FROM drawings WHERE id = ?1 AND deleted_at IS NULL"
                ),
                params![id],
                drawing_row,
            )
            .optional()?
            .with_context(|| format!("no drawing {id}"))?;
        if before.author != by && by != JESZIE {
            bail!(
                "drawing {id} is {}'s; only its author or the user deletes it",
                named(&before.author)
            );
        }
        let t = now();
        tx.execute(
            "UPDATE drawings SET deleted_at = ?2, updated_at = ?2 WHERE id = ?1",
            params![id, t],
        )?;
        tx.execute(
            "INSERT INTO drawing_changes (drawing_id, action, before, after, by, created_at) VALUES (?1, 'delete', ?2, '', ?3, ?4)",
            params![id, drawing_words(&before), by, t],
        )?;
        tx.commit()?;
        Ok(())
    }
}

pub const JESZIE: &str = "jeszie";

/// An author in words.
fn named(author: &str) -> &str {
    if author == JESZIE { "the user" } else { author }
}

impl Store {
    pub fn set_drawing_hidden(&self, id: i64, hidden: bool, by: &str) -> Result<DrawingRow> {
        if by != JESZIE {
            bail!("only the user hides or shows a drawing");
        }
        let mut c = self.conn();
        let tx = c.transaction()?;
        let before = tx
            .query_row(
                &format!(
                    "SELECT {DRAWING_COLS} FROM drawings WHERE id = ?1 AND deleted_at IS NULL"
                ),
                params![id],
                drawing_row,
            )
            .optional()?
            .with_context(|| format!("no drawing {id}"))?;
        let t = now();
        tx.execute(
            "UPDATE drawings SET hidden = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, hidden as i64, t],
        )?;
        tx.execute(
            "INSERT INTO drawing_changes (drawing_id, action, before, after, by, created_at) VALUES (?1, 'edit', ?2, ?3, ?4, ?5)",
            params![id, format!("{} ({})", drawing_words(&before), if before.hidden { "hidden" } else { "shown" }), if hidden { "hidden" } else { "shown" }, by, t],
        )?;
        let row = tx.query_row(
            &format!("SELECT {DRAWING_COLS} FROM drawings WHERE id = ?1"),
            params![id],
            drawing_row,
        )?;
        tx.commit()?;
        Ok(row)
    }
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Watchlist {
    pub id: i64,
    pub name: String,
    pub created_by: String,
    pub updated_at: String,
    pub items: Vec<WatchItem>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct WatchItem {
    pub symbol: String,
    pub kind: String,
    pub added_by: String,
    pub added_at: String,
}

pub const WATCHLISTS_MAX: usize = 20;
pub const WATCH_ITEMS_MAX: usize = 50;
pub const WATCH_KINDS: &[&str] = &[
    "stock",
    "fund",
    "stock or fund",
    "option",
    "future",
    "other",
];

impl Store {
    pub fn watchlists(&self) -> Result<Vec<Watchlist>> {
        let c = self.conn();
        let mut st = c.prepare(
            "SELECT id, name, created_by, updated_at FROM watchlists WHERE deleted_at IS NULL ORDER BY id",
        )?;
        let mut lists: Vec<Watchlist> = st
            .query_map([], |r| {
                Ok(Watchlist {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    created_by: r.get(2)?,
                    updated_at: r.get(3)?,
                    items: vec![],
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        let mut it = c.prepare(
            "SELECT symbol, kind, added_by, added_at FROM watchlist_items WHERE watchlist_id = ?1 ORDER BY position, symbol",
        )?;
        for l in &mut lists {
            l.items = it
                .query_map(params![l.id], |r| {
                    Ok(WatchItem {
                        symbol: r.get(0)?,
                        kind: r.get(1)?,
                        added_by: r.get(2)?,
                        added_at: r.get(3)?,
                    })
                })?
                .collect::<rusqlite::Result<_>>()?;
        }
        Ok(lists)
    }

    pub fn watchlist(&self, id: i64) -> Result<Option<Watchlist>> {
        Ok(self.watchlists()?.into_iter().find(|l| l.id == id))
    }

    pub fn create_watchlist(&self, name: &str, by: &str) -> Result<Watchlist> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        let n: i64 = tx.query_row(
            "SELECT COUNT(*) FROM watchlists WHERE deleted_at IS NULL",
            [],
            |r| r.get(0),
        )?;
        if n as usize >= WATCHLISTS_MAX {
            bail!(
                "there are {n} watchlists, the most there may be ({WATCHLISTS_MAX}); delete one first"
            );
        }
        let taken: i64 = tx.query_row(
            "SELECT COUNT(*) FROM watchlists WHERE deleted_at IS NULL AND name = ?1",
            params![name],
            |r| r.get(0),
        )?;
        if taken > 0 {
            bail!("there is already a watchlist named {name:?}");
        }
        let t = now();
        tx.execute(
            "INSERT INTO watchlists (name, created_by, created_at, updated_at) VALUES (?1, ?2, ?3, ?3)",
            params![name, by, t],
        )?;
        let id = tx.last_insert_rowid();
        tx.commit()?;
        drop(c);
        self.watchlist(id)?.context("the new watchlist")
    }

    pub fn delete_watchlist(&self, id: i64) -> Result<bool> {
        let list = self.watchlist(id)?;
        let t = now();
        let mut c = self.conn();
        let tx = c.transaction()?;
        let gone = tx.execute(
            "UPDATE watchlists SET deleted_at = ?2, updated_at = ?2 WHERE id = ?1 AND deleted_at IS NULL",
            params![id, t],
        )? == 1;
        for i in list.iter().flat_map(|l| &l.items) {
            picks::follow_pick(&tx, &picks::plain(&i.symbol, "", &t), "removed")?;
        }
        tx.commit()?;
        Ok(gone)
    }

    pub fn add_watch_item(&self, id: i64, symbol: &str, kind: &str, by: &str) -> Result<Watchlist> {
        if !WATCH_KINDS.contains(&kind) {
            bail!("{kind:?} is not a kind: stock, fund, option, future or other");
        }
        let mut c = self.conn();
        let tx = c.transaction()?;
        let live: i64 = tx.query_row(
            "SELECT COUNT(*) FROM watchlists WHERE id = ?1 AND deleted_at IS NULL",
            params![id],
            |r| r.get(0),
        )?;
        if live == 0 {
            bail!("no watchlist {id}");
        }
        let (n, last): (i64, i64) = tx.query_row(
            "SELECT COUNT(*), COALESCE(MAX(position), 0) FROM watchlist_items WHERE watchlist_id = ?1",
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let there: i64 = tx.query_row(
            "SELECT COUNT(*) FROM watchlist_items WHERE watchlist_id = ?1 AND symbol = ?2",
            params![id, symbol],
            |r| r.get(0),
        )?;
        let t = now();
        if there > 0 {
            tx.execute(
                "UPDATE watchlist_items SET kind = ?3 WHERE watchlist_id = ?1 AND symbol = ?2",
                params![id, symbol, kind],
            )?;
        } else {
            if n as usize >= WATCH_ITEMS_MAX {
                bail!("the list has {n} symbols, the most it may have ({WATCH_ITEMS_MAX})");
            }
            tx.execute(
                "INSERT INTO watchlist_items (watchlist_id, symbol, kind, position, added_by, added_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![id, symbol, kind, last + 1, by, t],
            )?;
            picks::follow_pick(&tx, &picks::plain(symbol, by, &t), "")?;
        }
        tx.execute(
            "UPDATE watchlists SET updated_at = ?2 WHERE id = ?1",
            params![id, t],
        )?;
        tx.commit()?;
        drop(c);
        self.watchlist(id)?.context("the watchlist")
    }

    pub fn remove_watch_item(&self, id: i64, symbol: &str) -> Result<Watchlist> {
        {
            let c = self.conn();
            let t = now();
            c.execute(
                "DELETE FROM watchlist_items WHERE watchlist_id = ?1 AND symbol = ?2",
                params![id, symbol],
            )?;
            c.execute(
                "UPDATE watchlists SET updated_at = ?2 WHERE id = ?1",
                params![id, t],
            )?;
            picks::follow_pick(&c, &picks::plain(symbol, "", &t), "removed")?;
        }
        self.watchlist(id)?
            .with_context(|| format!("no watchlist {id}"))
    }
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct NewsRow {
    pub id: i64,
    pub published_at: String,
    pub source: String,
    pub headline: String,
    pub link: Option<String>,
    pub symbols: Vec<String>,
    pub topics: Vec<String>,
}

pub struct NewNews<'a> {
    pub key: &'a str,
    pub published_at: &'a str,
    pub source: &'a str,
    pub headline: &'a str,
    pub link: Option<&'a str>,
    pub symbols: &'a [String],
    pub topics: &'a [String],
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct NewsSource {
    pub code: String,
    pub name: String,
    pub kind: String,
    pub terms: String,
    pub state: String,
    pub detail: String,
    pub last_ok: Option<String>,
    pub checked_at: String,
    pub items: i64,
}

pub const NEWS_KEEP_DAYS: i64 = 30;
pub const SCREEN_ONLY: &[&str] = &["ALPACA"];

pub fn is_screen_only_source(source: &str) -> bool {
    let s = source.trim();
    SCREEN_ONLY.iter().any(|only| s.eq_ignore_ascii_case(only))
}

fn csv_list(s: &str) -> Vec<String> {
    s.split(',')
        .filter(|x| !x.is_empty())
        .map(str::to_string)
        .collect()
}

fn csv_of(v: &[String]) -> String {
    format!(",{},", v.join(","))
}

pub const NEWS_PER_READ: usize = 300;

pub const NEWS_PIECE: usize = 500;
pub const NEWS_COUNT_MOST: usize = 50_000;
const _: () = assert!(NEWS_COUNT_MOST.is_multiple_of(NEWS_PIECE));
pub const GIVE_WAY_MOST: std::time::Duration = std::time::Duration::from_millis(50);

#[derive(Debug, Clone, Default, PartialEq)]
pub struct NewsBrief {
    pub id: i64,
    pub key: String,
    pub source: String,
    pub published_at: String,
    pub headline: String,
    pub link: Option<String>,
    pub symbols: String,
}

pub const NEWS_OF_PIECE_SQL: &str = "SELECT id, key, source, published_at, headline, link, symbols FROM news_items WHERE key > ?1 AND key < ?2 AND +source = ?3 ORDER BY key LIMIT ?4";
pub const NEWS_OF_DELETE_SQL: &str = "DELETE FROM news_items WHERE id IN (SELECT id FROM news_items WHERE key > ?1 AND key < ?2 AND +source = ?3 ORDER BY key LIMIT ?4)";
pub const NEWS_AT_TIME_SQL: &str = "SELECT id, published_at, source, headline, link, symbols, topics FROM news_items WHERE published_at = ?1 AND id < ?2 ORDER BY published_at DESC, id DESC LIMIT ?3";
pub const NEWS_BEFORE_TIME_SQL: &str = "SELECT id, published_at, source, headline, link, symbols, topics FROM news_items WHERE published_at < ?1 ORDER BY published_at DESC, id DESC LIMIT ?2";
pub const NEWS_BRIEF_AT_TIME_SQL: &str = "SELECT id, key, source, published_at, headline, link, symbols FROM news_items WHERE published_at = ?1 AND id < ?2 ORDER BY published_at DESC, id DESC LIMIT ?3";
pub const NEWS_BRIEF_BEFORE_TIME_SQL: &str = "SELECT id, key, source, published_at, headline, link, symbols FROM news_items WHERE published_at < ?1 ORDER BY published_at DESC, id DESC LIMIT ?2";
pub const NEWS_NEXT_SOURCE_SQL: &str =
    "SELECT source FROM news_items WHERE source > ?1 ORDER BY source LIMIT 1";
pub const NEWS_NEWEST_OF_SOURCE_SQL: &str =
    "SELECT published_at FROM news_items WHERE source = ?1 ORDER BY published_at DESC LIMIT 1";
pub const NEWS_COUNT_OF_SOURCE_SQL: &str = "SELECT COUNT(*) FROM news_items WHERE source = ?1";
pub const NEWS_COUNT_OF_SOURCE_SINCE_SQL: &str =
    "SELECT COUNT(*) FROM news_items WHERE source = ?1 AND published_at >= ?2";
pub const NEWS_TIMES_OF_SOURCE_IN_SEC_SQL: &str = "SELECT published_at FROM news_items WHERE source = ?1 AND published_at >= ?2 AND published_at < ?3";
pub const NEWS_CLEANUP_PIECE_SQL: &str =
    "SELECT id, source, topics FROM news_items WHERE id > ?1 ORDER BY id LIMIT ?2";
const NEWS_MATCH_MOST: usize = 2000;

type TimedNews = (i64, String, String, String, Option<String>, String, String);

struct NewsPick<'a> {
    topic: Option<&'a str>,
    symbols: &'a [String],
    halts_only_for: Option<&'a [String]>,
    limit: usize,
    screen: bool,
    matched: usize,
    out: Vec<NewsRow>,
    /// The normal headline of each row of `out`.
    heads: Vec<String>,
    /// The id of the first kept copy of each row of `out`.
    firsts: Vec<i64>,
    done: bool,
}

impl<'a> NewsPick<'a> {
    fn new(
        topic: Option<&'a str>,
        symbols: &'a [String],
        halts_only_for: Option<&'a [String]>,
        limit: usize,
        screen: bool,
    ) -> Self {
        NewsPick {
            topic,
            symbols,
            halts_only_for,
            limit,
            screen,
            matched: 0,
            out: vec![],
            heads: vec![],
            firsts: vec![],
            done: limit == 0,
        }
    }

    fn offer(&mut self, r: &NewsRow) {
        if !self.screen && is_screen_only_source(&r.source) {
            return;
        }
        if let Some(t) = self.topic
            && !r.topics.iter().any(|x| x == t)
        {
            return;
        }
        if !self.symbols.is_empty() && !r.symbols.iter().any(|s| self.symbols.contains(s)) {
            return;
        }
        self.matched += 1;
        let halt_not_mine = self.halts_only_for.is_some_and(|mine| {
            r.source == "NASDAQ-HALTS" && !r.symbols.iter().any(|s| mine.contains(s))
        });
        let same_link = r.link.as_ref().is_some_and(|l| {
            self.out
                .iter()
                .any(|o| o.link.as_deref() == Some(l.as_str()))
        });
        let head = norm_headline(&r.headline);
        let copy_of = self.out.iter().zip(&self.heads).position(|(o, was)| {
            o.source != r.source
                && !head.is_empty()
                && *was == head
                && share_symbols(&o.symbols, &r.symbols)
                && (same_minute(&o.published_at, &r.published_at)
                    || ((o.source == RETELLS || r.source == RETELLS)
                        && retold_in_time(&o.published_at, &r.published_at)))
        });
        if let Some(i) = copy_of {
            self.firsts[i] = self.firsts[i].min(r.id);
        } else if !halt_not_mine && !same_link {
            self.out.push(r.clone());
            self.heads.push(head);
            self.firsts.push(r.id);
        }
        self.done = self.out.len() >= self.limit || self.matched >= NEWS_MATCH_MOST;
    }
}

fn news_timed_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<TimedNews> {
    Ok((
        r.get(0)?,
        r.get(1)?,
        r.get(2)?,
        r.get(3)?,
        r.get(4)?,
        r.get(5)?,
        r.get(6)?,
    ))
}

fn news_brief(r: &rusqlite::Row<'_>) -> rusqlite::Result<NewsBrief> {
    Ok(NewsBrief {
        id: r.get(0)?,
        key: r.get(1)?,
        source: r.get(2)?,
        published_at: r.get(3)?,
        headline: r.get(4)?,
        link: r.get(5)?,
        symbols: r.get(6)?,
    })
}

fn keys_of_source(source: &str) -> (String, String) {
    (format!("{source}|"), format!("{source}}}"))
}

const DEDUPE_LEADING: &[&str] = &["exclusive", "breaking", "press", "release", "news"];

fn part_stem(headline: &str) -> &str {
    let t = headline.trim_end();
    if let Some(rest) = t.strip_suffix('-')
        && let Some(i) = rest.rfind(" -")
        && let Ok(n) = rest[i + 2..].parse::<u32>()
        && n >= 2
    {
        return rest[..i].trim_end();
    }
    t
}

fn norm_headline(headline: &str) -> String {
    let mut words: Vec<String> = part_stem(headline)
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect();
    while words.len() >= 3
        && words
            .first()
            .is_some_and(|w| DEDUPE_LEADING.contains(&w.as_str()))
    {
        words.remove(0);
    }
    words.join(" ")
}

fn minute_bounds(published_at: &str) -> Option<(String, String)> {
    let dt = chrono::DateTime::parse_from_rfc3339(published_at)
        .ok()?
        .with_timezone(&chrono::Utc);
    let start = dt.format("%Y-%m-%dT%H:%M").to_string();
    let end = (dt + chrono::Duration::minutes(1))
        .format("%Y-%m-%dT%H:%M")
        .to_string();
    Some((start, end))
}

fn same_headline_minute(
    h1: &str,
    s1: &[String],
    t1: &str,
    h2: &str,
    s2: &[String],
    t2: &str,
) -> bool {
    if !same_minute(t1, t2) || !share_symbols(s1, s2) {
        return false;
    }
    let n1 = norm_headline(h1);
    !n1.is_empty() && n1 == norm_headline(h2)
}

fn same_minute(t1: &str, t2: &str) -> bool {
    let m1 = minute_bounds(t1).map(|(s, _)| s);
    m1.is_some() && m1 == minute_bounds(t2).map(|(s, _)| s)
}

fn share_symbols(s1: &[String], s2: &[String]) -> bool {
    (s1.is_empty() && s2.is_empty())
        || s1
            .iter()
            .any(|a| !a.is_empty() && s2.iter().any(|b| a.eq_ignore_ascii_case(b)))
}

/// MarketNewsAPI gives the releases other sources give too, some with a time minutes apart.
const RETELLS: &str = "MARKETNEWS";
const RETOLD_WITHIN_H: i64 = 6;

fn retold_in_time(t1: &str, t2: &str) -> bool {
    let at = |t| chrono::DateTime::parse_from_rfc3339(t).ok();
    at(t1)
        .zip(at(t2))
        .is_some_and(|(a, b)| (a - b).abs() <= chrono::Duration::hours(RETOLD_WITHIN_H))
}

/// The stories one side of MarketNewsAPI and the others kept, by headline and by link.
#[derive(Default)]
struct Told {
    by_head: HashMap<String, Vec<(Vec<String>, String)>>,
    by_link: HashMap<String, Vec<String>>,
}

impl Told {
    /// MarketNewsAPI's own rows of the hours around `items`, or every other source's.
    fn read(tx: &Connection, items: &[NewNews<'_>], own: bool) -> Result<Self> {
        let times = || {
            items
                .iter()
                .filter_map(|i| chrono::DateTime::parse_from_rfc3339(i.published_at).ok())
                .map(|t| t.with_timezone(&chrono::Utc))
        };
        let mut told = Told::default();
        let Some((first, last)) = times().min().zip(times().max()) else {
            return Ok(told);
        };
        let around = chrono::Duration::hours(RETOLD_WITHIN_H);
        let mut st = tx.prepare(&format!(
            "SELECT headline, symbols, published_at, link FROM news_items WHERE published_at >= ?1 AND published_at <= ?2 AND source {} ?3",
            if own { "=" } else { "!=" }
        ))?;
        let rows = st.query_map(
            params![stamp(first - around), stamp(last + around), RETELLS],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                ))
            },
        )?;
        for row in rows {
            let (headline, symbols, at, link) = row?;
            let symbols = csv_list(&symbols);
            if let Some(l) = link {
                told.by_link
                    .entry(l)
                    .or_default()
                    .extend(symbols.iter().cloned());
            }
            let of = told.by_head.entry(norm_headline(&headline)).or_default();
            of.push((symbols, at));
        }
        Ok(told)
    }

    /// Whether `i` tells nothing new: its link is kept with all of its tickers, or its headline is.
    fn has(&self, i: &NewNews<'_>, published_at: &str) -> bool {
        let link = i.link.and_then(|l| self.by_link.get(l));
        if link.is_some_and(|had| i.symbols.iter().all(|s| had.contains(s))) {
            return true;
        }
        let head = norm_headline(i.headline);
        !head.is_empty()
            && self.by_head.get(&head).is_some_and(|all| {
                all.iter().any(|(symbols, at)| {
                    share_symbols(symbols, i.symbols) && retold_in_time(at, published_at)
                })
            })
    }
}

impl Store {
    pub fn add_news(
        &self,
        items: &[NewNews<'_>],
        at: chrono::DateTime<chrono::Utc>,
    ) -> Result<usize> {
        self.add_news_pushed(items, at).map(|(n, _)| n)
    }

    pub fn add_news_pushed(
        &self,
        items: &[NewNews<'_>],
        at: chrono::DateTime<chrono::Utc>,
    ) -> Result<(usize, Vec<NewsRow>)> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        let t = now();
        let mut fresh = 0;
        let mut changed = false;
        let mut pushed = Vec::new();
        let latest = stamp(at + chrono::Duration::minutes(5));
        let at_s = stamp(at);
        let (mut told_by_it, mut told_by_others) = (None, None);
        for i in items.iter().take(NEWS_PER_READ) {
            let published_at = if i.published_at > latest.as_str() {
                at_s.as_str()
            } else {
                i.published_at
            };
            let had: Option<String> = tx
                .query_row(
                    "SELECT symbols FROM news_items WHERE key = ?1",
                    params![i.key],
                    |r| r.get(0),
                )
                .optional()?;
            match had {
                Some(old) => {
                    let mut all = csv_list(&old);
                    all.extend(i.symbols.iter().cloned());
                    all.sort();
                    all.dedup();
                    let next = csv_of(&all);
                    if next != old {
                        tx.execute(
                            "UPDATE news_items SET symbols = ?2 WHERE key = ?1",
                            params![i.key, next],
                        )?;
                        changed = true;
                    }
                }
                None => {
                    let mut any_other = false;
                    if let Some((m0, m1)) = minute_bounds(published_at) {
                        let named: Vec<String> = i
                            .symbols
                            .iter()
                            .map(|x| x.trim().to_string())
                            .filter(|x| !x.is_empty())
                            .collect();
                        let mut sql = String::from(
                            "SELECT headline, symbols, published_at FROM news_items WHERE published_at >= ?1 AND published_at < ?2 AND source != ?3 AND (",
                        );
                        let mut args: Vec<String> =
                            vec![m0.clone(), m1.clone(), i.source.to_string()];
                        if named.is_empty() {
                            sql.push_str("symbols = ',,' OR symbols = ''");
                        } else {
                            for (n, sym) in named.iter().enumerate() {
                                if n > 0 {
                                    sql.push_str(" OR ");
                                }
                                let like = format!(
                                    "%,{},%",
                                    sym.replace('\\', "\\\\")
                                        .replace('%', "\\%")
                                        .replace('_', "\\_")
                                );
                                args.push(like);
                                sql.push_str(&format!("symbols LIKE ?{} ESCAPE '\\'", args.len()));
                            }
                        }
                        sql.push_str(") ORDER BY published_at, id");
                        let mut st = tx.prepare(&sql)?;
                        let others =
                            st.query_map(rusqlite::params_from_iter(args.iter()), |r| {
                                Ok((
                                    r.get::<_, String>(0)?,
                                    r.get::<_, String>(1)?,
                                    r.get::<_, String>(2)?,
                                ))
                            })?;
                        for row in others {
                            let (ohead, osyms, opub) = row?;
                            let osyms_vec = csv_list(&osyms);
                            if same_headline_minute(
                                &ohead,
                                &osyms_vec,
                                &opub,
                                i.headline,
                                &named,
                                published_at,
                            ) {
                                any_other = true;
                                break;
                            }
                        }
                    }
                    if !any_other {
                        let own = i.source != RETELLS;
                        let told = if own {
                            &mut told_by_it
                        } else {
                            &mut told_by_others
                        };
                        if told.is_none() {
                            *told = Some(Told::read(&tx, items, own)?);
                        }
                        any_other = told.as_ref().is_some_and(|t| t.has(i, published_at));
                    }
                    tx.execute(
                        "INSERT INTO news_items (key, published_at, source, headline, link, symbols, topics, fetched_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                        params![i.key, published_at, i.source, i.headline, i.link, csv_of(i.symbols), csv_of(i.topics), t],
                    )?;
                    let id = tx.last_insert_rowid();
                    fresh += 1;
                    changed = true;
                    if !any_other {
                        pushed.push(NewsRow {
                            id,
                            published_at: published_at.to_string(),
                            source: i.source.to_string(),
                            headline: i.headline.to_string(),
                            link: i.link.map(str::to_string),
                            symbols: i.symbols.to_vec(),
                            topics: i.topics.to_vec(),
                        });
                    }
                }
            }
        }
        if tx.execute(
            "DELETE FROM news_items WHERE published_at < ?1",
            params![stamp(at - chrono::Duration::days(NEWS_KEEP_DAYS))],
        )? > 0
        {
            changed = true;
        }
        tx.commit()?;
        if changed {
            self.invalidate_news_index();
        }
        Ok((fresh, pushed))
    }

    pub fn news_rev(&self) -> u64 {
        self.news_rev.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn invalidate_news_index(&self) {
        self.news_rev
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        *self.news_index.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }

    pub fn set_news_headline(&self, key: &str, headline: &str) -> Result<bool> {
        let updated = self.conn().execute(
            "UPDATE news_items SET headline = ?2 WHERE key = ?1",
            params![key, headline],
        )? > 0;
        if updated {
            self.invalidate_news_index();
        }
        Ok(updated)
    }

    pub fn news(
        &self,
        topic: Option<&str>,
        symbols: &[String],
        halts_only_for: Option<&[String]>,
        limit: usize,
    ) -> Result<Vec<NewsRow>> {
        self.news_for(topic, symbols, halts_only_for, limit, false)
    }

    pub fn news_screen(
        &self,
        topic: Option<&str>,
        symbols: &[String],
        halts_only_for: Option<&[String]>,
        limit: usize,
    ) -> Result<Vec<NewsRow>> {
        self.news_for(topic, symbols, halts_only_for, limit, true)
    }

    pub fn delete_news_of(&self, source: &str) -> Result<usize> {
        let (from, to) = keys_of_source(source);
        let mut gone = 0;
        loop {
            self.give_way();
            let n = self.conn().execute(
                NEWS_OF_DELETE_SQL,
                params![from, to, source, NEWS_PIECE as i64],
            )?;
            gone += n;
            if n < NEWS_PIECE {
                if gone > 0 {
                    self.invalidate_news_index();
                }
                return Ok(gone);
            }
        }
    }

    pub fn news_newest_in_pieces(
        &self,
        most: usize,
        mut each: impl FnMut(Vec<NewsBrief>) -> bool,
    ) -> Result<usize> {
        if most == 0 {
            return Ok(0);
        }
        let (mut at, mut below) = ("\u{10ffff}".to_string(), i64::MAX);
        let mut read = 0usize;
        while read < most {
            let want = (most - read).min(NEWS_PIECE);
            self.give_way();
            let piece: Vec<NewsBrief> = {
                let c = self.conn();
                let mut same = c.prepare_cached(NEWS_BRIEF_AT_TIME_SQL)?;
                let mut rows: Vec<NewsBrief> = same
                    .query_map(params![at, below, want as i64], news_brief)?
                    .collect::<rusqlite::Result<_>>()?;
                if rows.len() < want {
                    let left = (want - rows.len()) as i64;
                    let mut older = c.prepare_cached(NEWS_BRIEF_BEFORE_TIME_SQL)?;
                    let more: Vec<NewsBrief> = older
                        .query_map(params![at, left], news_brief)?
                        .collect::<rusqlite::Result<_>>()?;
                    rows.extend(more);
                }
                rows
            };
            let Some(last) = piece.last() else {
                break;
            };
            at = last.published_at.clone();
            below = last.id;
            read += piece.len();
            let full = piece.len() == want;
            if !each(piece) || !full {
                break;
            }
        }
        Ok(read)
    }

    pub fn news_item_sources(&self) -> Result<Vec<String>> {
        let mut out = Vec::new();
        let mut after = String::new();
        loop {
            self.give_way();
            let next: Option<String> = self
                .conn()
                .prepare_cached(NEWS_NEXT_SOURCE_SQL)?
                .query_row(params![after], |r| r.get(0))
                .optional()?;
            let Some(s) = next else {
                return Ok(out);
            };
            after.clone_from(&s);
            out.push(s);
        }
    }

    pub fn news_kept_by_source(
        &self,
        day: &str,
        today: &str,
    ) -> Result<Vec<(String, String, i64, i64)>> {
        let mut out = Vec::new();
        for source in self.news_item_sources()? {
            self.give_way();
            let newest: Option<String> = self
                .conn()
                .prepare_cached(NEWS_NEWEST_OF_SOURCE_SQL)?
                .query_row(params![source], |r| r.get(0))
                .optional()?;
            let Some(newest) = newest else {
                continue;
            };
            self.give_way();
            let d: i64 = self
                .conn()
                .prepare_cached(NEWS_COUNT_OF_SOURCE_SINCE_SQL)?
                .query_row(params![source, day], |r| r.get(0))?;
            self.give_way();
            let t: i64 = self
                .conn()
                .prepare_cached(NEWS_COUNT_OF_SOURCE_SINCE_SQL)?
                .query_row(params![source, today], |r| r.get(0))?;
            out.push((source, newest, d, t));
        }
        Ok(out)
    }

    pub fn news_counts_since(
        &self,
        screen: bool,
        since: &[chrono::DateTime<chrono::Utc>],
    ) -> Result<BTreeMap<String, (usize, Vec<usize>)>> {
        let bounds: Vec<(chrono::DateTime<chrono::Utc>, String, String)> = since
            .iter()
            .map(|&t| {
                let sec = t.format("%Y-%m-%dT%H:%M:%S").to_string();
                let next = (t + chrono::Duration::seconds(1))
                    .format("%Y-%m-%dT%H:%M:%S")
                    .to_string();
                (t, sec, next)
            })
            .collect();
        let mut out = BTreeMap::new();
        for source in self.news_item_sources()? {
            if !screen && is_screen_only_source(&source) {
                continue;
            }
            self.give_way();
            let total: i64 = self
                .conn()
                .prepare_cached(NEWS_COUNT_OF_SOURCE_SQL)?
                .query_row(params![source], |r| r.get(0))?;
            let mut wins = Vec::with_capacity(bounds.len());
            for (cutoff, sec, next) in &bounds {
                self.give_way();
                let after: i64 = self
                    .conn()
                    .prepare_cached(NEWS_COUNT_OF_SOURCE_SINCE_SQL)?
                    .query_row(params![source, next], |r| r.get(0))?;
                self.give_way();
                let in_sec: Vec<String> = {
                    let c = self.conn();
                    let mut st = c.prepare_cached(NEWS_TIMES_OF_SOURCE_IN_SEC_SQL)?;
                    st.query_map(params![source, sec, next], |r| r.get(0))?
                        .collect::<rusqlite::Result<_>>()?
                };
                let at_sec = in_sec
                    .iter()
                    .filter(|s| {
                        chrono::DateTime::parse_from_rfc3339(s)
                            .is_ok_and(|dt| dt.with_timezone(&chrono::Utc) >= *cutoff)
                    })
                    .count();
                wins.push(after.max(0) as usize + at_sec);
            }
            out.insert(source, (total.max(0) as usize, wins));
        }
        Ok(out)
    }

    pub fn news_of_in_pieces(
        &self,
        source: &str,
        mut each: impl FnMut(Vec<NewsBrief>) -> bool,
    ) -> Result<usize> {
        let (mut after, to) = keys_of_source(source);
        let mut read = 0;
        loop {
            self.give_way();
            let piece: Vec<NewsBrief> = {
                let c = self.conn();
                let mut st = c.prepare_cached(NEWS_OF_PIECE_SQL)?;
                st.query_map(params![after, to, source, NEWS_PIECE as i64], news_brief)?
                    .collect::<rusqlite::Result<_>>()?
            };
            let Some(last) = piece.last() else {
                return Ok(read);
            };
            after = last.key.clone();
            read += piece.len();
            let full = piece.len() == NEWS_PIECE;
            if !each(piece) || !full {
                return Ok(read);
            }
        }
    }

    fn news_sym_ids(&self, symbols: &[String]) -> Result<Vec<Vec<(u32, i64)>>> {
        let cur_rev = self.news_rev();
        let cached_hit = {
            let c = self.conn();
            let cur_changes = c.total_changes();
            let mut guard = self.news_index.lock().unwrap_or_else(|p| p.into_inner());
            match guard.as_mut() {
                Some(idx) if idx.rev == cur_rev && idx.total_changes == cur_changes => Some(
                    symbols
                        .iter()
                        .map(|s| idx.by_sym.get(s).cloned().unwrap_or_default())
                        .collect(),
                ),
                Some(idx) if idx.rev == cur_rev => {
                    let (max_id, row_count): (i64, i64) = c.query_row(
                        "SELECT COALESCE(MAX(id), 0), COUNT(*) FROM news_items",
                        [],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )?;
                    if max_id == idx.max_id && row_count == idx.row_count {
                        idx.total_changes = cur_changes;
                        Some(
                            symbols
                                .iter()
                                .map(|s| idx.by_sym.get(s).cloned().unwrap_or_default())
                                .collect(),
                        )
                    } else {
                        None
                    }
                }
                _ => None,
            }
        };
        if let Some(hit) = cached_hit {
            return Ok(hit);
        }

        let (start_max_id, start_count) = {
            let c = self.conn();
            c.query_row(
                "SELECT COALESCE(MAX(id), 0), COUNT(*) FROM news_items",
                [],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
            )?
        };
        let mut by_sym: HashMap<String, Vec<(u32, i64)>> = HashMap::new();
        let (mut at, mut below) = ("\u{10ffff}".to_string(), i64::MAX);
        let mut rank = 0u32;
        loop {
            self.give_way();
            let piece: Vec<(i64, String, String)> = {
                let c = self.conn();
                let mut same = c.prepare_cached(
                    "SELECT id, published_at, symbols FROM news_items WHERE published_at = ?1 AND id < ?2 ORDER BY published_at DESC, id DESC LIMIT ?3",
                )?;
                let mut rows: Vec<(i64, String, String)> = same
                    .query_map(params![at, below, NEWS_PIECE as i64], |r| {
                        Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                    })?
                    .collect::<rusqlite::Result<_>>()?;
                if rows.len() < NEWS_PIECE {
                    let left = (NEWS_PIECE - rows.len()) as i64;
                    let mut older = c.prepare_cached(
                        "SELECT id, published_at, symbols FROM news_items WHERE published_at < ?1 ORDER BY published_at DESC, id DESC LIMIT ?2",
                    )?;
                    let more: Vec<(i64, String, String)> = older
                        .query_map(params![at, left], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                        .collect::<rusqlite::Result<_>>()?;
                    rows.extend(more);
                }
                rows
            };
            let Some((last_id, last_at, _)) = piece.last() else {
                break;
            };
            at = last_at.clone();
            below = *last_id;
            let full = piece.len() == NEWS_PIECE;
            for (id, _pub, syms) in piece {
                let mut seen: Vec<String> = Vec::new();
                for s in csv_list(&syms) {
                    if !seen.contains(&s) {
                        seen.push(s.clone());
                        by_sym.entry(s).or_default().push((rank, id));
                    }
                }
                rank = rank.saturating_add(1);
            }
            if !full {
                break;
            }
        }
        let out: Vec<Vec<(u32, i64)>> = symbols
            .iter()
            .map(|s| by_sym.get(s).cloned().unwrap_or_default())
            .collect();
        let (end_max_id, end_count, end_changes) = {
            let c = self.conn();
            let (m, n): (i64, i64) = c.query_row(
                "SELECT COALESCE(MAX(id), 0), COUNT(*) FROM news_items",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            (m, n, c.total_changes())
        };
        if self.news_rev() == cur_rev && end_max_id == start_max_id && end_count == start_count {
            *self.news_index.lock().unwrap_or_else(|p| p.into_inner()) = Some(NewsSymIndex {
                rev: cur_rev,
                total_changes: end_changes,
                max_id: end_max_id,
                row_count: end_count,
                by_sym,
            });
        }
        Ok(out)
    }

    fn fetch_news_by_ids(&self, ids: &[i64]) -> Result<Vec<NewsRow>> {
        if ids.is_empty() {
            return Ok(vec![]);
        }
        let mut out = Vec::with_capacity(ids.len());
        for chunk in ids.chunks(400) {
            self.give_way();
            let c = self.conn();
            let placeholders = std::iter::repeat_n("?", chunk.len())
                .collect::<Vec<_>>()
                .join(",");
            let sql = format!(
                "SELECT id, published_at, source, headline, link, symbols, topics FROM news_items WHERE id IN ({placeholders})"
            );
            let mut st = c.prepare(&sql)?;
            let rows = st.query_map(rusqlite::params_from_iter(chunk.iter()), news_timed_row)?;
            for row in rows {
                let (id, published_at, source, headline, link, syms, topics) = row?;
                out.push(NewsRow {
                    id,
                    published_at,
                    source,
                    headline,
                    link,
                    symbols: csv_list(&syms),
                    topics: csv_list(&topics),
                });
            }
        }
        out.sort_by(|a, b| {
            b.published_at
                .cmp(&a.published_at)
                .then_with(|| b.id.cmp(&a.id))
        });
        Ok(out)
    }

    fn feed_picks_indexed(
        &self,
        lists: Vec<Vec<(u32, i64)>>,
        picks: &mut [NewsPick<'_>],
        index: &HashMap<&str, usize>,
    ) -> Result<()> {
        use std::cmp::Reverse;
        use std::collections::{BinaryHeap, HashSet};

        let mut cursors = vec![0usize; picks.len()];
        let mut heap: BinaryHeap<Reverse<(u32, i64, usize)>> = BinaryHeap::new();
        for (i, list) in lists.iter().enumerate() {
            if !picks[i].done
                && let Some(&(ord, id)) = list.first()
            {
                cursors[i] = 1;
                heap.push(Reverse((ord, id, i)));
            }
        }
        let mut left = picks.iter().filter(|p| !p.done).count();
        let mut emitted: HashSet<i64> = HashSet::new();
        while left > 0 && !heap.is_empty() {
            let mut batch_ids: Vec<i64> = Vec::with_capacity(400);
            while batch_ids.len() < 400
                && let Some(Reverse((_ord, id, i))) = heap.pop()
            {
                if picks[i].done {
                    continue;
                }
                if cursors[i] < lists[i].len() {
                    let (next_ord, next_id) = lists[i][cursors[i]];
                    cursors[i] += 1;
                    heap.push(Reverse((next_ord, next_id, i)));
                }
                if emitted.insert(id) {
                    batch_ids.push(id);
                }
            }
            if batch_ids.is_empty() {
                break;
            }
            let rows = self.fetch_news_by_ids(&batch_ids)?;
            for row in &rows {
                let mut seen: Vec<usize> = vec![];
                for s in &row.symbols {
                    if let Some(&i) = index.get(s.as_str())
                        && !seen.contains(&i)
                    {
                        seen.push(i);
                        if !picks[i].done {
                            picks[i].offer(row);
                            if picks[i].done {
                                left -= 1;
                            }
                        }
                    }
                }
                if left == 0 {
                    break;
                }
            }
        }
        Ok(())
    }

    /// The key of MarketNewsAPI's own copy of the kept story `id`, which may be `id` itself.
    pub fn news_retold(&self, id: i64) -> Result<Option<String>> {
        let Some(of) = self.fetch_news_by_ids(&[id])?.pop() else {
            return Ok(None);
        };
        let Ok(at) = chrono::DateTime::parse_from_rfc3339(&of.published_at) else {
            return Ok(None);
        };
        let at = at.with_timezone(&chrono::Utc);
        let around = chrono::Duration::hours(RETOLD_WITHIN_H);
        let head = norm_headline(&of.headline);
        let c = self.conn();
        let mut st = c.prepare("SELECT id, key, headline, symbols, link FROM news_items WHERE published_at >= ?1 AND published_at <= ?2 AND +source = ?3 ORDER BY id DESC")?;
        let mut rows = st.query(params![stamp(at - around), stamp(at + around), RETELLS])?;
        let mut by_link = None;
        while let Some(r) = rows.next()? {
            let key: String = r.get(1)?;
            let same_head = !head.is_empty()
                && norm_headline(&r.get::<_, String>(2)?) == head
                && share_symbols(&csv_list(&r.get::<_, String>(3)?), &of.symbols);
            if r.get::<_, i64>(0)? == id || same_head {
                return Ok(Some(key));
            }
            let link: Option<String> = r.get(4)?;
            if by_link.is_none() && link.is_some() && link == of.link {
                by_link = Some(key);
            }
        }
        Ok(by_link)
    }

    /// The newest stories as `news` gives them, each with the id of its first copy.
    pub fn news_told(&self, limit: usize) -> Result<Vec<(NewsRow, i64)>> {
        let mut pick = NewsPick::new(None, &[], None, limit, false);
        self.news_newest_first(|row| {
            pick.offer(row);
            pick.done
        })?;
        Ok(pick.out.into_iter().zip(pick.firsts).collect())
    }

    fn news_for(
        &self,
        topic: Option<&str>,
        symbols: &[String],
        halts_only_for: Option<&[String]>,
        limit: usize,
        screen: bool,
    ) -> Result<Vec<NewsRow>> {
        let mut pick = NewsPick::new(topic, symbols, halts_only_for, limit, screen);
        if pick.done {
            return Ok(pick.out);
        }
        if symbols.is_empty() {
            self.news_newest_first(|row| {
                pick.offer(row);
                pick.done
            })?;
            return Ok(pick.out);
        }
        let lists = self.news_sym_ids(symbols)?;
        let mut ordered: Vec<(u32, i64)> = lists.into_iter().flatten().collect();
        ordered.sort_unstable();
        ordered.dedup_by_key(|&mut (_, id)| id);
        for chunk in ordered.chunks(400) {
            let ids: Vec<i64> = chunk.iter().map(|&(_, id)| id).collect();
            let rows = self.fetch_news_by_ids(&ids)?;
            for row in &rows {
                pick.offer(row);
                if pick.done {
                    return Ok(pick.out);
                }
            }
        }
        Ok(pick.out)
    }

    /// The same rows as one `news_screen(None, [symbol], None, limit)` per symbol, read via the symbol index.
    pub fn news_screen_each(
        &self,
        symbols: &[String],
        limit: usize,
    ) -> Result<BTreeMap<String, Vec<NewsRow>>> {
        self.news_each_for(symbols, limit, true)
    }

    /// The same rows as one `news(None, [symbol], None, limit)` per symbol, read via the symbol index.
    pub fn news_non_screen_each(
        &self,
        symbols: &[String],
        limit: usize,
    ) -> Result<BTreeMap<String, Vec<NewsRow>>> {
        self.news_each_for(symbols, limit, false)
    }

    fn news_each_for(
        &self,
        symbols: &[String],
        limit: usize,
        screen: bool,
    ) -> Result<BTreeMap<String, Vec<NewsRow>>> {
        let mut picks: Vec<NewsPick> = vec![];
        let mut unique_syms: Vec<String> = vec![];
        let mut index: HashMap<&str, usize> = HashMap::new();
        for s in symbols {
            if !index.contains_key(s.as_str()) {
                index.insert(s.as_str(), picks.len());
                unique_syms.push(s.clone());
                picks.push(NewsPick::new(
                    None,
                    std::slice::from_ref(s),
                    None,
                    limit,
                    screen,
                ));
            }
        }
        if picks.iter().any(|p| !p.done) {
            let lists = self.news_sym_ids(&unique_syms)?;
            self.feed_picks_indexed(lists, &mut picks, &index)?;
        }
        Ok(index
            .into_iter()
            .map(|(s, i)| (s.to_string(), std::mem::take(&mut picks[i].out)))
            .collect())
    }

    fn news_newest_first(&self, mut each: impl FnMut(&NewsRow) -> bool) -> Result<()> {
        let (mut at, mut below) = ("\u{10ffff}".to_string(), i64::MAX);
        loop {
            self.give_way();
            let piece: Vec<TimedNews> = {
                let c = self.conn();
                let mut same = c.prepare_cached(NEWS_AT_TIME_SQL)?;
                let mut rows: Vec<TimedNews> = same
                    .query_map(params![at, below, NEWS_PIECE as i64], news_timed_row)?
                    .collect::<rusqlite::Result<_>>()?;
                if rows.len() < NEWS_PIECE {
                    let left = (NEWS_PIECE - rows.len()) as i64;
                    let mut older = c.prepare_cached(NEWS_BEFORE_TIME_SQL)?;
                    let more: Vec<TimedNews> = older
                        .query_map(params![at, left], news_timed_row)?
                        .collect::<rusqlite::Result<_>>()?;
                    rows.extend(more);
                }
                rows
            };
            let Some(last) = piece.last() else {
                return Ok(());
            };
            at = last.1.clone();
            below = last.0;
            let full = piece.len() == NEWS_PIECE;
            for (id, published_at, source, headline, link, syms, topics) in piece {
                let row = NewsRow {
                    id,
                    published_at,
                    source,
                    headline,
                    link,
                    symbols: csv_list(&syms),
                    topics: csv_list(&topics),
                };
                if each(&row) {
                    return Ok(());
                }
            }
            if !full {
                return Ok(());
            }
        }
    }

    pub fn news_cleanup(&self) -> Result<usize> {
        let off: std::collections::HashSet<String> = self
            .news_switches()?
            .into_iter()
            .filter(|(_, (on, _, _))| !on)
            .map(|(code, _)| format!("IBKR:{code}"))
            .collect();
        let (mut after, mut gone, mut touched) = (i64::MIN, 0, false);
        loop {
            self.give_way();
            let full = {
                let mut c = self.conn();
                let piece: Vec<(i64, String, String)> = {
                    let mut st = c.prepare_cached(NEWS_CLEANUP_PIECE_SQL)?;
                    st.query_map(params![after, NEWS_PIECE as i64], |r| {
                        Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                    })?
                    .collect::<rusqlite::Result<_>>()?
                };
                let Some(last) = piece.last() else {
                    break;
                };
                after = last.0;
                let full = piece.len() == NEWS_PIECE;
                let mut drop_ids = vec![];
                let mut halt_ids = vec![];
                for (id, source, topics) in piece {
                    if off.contains(&source) {
                        drop_ids.push(id);
                    } else if source == "NASDAQ-HALTS" && topics != "," {
                        halt_ids.push(id);
                    }
                }
                if !drop_ids.is_empty() || !halt_ids.is_empty() {
                    touched = true;
                    let tx = c.transaction()?;
                    {
                        let mut del = tx.prepare_cached("DELETE FROM news_items WHERE id = ?1")?;
                        for id in drop_ids {
                            gone += del.execute(params![id])?;
                        }
                        let mut upd =
                            tx.prepare_cached("UPDATE news_items SET topics = ',' WHERE id = ?1")?;
                        for id in halt_ids {
                            upd.execute(params![id])?;
                        }
                    }
                    tx.commit()?;
                }
                full
            };
            if !full {
                break;
            }
        }
        if touched {
            self.invalidate_news_index();
        }
        Ok(gone)
    }

    pub fn abandon_unfinished_chats(&self) -> Result<usize> {
        Ok(self.conn().execute(
            "UPDATE chat_messages SET status = 'error', detail = 'the service restarted while Claude was answering' WHERE status = 'writing'",
            [],
        )?)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn set_news_source(
        &self,
        code: &str,
        name: &str,
        kind: &str,
        terms: &str,
        ok: bool,
        detail: &str,
        items: usize,
    ) -> Result<()> {
        let t = now();
        self.conn().execute(
            "INSERT INTO news_sources (code, name, kind, terms, state, detail, last_ok, checked_at, items) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT (code) DO UPDATE SET name = ?2, kind = ?3, terms = ?4, state = ?5, detail = ?6, last_ok = COALESCE(?7, last_ok), checked_at = ?8, items = ?9",
            params![code, name, kind, terms, if ok { "ok" } else { "down" }, detail, ok.then(|| t.clone()), t, items as i64],
        )?;
        Ok(())
    }

    pub fn news_sources(&self) -> Result<Vec<NewsSource>> {
        let mut all = self.news_sources_screen()?;
        all.retain(|s| !is_screen_only_source(&s.code));
        Ok(all)
    }

    pub fn news_sources_screen(&self) -> Result<Vec<NewsSource>> {
        let c = self.conn();
        let mut st = c.prepare(
            "SELECT code, name, kind, terms, state, detail, last_ok, checked_at, items FROM news_sources ORDER BY kind, code",
        )?;
        let rows = st.query_map([], |r| {
            Ok(NewsSource {
                code: r.get(0)?,
                name: r.get(1)?,
                kind: r.get(2)?,
                terms: r.get(3)?,
                state: r.get(4)?,
                detail: r.get(5)?,
                last_ok: r.get(6)?,
                checked_at: r.get(7)?,
                items: r.get(8)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct ChatMessage {
    pub id: i64,
    pub conversation_id: i64,
    pub role: String,
    pub text: String,
    pub status: String,
    pub detail: String,
    pub created_at: String,
    pub gear: String,
    pub model: String,
    pub cost_usd: f64,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Watch {
    pub id: i64,
    pub owner: String,
    pub kind: String,
    pub symbol: String,
    pub spec: String,
    pub action: String,
    pub label: String,
    pub expires_at: String,
    pub cooldown_mins: i64,
    pub muted: bool,
    pub drawing_id: Option<i64>,
    pub state: String,
    pub state_detail: String,
    pub last_checked_at: Option<String>,
    pub last_fired_at: Option<String>,
    pub created_by: String,
    pub created_at: String,
    pub seen_news_id: i64,
    pub last_scan_at: Option<String>,
    pub past: bool,
}

pub const WATCHES_MAX: i64 = 100;

const WATCH_COLS: &str = "id, owner, kind, symbol, spec, action, label, expires_at, cooldown_mins, muted, drawing_id, state, state_detail, last_checked_at, last_fired_at, created_by, created_at, seen_news_id, last_scan_at, past";

fn watch_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Watch> {
    Ok(Watch {
        id: r.get(0)?,
        owner: r.get(1)?,
        kind: r.get(2)?,
        symbol: r.get(3)?,
        spec: r.get(4)?,
        action: r.get(5)?,
        label: r.get(6)?,
        expires_at: r.get(7)?,
        cooldown_mins: r.get(8)?,
        muted: r.get::<_, i64>(9)? != 0,
        drawing_id: r.get(10)?,
        state: r.get(11)?,
        state_detail: r.get(12)?,
        last_checked_at: r.get(13)?,
        last_fired_at: r.get(14)?,
        created_by: r.get(15)?,
        created_at: r.get(16)?,
        seen_news_id: r.get(17)?,
        last_scan_at: r.get(18)?,
        past: r.get::<_, i64>(19)? != 0,
    })
}

impl Store {
    #[allow(clippy::too_many_arguments)]
    pub fn add_watch(
        &self,
        owner: &str,
        kind: &str,
        symbol: &str,
        spec: &str,
        action: &str,
        label: &str,
        expires_at: &str,
        cooldown_mins: i64,
        drawing_id: Option<i64>,
        by: &str,
    ) -> Result<i64> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        let n: i64 = tx.query_row(
            "SELECT COUNT(*) FROM watches WHERE deleted_at IS NULL AND state != 'ended'",
            [],
            |r| r.get(0),
        )?;
        if n >= WATCHES_MAX {
            bail!("{WATCHES_MAX} watches are kept already; delete one first");
        }
        let t = now();
        tx.execute(
            "INSERT INTO watches (owner, kind, symbol, spec, action, label, expires_at, cooldown_mins, drawing_id, created_by, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![owner, kind, symbol, spec, action, label, expires_at, cooldown_mins, drawing_id, by, t],
        )?;
        let id = tx.last_insert_rowid();
        tx.execute(
            "INSERT INTO watch_events (watch_id, at, what, why) VALUES (?1, ?2, 'made', ?3)",
            params![id, t, format!("made by {by}: {label}")],
        )?;
        insert_change_in(
            &tx,
            ("watch", "", &format!("watch {id} ({owner}): {label}"), by),
        )?;
        tx.commit()?;
        Ok(id)
    }

    pub fn watch(&self, id: i64) -> Result<Option<Watch>> {
        Ok(self
            .conn()
            .query_row(
                &format!("SELECT {WATCH_COLS} FROM watches WHERE id = ?1 AND deleted_at IS NULL"),
                params![id],
                watch_row,
            )
            .optional()?)
    }

    pub fn watches(&self) -> Result<Vec<Watch>> {
        let c = self.conn();
        let mut st = c.prepare(&format!(
            "SELECT {WATCH_COLS} FROM watches WHERE deleted_at IS NULL ORDER BY id DESC"
        ))?;
        let rows = st.query_map([], watch_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn set_watch_state(
        &self,
        id: i64,
        state: &str,
        detail: &str,
        checked_at: &str,
        fired: bool,
    ) -> Result<()> {
        self.conn().execute(
            "UPDATE watches SET state = ?2, state_detail = ?3, last_checked_at = ?4, last_fired_at = CASE WHEN ?5 THEN ?4 ELSE last_fired_at END WHERE id = ?1",
            params![id, state, detail, checked_at, fired],
        )?;
        Ok(())
    }

    pub fn add_watch_event(
        &self,
        id: i64,
        at: &str,
        what: &str,
        seen: &str,
        why: &str,
        evidence: &str,
    ) -> Result<()> {
        self.conn().execute(
            "INSERT INTO watch_events (watch_id, at, what, seen, why, evidence) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![id, at, what, seen, why, evidence],
        )?;
        Ok(())
    }

    pub fn change_watch(
        &self,
        id: i64,
        muted: Option<bool>,
        delete: bool,
        by: &str,
    ) -> Result<bool> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        let t = now();
        let n = if delete {
            tx.execute(
                "UPDATE watches SET deleted_at = ?2 WHERE id = ?1 AND deleted_at IS NULL",
                params![id, t],
            )?
        } else {
            tx.execute(
                "UPDATE watches SET muted = ?2 WHERE id = ?1 AND deleted_at IS NULL",
                params![id, muted.unwrap_or(false) as i64],
            )?
        };
        if n == 1 {
            let what = if delete {
                "deleted".to_string()
            } else if muted == Some(true) {
                "muted".to_string()
            } else {
                "unmuted".to_string()
            };
            tx.execute(
                "INSERT INTO watch_events (watch_id, at, what, why) VALUES (?1, ?2, ?3, ?4)",
                params![id, t, what, format!("by {by}")],
            )?;
            insert_change_in(&tx, ("watch", &format!("watch {id}"), &what, by))?;
            tx.commit()?;
        }
        Ok(n == 1)
    }

    pub fn watch_events(
        &self,
        id: i64,
        limit: i64,
    ) -> Result<Vec<serde_json::Map<String, serde_json::Value>>> {
        self.query_json(
            "SELECT id, at, what, seen, why, evidence FROM watch_events WHERE watch_id = ?1 ORDER BY id DESC LIMIT ?2",
            &[&id, &limit],
        )
    }

    pub fn watch_judged_since(&self, id: i64, since: &str) -> Result<i64> {
        Ok(self.conn().query_row(
            "SELECT COUNT(*) FROM watch_events WHERE watch_id = ?1 AND what LIKE 'judged:%' AND at >= ?2",
            params![id, since],
            |r| r.get(0),
        )?)
    }

    fn six_words(&self, sql: &str) -> Result<Vec<SixWords>> {
        let c = self.conn();
        let mut st = c.prepare(sql)?;
        let rows = st.query_map([], |r| r.try_into())?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn strategy_mode_rows(&self) -> Result<Vec<SixWords>> {
        self.six_words(
            "SELECT strategy, mode, live_autonomy, sig, set_by, set_at FROM strategy_modes ORDER BY strategy",
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn set_mode_row(
        &self,
        strategy: &str,
        mode: Mode,
        live_autonomy: &str,
        sig: &str,
        set_at: &str,
        by: &str,
        what: &str,
        before: &str,
        after: &str,
    ) -> Result<()> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        tx.execute(
            "INSERT INTO strategy_modes (strategy, mode, live_autonomy, sig, set_by, set_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
             ON CONFLICT (strategy) DO UPDATE SET mode = ?2, live_autonomy = ?3, sig = ?4, set_by = ?5, set_at = ?6",
            params![strategy, mode.as_str(), live_autonomy, sig, by, set_at],
        )?;
        insert_change_in(&tx, (what, before, after, by))?;
        tx.commit()?;
        Ok(())
    }

    pub fn mode_switch_rows(&self) -> Result<Vec<SixWords>> {
        self.six_words(
            "SELECT strategy, to_mode, sig, set_by, set_at, why FROM mode_switches ORDER BY strategy",
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn set_mode_switch(
        &self,
        strategy: &str,
        to: Mode,
        sig: &str,
        set_at: &str,
        by: &str,
        why: &str,
        words: &str,
    ) -> Result<()> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        tx.execute(
            "INSERT INTO mode_switches (strategy, to_mode, sig, set_by, set_at, why) VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
             ON CONFLICT (strategy) DO UPDATE SET to_mode = ?2, sig = ?3, set_by = ?4, set_at = ?5, why = ?6",
            params![strategy, to.as_str(), sig, by, set_at, why],
        )?;
        insert_change_in(&tx, (&format!("mode_switch.{strategy}"), "", words, by))?;
        tx.commit()?;
        Ok(())
    }

    pub fn set_mode_switch_why(&self, strategy: &str, why: &str) -> Result<()> {
        self.conn().execute(
            "UPDATE mode_switches SET why = ?2 WHERE strategy = ?1",
            params![strategy, why],
        )?;
        Ok(())
    }

    pub fn clear_mode_switch(&self, strategy: &str, by: &str, words: &str) -> Result<bool> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        let n = tx.execute(
            "DELETE FROM mode_switches WHERE strategy = ?1",
            params![strategy],
        )?;
        if n > 0 {
            insert_change_in(
                &tx,
                (&format!("mode_switch.{strategy}"), "waiting", words, by),
            )?;
        }
        tx.commit()?;
        Ok(n > 0)
    }

    pub fn live_account(&self) -> Result<Option<(String, String)>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT account, first_seen_at FROM live_account WHERE id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    }

    pub fn first_live_account(&self, account: &str) -> Result<bool> {
        let n = self.conn().execute(
            "INSERT OR IGNORE INTO live_account (id, account, first_seen_at) VALUES (1, ?1, ?2)",
            params![account, now()],
        )?;
        Ok(n == 1)
    }

    pub fn live_baseline(&self) -> Result<Option<BTreeMap<String, f64>>> {
        let c = self.conn();
        let mut st = c.prepare("SELECT symbol, shares FROM live_baseline")?;
        let rows: BTreeMap<String, f64> = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let set: i64 = c.query_row(
            "SELECT COUNT(*) FROM changes WHERE what = 'live_baseline'",
            [],
            |r| r.get(0),
        )?;
        Ok((set > 0).then_some(rows))
    }

    pub fn set_own_shares(
        &self,
        symbol: &str,
        shares: f64,
        by: &str,
        before: &str,
        words: &str,
    ) -> Result<()> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        tx.execute(
            "INSERT OR REPLACE INTO live_baseline (symbol, shares, recorded_at) VALUES (?1, ?2, ?3)",
            params![symbol, shares, now()],
        )?;
        insert_change_in(&tx, ("live_baseline", before, words, by))?;
        tx.commit()?;
        Ok(())
    }

    pub fn set_live_baseline(&self, held: &BTreeMap<String, f64>, words: &str) -> Result<()> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        let t = now();
        for (sym, sh) in held {
            tx.execute(
                "INSERT OR REPLACE INTO live_baseline (symbol, shares, recorded_at) VALUES (?1, ?2, ?3)",
                params![sym, sh, t],
            )?;
        }
        insert_change_in(
            &tx,
            (
                "live_baseline",
                "",
                words,
                "the program (first live read-back)",
            ),
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn set_watch_past(&self, id: i64, past: bool) -> Result<()> {
        self.conn().execute(
            "UPDATE watches SET past = ?2 WHERE id = ?1",
            params![id, past],
        )?;
        Ok(())
    }

    pub fn set_watch_marks(
        &self,
        id: i64,
        seen_news_id: Option<i64>,
        scan_at: Option<&str>,
    ) -> Result<()> {
        let c = self.conn();
        if let Some(n) = seen_news_id {
            c.execute(
                "UPDATE watches SET seen_news_id = ?2 WHERE id = ?1",
                params![id, n],
            )?;
        }
        if let Some(t) = scan_at {
            c.execute(
                "UPDATE watches SET last_scan_at = ?2 WHERE id = ?1",
                params![id, t],
            )?;
        }
        Ok(())
    }

    pub fn news_max_id(&self) -> Result<i64> {
        Ok(self
            .conn()
            .query_row("SELECT COALESCE(MAX(id), 0) FROM news_items", [], |r| {
                r.get(0)
            })?)
    }

    pub fn set_drawing_watch(&self, drawing: i64, watch: i64) -> Result<()> {
        self.conn().execute(
            "UPDATE drawings SET watch_id = ?2 WHERE id = ?1",
            params![drawing, watch],
        )?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn add_idea(
        &self,
        source: &str,
        kind: &str,
        symbol: &str,
        title: &str,
        why: &str,
        evidence: &str,
        watch_id: Option<i64>,
    ) -> Result<i64> {
        let c = self.conn();
        c.execute(
            "INSERT INTO ideas (source, kind, symbol, title, why, evidence, watch_id, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![source, kind, symbol, title, why, evidence, watch_id, now()],
        )?;
        Ok(c.last_insert_rowid())
    }

    pub fn ideas(&self) -> Result<Vec<serde_json::Map<String, serde_json::Value>>> {
        self.query_json(
            "SELECT * FROM (SELECT id, source, kind, symbol, title, why, evidence, watch_id, status, created_at, decided_at FROM ideas WHERE status = 'new' ORDER BY id DESC LIMIT 200) \
             UNION ALL SELECT * FROM (SELECT id, source, kind, symbol, title, why, evidence, watch_id, status, created_at, decided_at FROM ideas WHERE status != 'new' ORDER BY id DESC LIMIT 20)",
            &[],
        )
    }

    pub fn idea(&self, id: i64) -> Result<Option<serde_json::Map<String, serde_json::Value>>> {
        Ok(self
            .query_json(
                "SELECT id, source, kind, symbol, title, why, evidence, watch_id, status, created_at FROM ideas WHERE id = ?1",
                &[&id],
            )?
            .into_iter()
            .next())
    }

    pub fn decide_idea(&self, id: i64, status: &str, by: &str) -> Result<bool> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        let n = tx.execute(
            "UPDATE ideas SET status = ?2, decided_at = ?3 WHERE id = ?1 AND status = 'new'",
            params![id, status, now()],
        )?;
        if n == 1 {
            insert_change_in(&tx, ("idea", &format!("idea {id} new"), status, by))?;
            tx.commit()?;
        }
        Ok(n == 1)
    }

    pub fn ideas_since(&self, source: &str, since: &str) -> Result<i64> {
        Ok(self.conn().query_row(
            "SELECT COUNT(*) FROM ideas WHERE source = ?1 AND created_at >= ?2",
            params![source, since],
            |r| r.get(0),
        )?)
    }
}

pub type PackRow = (String, String, String, i64, String, String);

impl Store {
    pub fn set_pack(
        &self,
        why: &str,
        text: &str,
        tokens: i64,
        holds: &str,
        left_out: &str,
    ) -> Result<()> {
        let c = self.conn();
        c.execute(
            "INSERT INTO askj_pack (built_at, why, text, tokens, holds, left_out) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![now(), why, text, tokens, holds, left_out],
        )?;
        c.execute(
            "DELETE FROM askj_pack WHERE id NOT IN (SELECT id FROM askj_pack ORDER BY id DESC LIMIT 10)",
            [],
        )?;
        Ok(())
    }

    pub fn pack(&self) -> Result<Option<PackRow>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT built_at, why, text, tokens, holds, left_out FROM askj_pack ORDER BY id DESC LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
            )
            .optional()?)
    }
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Instruction {
    pub id: i64,
    pub strategy: String,
    pub kind: String,
    pub symbol: String,
    pub first_session: String,
    pub last_session: String,
    pub given_by: String,
    pub given_at: String,
    pub note: String,
    pub cancelled_at: Option<String>,
}

impl Store {
    #[allow(clippy::too_many_arguments)]
    pub fn add_instruction(
        &self,
        strategy: &str,
        mode: Mode,
        kind: &str,
        symbol: &str,
        first: &str,
        last: &str,
        by: &str,
        note: &str,
        words: &str,
    ) -> Result<i64> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        tx.execute(
            "INSERT INTO bot_instructions (strategy, mode, kind, symbol, first_session, last_session, given_by, given_at, note) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![strategy, mode.as_str(), kind, symbol, first, last, by, now(), note],
        )?;
        let id = tx.last_insert_rowid();
        insert_change_in(
            &tx,
            (
                "bot_instruction",
                "",
                &format!("{words} (instruction id {id})"),
                by,
            ),
        )?;
        tx.commit()?;
        Ok(id)
    }

    pub fn cancel_instruction(&self, id: i64, by: &str) -> Result<bool> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        let n = tx.execute(
            "UPDATE bot_instructions SET cancelled_at = ?2, cancelled_by = ?3 WHERE id = ?1 AND cancelled_at IS NULL",
            params![id, now(), by],
        )?;
        if n == 1 {
            insert_change_in(
                &tx,
                (
                    "bot_instruction",
                    &format!("instruction id {id} in effect"),
                    "cancelled",
                    by,
                ),
            )?;
            tx.commit()?;
        }
        Ok(n == 1)
    }

    pub fn instructions(
        &self,
        strategy: Option<&str>,
        mode: Mode,
        from: &str,
    ) -> Result<Vec<Instruction>> {
        let c = self.conn();
        let mut st = c.prepare(
            "SELECT id, strategy, kind, symbol, first_session, last_session, given_by, given_at, note, cancelled_at FROM bot_instructions \
             WHERE mode = ?1 AND (?2 IS NULL OR strategy = ?2) AND cancelled_at IS NULL AND last_session >= ?3 ORDER BY id",
        )?;
        let rows = st.query_map(params![mode.as_str(), strategy, from], |r| {
            Ok(Instruction {
                id: r.get(0)?,
                strategy: r.get(1)?,
                kind: r.get(2)?,
                symbol: r.get(3)?,
                first_session: r.get(4)?,
                last_session: r.get(5)?,
                given_by: r.get(6)?,
                given_at: r.get(7)?,
                note: r.get(8)?,
                cancelled_at: r.get(9)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

pub const DRAFT_KEEP_DAYS: i64 = 3;
pub const DRAFTS_OPEN_MAX: i64 = 20;

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct TicketDraft {
    pub id: i64,
    pub symbol: String,
    pub side: String,
    pub shares: i64,
    pub order_type: String,
    pub limit_price: Option<f64>,
    pub note: String,
    pub by: String,
    pub created_at: String,
}

impl Store {
    pub fn chat_conversation(&self) -> Result<i64> {
        Ok(self
            .conn()
            .query_row("SELECT MAX(id) FROM chat_conversations", [], |r| r.get(0))?)
    }

    pub fn new_chat_conversation(&self) -> Result<i64> {
        let c = self.conn();
        c.execute(
            "INSERT INTO chat_conversations (started_at) VALUES (?1)",
            params![now()],
        )?;
        Ok(c.last_insert_rowid())
    }

    pub fn add_chat_message(
        &self,
        conversation: i64,
        role: &str,
        text: &str,
        status: &str,
    ) -> Result<i64> {
        let c = self.conn();
        c.execute(
            "INSERT INTO chat_messages (conversation_id, role, text, status, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![conversation, role, text, status, now()],
        )?;
        Ok(c.last_insert_rowid())
    }

    pub fn set_chat_message(&self, id: i64, text: &str, status: &str, detail: &str) -> Result<()> {
        self.conn().execute(
            "UPDATE chat_messages SET text = ?2, status = ?3, detail = ?4 WHERE id = ?1",
            params![id, text, status, detail],
        )?;
        Ok(())
    }

    pub fn chat_messages(&self, conversation: i64, limit: usize) -> Result<Vec<ChatMessage>> {
        let c = self.conn();
        let mut st = c.prepare(
            "SELECT id, conversation_id, role, text, status, detail, created_at, gear, model, cost_usd FROM chat_messages WHERE conversation_id = ?1 ORDER BY id DESC LIMIT ?2",
        )?;
        let mut rows: Vec<ChatMessage> = st
            .query_map(params![conversation, limit as i64], |r| {
                Ok(ChatMessage {
                    id: r.get(0)?,
                    conversation_id: r.get(1)?,
                    role: r.get(2)?,
                    text: r.get(3)?,
                    status: r.get(4)?,
                    detail: r.get(5)?,
                    created_at: r.get(6)?,
                    gear: r.get(7)?,
                    model: r.get(8)?,
                    cost_usd: r.get(9)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        rows.reverse();
        Ok(rows)
    }

    pub fn add_chat_tool_call(
        &self,
        message: i64,
        tool: &str,
        input: &str,
        output: &str,
        ok: bool,
    ) -> Result<i64> {
        let c = self.conn();
        c.execute(
            "INSERT INTO chat_tool_calls (message_id, tool, input, output, ok, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![message, tool, input, output, ok, now()],
        )?;
        Ok(c.last_insert_rowid())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn add_claude_usage(
        &self,
        day: &str,
        model: &str,
        input: u64,
        output: u64,
        cache_read: u64,
        cache_write: u64,
        cost: f64,
    ) -> Result<()> {
        self.record_claude_usage(
            day,
            model,
            [input, output, cache_read, cache_write],
            cost,
            0,
            "chat",
        )
    }

    pub fn record_claude_usage(
        &self,
        day: &str,
        model: &str,
        tokens: [u64; 4],
        cost: f64,
        message_id: i64,
        purpose: &str,
    ) -> Result<()> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        tx.execute(
            "INSERT INTO claude_usage (day, model, input_tokens, output_tokens, cache_read, cache_write, cost_usd, created_at, message_id, purpose) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![day, model, tokens[0] as i64, tokens[1] as i64, tokens[2] as i64, tokens[3] as i64, cost, now(), message_id, purpose],
        )?;
        if message_id > 0 {
            tx.execute(
                "UPDATE chat_messages SET cost_usd = cost_usd + ?2 WHERE id = ?1",
                params![message_id, cost],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn chat_settings(&self) -> Result<Vec<(String, String, String, String)>> {
        let c = self.conn();
        let mut st =
            c.prepare("SELECT key, value, set_by, set_at FROM chat_settings ORDER BY key")?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn set_chat_settings(&self, changed: &[(String, String, String)], by: &str) -> Result<()> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        let t = now();
        for (k, before, after) in changed {
            tx.execute(
                "INSERT INTO chat_settings (key, value, set_by, set_at) VALUES (?1, ?2, ?3, ?4) ON CONFLICT (key) DO UPDATE SET value = ?2, set_by = ?3, set_at = ?4",
                params![k, after, by, t],
            )?;
            tx.execute(
                "INSERT INTO changes (what, before, after, by, created_at) VALUES ('claude_settings', ?1, ?2, ?3, ?4)",
                params![format!("{k}: {before}"), format!("{k}: {after}"), by, t],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn set_chat_message_gear(&self, id: i64, gear: &str, model: &str) -> Result<()> {
        self.conn().execute(
            "UPDATE chat_messages SET gear = ?2, model = ?3 WHERE id = ?1",
            params![id, gear, model],
        )?;
        Ok(())
    }

    pub fn seal(&self) -> Result<Option<(String, String)>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT digest, snapshot FROM store_seal WHERE id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    }

    pub fn set_seal(&self, digest: &str, snapshot: &str, why: &str) -> Result<()> {
        self.conn().execute(
            "INSERT INTO store_seal (id, digest, snapshot, why, sealed_at) VALUES (1, ?1, ?2, ?3, ?4) ON CONFLICT (id) DO UPDATE SET digest = ?1, snapshot = ?2, why = ?3, sealed_at = ?4",
            params![digest, snapshot, why, now()],
        )?;
        Ok(())
    }

    pub fn news_switches(&self) -> Result<BTreeMap<String, (bool, String, String)>> {
        let c = self.conn();
        let mut st = c.prepare("SELECT code, is_on, set_by, set_at FROM news_switches")?;
        let rows = st.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                (r.get::<_, i64>(1)? != 0, r.get(2)?, r.get(3)?),
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn set_news_switch(&self, code: &str, on: bool, by: &str) -> Result<()> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        let t = now();
        let before: Option<i64> = tx
            .query_row(
                "SELECT is_on FROM news_switches WHERE code = ?1",
                params![code],
                |r| r.get(0),
            )
            .optional()?;
        let word = |b: bool| if b { "on" } else { "off" };
        tx.execute(
            "INSERT INTO news_switches (code, is_on, set_by, set_at) VALUES (?1, ?2, ?3, ?4) ON CONFLICT (code) DO UPDATE SET is_on = ?2, set_by = ?3, set_at = ?4",
            params![code, on as i64, by, t],
        )?;
        if !on {
            tx.execute(
                "DELETE FROM news_items WHERE source = ?1",
                params![format!("IBKR:{code}")],
            )?;
        }
        insert_change_in(
            &tx,
            (
                "news_provider",
                &format!("IBKR:{code} {}", word(before.is_none_or(|b| b != 0))),
                &format!("IBKR:{code} {}", word(on)),
                by,
            ),
        )?;
        tx.commit()?;
        if !on {
            self.invalidate_news_index();
        }
        Ok(())
    }

    pub fn add_vendor_usage(
        &self,
        day: &str,
        vendor: &str,
        units: f64,
        unit: &str,
        message_id: i64,
    ) -> Result<()> {
        self.conn().execute(
            "INSERT INTO vendor_usage (day, vendor, units, unit, message_id, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![day, vendor, units, unit, message_id, now()],
        )?;
        Ok(())
    }

    pub fn claude_spent_month(&self, month: &str) -> Result<f64> {
        Ok(self.conn().query_row(
            "SELECT COALESCE(SUM(cost_usd), 0) FROM claude_usage WHERE day LIKE ?1",
            params![format!("{month}-%")],
            |r| r.get(0),
        )?)
    }

    /// One day's cost of the calls made for one purpose.
    pub fn claude_spent_on(&self, day: &str, purpose: &str) -> Result<f64> {
        Ok(self.conn().query_row(
            "SELECT COALESCE(SUM(cost_usd), 0) FROM claude_usage WHERE day = ?1 AND purpose = ?2",
            params![day, purpose],
            |r| r.get(0),
        )?)
    }

    pub fn claude_spent(&self, day: &str) -> Result<f64> {
        Ok(self.conn().query_row(
            "SELECT COALESCE(SUM(cost_usd), 0) FROM claude_usage WHERE day = ?1",
            params![day],
            |r| r.get(0),
        )?)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn add_ticket_draft(
        &self,
        symbol: &str,
        side: &str,
        shares: i64,
        order_type: &str,
        limit_price: Option<f64>,
        note: &str,
        by: &str,
    ) -> Result<TicketDraft> {
        let c = self.conn();
        let open: i64 = c.query_row(
            "SELECT COUNT(*) FROM ticket_drafts WHERE dismissed_at IS NULL AND created_at > ?1",
            params![stamp(
                chrono::Utc::now() - chrono::Duration::days(DRAFT_KEEP_DAYS)
            )],
            |r| r.get(0),
        )?;
        if open >= DRAFTS_OPEN_MAX {
            bail!(
                "{DRAFTS_OPEN_MAX} prepared tickets are waiting already; the user dismisses one first"
            );
        }
        c.execute(
            "INSERT INTO ticket_drafts (symbol, side, shares, order_type, limit_price, note, by, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![symbol, side, shares, order_type, limit_price, note, by, now()],
        )?;
        let id = c.last_insert_rowid();
        drop(c);
        self.ticket_drafts()?
            .into_iter()
            .find(|d| d.id == id)
            .context("the new draft")
    }

    pub fn ticket_drafts(&self) -> Result<Vec<TicketDraft>> {
        let c = self.conn();
        let mut st = c.prepare(
            "SELECT id, symbol, side, shares, order_type, limit_price, note, by, created_at FROM ticket_drafts WHERE dismissed_at IS NULL AND created_at > ?1 ORDER BY id DESC LIMIT 20",
        )?;
        let since = stamp(chrono::Utc::now() - chrono::Duration::days(DRAFT_KEEP_DAYS));
        let rows = st.query_map(params![since], |r| {
            Ok(TicketDraft {
                id: r.get(0)?,
                symbol: r.get(1)?,
                side: r.get(2)?,
                shares: r.get(3)?,
                order_type: r.get(4)?,
                limit_price: r.get(5)?,
                note: r.get(6)?,
                by: r.get(7)?,
                created_at: r.get(8)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn dismiss_ticket_draft(&self, id: i64) -> Result<bool> {
        Ok(self.conn().execute(
            "UPDATE ticket_drafts SET dismissed_at = ?2 WHERE id = ?1 AND dismissed_at IS NULL",
            params![id, now()],
        )? == 1)
    }
}

#[cfg(test)]
pub(crate) const UNDO_37: &str = "ALTER TABLE orders DROP COLUMN session; ALTER TABLE orders DROP COLUMN limit_day; DROP TABLE account_days;";

/// Opens a store built up to `below`, seeded by `seed`, then migrated to the
/// end: every row of `tables` is kept as it was, 'ended' is taken, junk is
/// not, and each table's status index is back.
#[cfg(test)]
pub(crate) fn status_migration_keeps(
    below: i64,
    seed: &str,
    tables: &[&str],
) -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("station.db");
    // Columns a later migration adds are left out: the rows are compared on
    // the columns the table had before.
    let cols = |c: &Connection, t: &str| -> String {
        let st = c.prepare(&format!("SELECT * FROM {t}")).unwrap();
        st.column_names().join(", ")
    };
    let kept: Vec<String>;
    let dump = |c: &Connection, t: &str, cs: &str| -> Vec<String> {
        let mut st = c
            .prepare(&format!("SELECT {cs} FROM {t} ORDER BY id"))
            .unwrap();
        let n = st.column_count();
        st.query_map([], |r| {
            Ok((0..n)
                .map(|i| format!("{:?}", r.get_ref(i).unwrap()))
                .collect::<Vec<_>>()
                .join("|"))
        })
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
    };
    let before: Vec<Vec<String>> = {
        let c = Connection::open(&path).unwrap();
        c.execute_batch(
            "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL);",
        )
        .unwrap();
        for (v, sql) in MIGRATIONS.iter().filter(|(v, _)| *v < below) {
            c.execute_batch(sql).unwrap();
            c.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, 't')",
                [v],
            )
            .unwrap();
        }
        c.execute_batch(seed).unwrap();
        kept = tables.iter().map(|t| cols(&c, t)).collect();
        tables
            .iter()
            .zip(&kept)
            .map(|(t, cs)| dump(&c, t, cs))
            .collect()
    };
    let s = Store::open(&path).unwrap();
    assert_eq!(s.schema_version().unwrap(), MIGRATIONS.last().unwrap().0);
    {
        let c = s.conn();
        for ((t, rows), cs) in tables.iter().zip(&before).zip(&kept) {
            assert_eq!(rows.len(), 1, "{t}");
            assert_eq!(&dump(&c, t, cs), rows, "{t}");
            c.execute(&format!("UPDATE {t} SET status = 'ended'"), [])
                .unwrap();
            assert!(
                c.execute(&format!("UPDATE {t} SET status = 'junk'"), [])
                    .is_err()
            );
            let ix: i64 = c
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = ?1",
                    [format!("{t}_by_status")],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(ix, 1, "{t}");
        }
    }
    (dir, s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_finished_ibkr_outside_session_order_stops_counting_as_working() {
        for (status, working) in [
            ("filled", false),
            ("cancelled", false),
            ("rejected", false),
            ("gone", false),
            ("sending", true),
            ("working", true),
            ("unknown", true),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("station.db");
            let s = Store::open(&path).unwrap();
            s.insert_order_in(
                &NewOrder {
                    strategy: "me".into(),
                    mode: Mode::Paper,
                    version: "v".into(),
                    order_ref: "me-20261208-SOFI-BUY".into(),
                    parent_ref: None,
                    session_day: "2026-12-08".into(),
                    symbol: "SOFI".into(),
                    side: Side::Buy,
                    shares: 10.0,
                    order_type: "LMT".into(),
                    limit_price: Some(9.5),
                    stop_price: None,
                    est_price: 9.5,
                },
                "extended",
                "2026-12-07",
            )
            .unwrap();
            s.update_order(Mode::Paper, "me-20261208-SOFI-BUY", status, Some(7), "")
                .unwrap();
            assert_eq!(
                !outside_session_working(&path).unwrap().is_empty(),
                working,
                "{status}"
            );
        }
    }

    fn many_news(s: &Store, n: usize, source: &str) {
        let mut c = s.conn();
        let tx = c.transaction().unwrap();
        for i in 0..n {
            tx.execute(
                "INSERT INTO news_items (key, published_at, source, headline, link, fetched_at) VALUES (?1, '2026-11-30T15:00:00Z', ?2, 'h', ?3, 'x')",
                params![format!("{source}|{i}"), source, format!("https://e.x/{source}/{i}")],
            )
            .unwrap();
        }
        tx.commit().unwrap();
    }

    #[test]
    fn a_long_read_of_the_news_holds_the_lock_one_piece_at_a_time() {
        let s = Store::open_in_memory().unwrap();
        many_news(&s, 1234, "FINNHUB");
        many_news(&s, 1100, "ALPACA");
        many_news(&s, 3, "ALPACAX");
        for (sql, uses) in [
            (
                NEWS_CLEANUP_PIECE_SQL,
                "USING INTEGER PRIMARY KEY (rowid>?)",
            ),
            (NEWS_OF_PIECE_SQL, "(key>? AND key<?)"),
            (NEWS_OF_DELETE_SQL, "(key>? AND key<?)"),
            (
                NEWS_AT_TIME_SQL,
                "USING INDEX news_by_time (published_at=? AND rowid<?)",
            ),
            (
                NEWS_BEFORE_TIME_SQL,
                "USING INDEX news_by_time (published_at<?)",
            ),
            (
                NEWS_BRIEF_AT_TIME_SQL,
                "USING INDEX news_by_time (published_at=? AND rowid<?)",
            ),
            (
                NEWS_BRIEF_BEFORE_TIME_SQL,
                "USING INDEX news_by_time (published_at<?)",
            ),
            (
                NEWS_NEXT_SOURCE_SQL,
                "USING COVERING INDEX news_by_source_time (source>?)",
            ),
            (
                NEWS_NEWEST_OF_SOURCE_SQL,
                "USING COVERING INDEX news_by_source_time (source=?)",
            ),
            (
                NEWS_COUNT_OF_SOURCE_SQL,
                "USING COVERING INDEX news_by_source_time (source=?)",
            ),
            (
                NEWS_COUNT_OF_SOURCE_SINCE_SQL,
                "USING COVERING INDEX news_by_source_time (source=? AND published_at>?)",
            ),
            (
                NEWS_TIMES_OF_SOURCE_IN_SEC_SQL,
                "USING COVERING INDEX news_by_source_time (source=? AND published_at>? AND published_at<?)",
            ),
        ] {
            let c = s.conn();
            let mut st = c.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
            let plan: Vec<String> = if sql.contains("?4") {
                st.query_map(params!["a", "b", "c", 1], |r| r.get(3))
                    .unwrap()
                    .map(Result::unwrap)
                    .collect()
            } else if sql == NEWS_TIMES_OF_SOURCE_IN_SEC_SQL {
                st.query_map(params!["a", "b", "c"], |r| r.get(3))
                    .unwrap()
                    .map(Result::unwrap)
                    .collect()
            } else if sql.contains("?3") {
                st.query_map(params!["a", 1, 1], |r| r.get(3))
                    .unwrap()
                    .map(Result::unwrap)
                    .collect()
            } else if matches!(sql, NEWS_BEFORE_TIME_SQL | NEWS_BRIEF_BEFORE_TIME_SQL) {
                st.query_map(params!["a", 1], |r| r.get(3))
                    .unwrap()
                    .map(Result::unwrap)
                    .collect()
            } else if sql == NEWS_COUNT_OF_SOURCE_SINCE_SQL {
                st.query_map(params!["a", "b"], |r| r.get(3))
                    .unwrap()
                    .map(Result::unwrap)
                    .collect()
            } else if !sql.contains("?2") {
                st.query_map(params!["a"], |r| r.get(3))
                    .unwrap()
                    .map(Result::unwrap)
                    .collect()
            } else {
                st.query_map(params![1, 1], |r| r.get(3))
                    .unwrap()
                    .map(Result::unwrap)
                    .collect()
            };
            assert!(plan.iter().any(|p| p.contains(uses)), "{sql}: {plan:?}");
            assert!(
                !plan
                    .iter()
                    .any(|p| p.starts_with("SCAN") || p.contains("TEMP B-TREE")),
                "{sql}: {plan:?}"
            );
        }
        let (mut ids, mut pieces) = (vec![], 0);
        let n = s
            .news_newest_in_pieces(usize::MAX, |p| {
                assert!(p.len() <= NEWS_PIECE);
                assert!(s.conn.try_lock().is_ok(), "the lock is let go");
                pieces += 1;
                ids.extend(p.iter().map(|r| r.id));
                true
            })
            .unwrap();
        assert_eq!((n, ids.len(), pieces), (2337, 2337, 5));
        assert!(ids.windows(2).all(|w| w[0] > w[1]));
        let mut seen = 0;
        s.news_newest_in_pieces(usize::MAX, |_| {
            seen += 1;
            false
        })
        .unwrap();
        assert_eq!(seen, 1);
        let mut links = 0;
        let n = s
            .news_of_in_pieces("ALPACA", |p| {
                assert!(p.len() <= NEWS_PIECE);
                assert!(s.conn.try_lock().is_ok());
                assert!(p.iter().all(|r| r.source == "ALPACA" && r.link.is_some()));
                links += p.len();
                true
            })
            .unwrap();
        assert_eq!((n, links), (1100, 1100));
        assert_eq!(
            s.news_item_sources().unwrap(),
            vec!["ALPACA", "ALPACAX", "FINNHUB"]
        );
        assert_eq!(
            s.news_kept_by_source("2026-11-30T15:00:00Z", "2026-12-01T00:00:00Z")
                .unwrap(),
            vec![
                ("ALPACA".into(), "2026-11-30T15:00:00Z".into(), 1100, 0),
                ("ALPACAX".into(), "2026-11-30T15:00:00Z".into(), 3, 0),
                ("FINNHUB".into(), "2026-11-30T15:00:00Z".into(), 1234, 0),
            ]
        );
        let t_hit = chrono::DateTime::parse_from_rfc3339("2026-11-30T15:00:00Z")
            .unwrap()
            .with_timezone(&chrono::Utc);
        let t_miss = t_hit + chrono::Duration::milliseconds(1);
        let by = s.news_counts_since(false, &[t_hit, t_miss]).unwrap();
        assert!(!by.contains_key("ALPACA"));
        assert_eq!(by.get("FINNHUB"), Some(&(1234, vec![1234, 0])));
        assert_eq!(by.get("ALPACAX"), Some(&(3, vec![3, 0])));
        assert_eq!(s.delete_news_of("ALPACA").unwrap(), 1100);
        assert_eq!(s.count("news_items").unwrap(), 1237);
        assert_eq!(s.delete_news_of("ALPACA").unwrap(), 0);
    }

    fn old_news_for(
        s: &Store,
        topic: Option<&str>,
        symbols: &[String],
        halts_only_for: Option<&[String]>,
        limit: usize,
        screen: bool,
    ) -> Vec<NewsRow> {
        let c = s.conn();
        let mut wh: Vec<String> = vec![];
        let mut args: Vec<String> = vec![];
        if !screen {
            for src in SCREEN_ONLY {
                args.push(src.to_string());
                wh.push(format!("source <> ?{}", args.len()));
            }
        }
        if let Some(t) = topic {
            args.push(format!("%,{t},%"));
            wh.push(format!("topics LIKE ?{}", args.len()));
        }
        if !symbols.is_empty() {
            let mut any = vec![];
            for sym in symbols {
                args.push(format!("%,{sym},%"));
                any.push(format!("symbols LIKE ?{}", args.len()));
            }
            wh.push(format!("({})", any.join(" OR ")));
        }
        let sql = format!(
            "SELECT id, published_at, source, headline, link, symbols, topics FROM news_items {} ORDER BY published_at DESC, id DESC LIMIT 2000",
            if wh.is_empty() {
                String::new()
            } else {
                format!("WHERE {}", wh.join(" AND "))
            }
        );
        let mut st = c.prepare(&sql).unwrap();
        let rows = st
            .query_map(rusqlite::params_from_iter(args.iter()), news_timed_row)
            .unwrap();
        let mut out = vec![];
        for r in rows {
            let (id, published_at, source, headline, link, syms, topics) = r.unwrap();
            let syms = csv_list(&syms);
            let topics = csv_list(&topics);
            if let Some(t) = topic
                && !topics.iter().any(|x| x == t)
            {
                continue;
            }
            if !symbols.is_empty() && !syms.iter().any(|sym| symbols.contains(sym)) {
                continue;
            }
            if let Some(mine) = halts_only_for
                && source == "NASDAQ-HALTS"
                && !syms.iter().any(|sym| mine.contains(sym))
            {
                continue;
            }
            if let Some(l) = &link
                && out
                    .iter()
                    .any(|o: &NewsRow| o.link.as_deref() == Some(l.as_str()))
            {
                continue;
            }
            if out.iter().any(|o: &NewsRow| {
                o.source != source
                    && same_headline_minute(
                        &o.headline,
                        &o.symbols,
                        &o.published_at,
                        &headline,
                        &syms,
                        &published_at,
                    )
            }) {
                continue;
            }
            out.push(NewsRow {
                id,
                published_at,
                source,
                headline,
                link,
                symbols: syms,
                topics,
            });
            if out.len() >= limit {
                break;
            }
        }
        out
    }

    #[test]
    fn news_for_many_symbols_in_one_pass_matches_one_read_each() {
        let s = Store::open_in_memory().unwrap();
        {
            let mut c = s.conn();
            let tx = c.transaction().unwrap();
            let sources = ["FINNHUB", "ALPACA", "GLOBENEWSWIRE", "SEC", "NASDAQ-HALTS"];
            let syms = [
                ",AAA,",
                ",AAA,BBB,",
                ",BBB,",
                ",CCC,AAA,",
                ",",
                ",BUSY,",
                ",BUSY,",
                ",BUSY,AAA,",
            ];
            for i in 0..4200usize {
                let src = sources[i % sources.len()];
                let at = format!(
                    "2026-12-{:02}T{:02}:{:02}:00Z",
                    1 + (i / 400) % 12,
                    (i / 9) % 24,
                    (i / 3) % 60
                );
                let link = i
                    .is_multiple_of(4)
                    .then(|| format!("https://e.x/{}", i / 8));
                let headline = format!("h-{}", i / 2);
                tx.execute(
                    "INSERT INTO news_items (key, published_at, source, headline, link, symbols, topics, fetched_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ',', 'x')",
                    params![format!("{src}|e-{i}"), at, src, headline, link, syms[i % syms.len()]],
                )
                .unwrap();
            }
            tx.commit().unwrap();
        }
        let asked: Vec<String> = ["AAA", "BBB", "CCC", "BUSY", "NONE", "AAA"]
            .iter()
            .map(|x| x.to_string())
            .collect();
        for limit in [0, 1, 10, 20, 50, 3000] {
            let each = s.news_screen_each(&asked, limit).unwrap();
            assert_eq!(each.len(), 5);
            for sym in &asked {
                assert_eq!(
                    each[sym],
                    s.news_screen(None, std::slice::from_ref(sym), None, limit)
                        .unwrap(),
                    "{sym} {limit}"
                );
            }
        }
        assert!(s.news_screen_each(&[], 10).unwrap().is_empty());
        let non_screen = s.news_non_screen_each(&asked, 20).unwrap();
        for sym in &asked {
            assert_eq!(
                non_screen[sym],
                s.news(None, std::slice::from_ref(sym), None, 20).unwrap(),
                "non-screen {sym}"
            );
        }
        // Raw SQL insert bypasses news_rev and must still refresh the symbol index.
        let before_rev = s.news_rev();
        s.conn()
            .execute(
                "INSERT INTO news_items (key, published_at, source, headline, link, symbols, topics, fetched_at) VALUES ('SEC|raw-new', '2026-12-20T12:00:00Z', 'SEC', 'Raw insert', NULL, ',AAA,RAWONLY,', ',', 'x')",
                [],
            )
            .unwrap();
        assert_eq!(s.news_rev(), before_rev);
        let after_raw = s
            .news_screen_each(&["RAWONLY".into(), "AAA".into()], 5)
            .unwrap();
        assert_eq!(after_raw["RAWONLY"][0].headline, "Raw insert");
        assert_eq!(after_raw["AAA"][0].headline, "Raw insert");
        assert!(s.set_news_headline("SEC|raw-new", "Edited insert").unwrap());
        assert!(s.news_rev() > before_rev);
        assert_eq!(
            s.news_screen(None, &["RAWONLY".into()], None, 5).unwrap()[0].headline,
            "Edited insert"
        );
        let gone = s.delete_news_of("SEC").unwrap();
        assert!(gone > 0);
        assert!(
            s.news_screen(None, &["RAWONLY".into()], None, 5)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn filtered_news_in_pieces_matches_the_single_query() {
        let s = std::sync::Arc::new(Store::open_in_memory().unwrap());
        {
            let mut c = s.conn();
            let tx = c.transaction().unwrap();
            tx.execute(
                "INSERT INTO news_items (key, published_at, source, headline, link, symbols, topics, fetched_at) VALUES ('FINNHUB|rare', '2026-11-10T10:00:00Z', 'FINNHUB', 'Rare old match', NULL, ',RARE,', ',', 'x')",
                [],
            )
            .unwrap();
            let sources = [
                "FINNHUB",
                "ALPACA",
                "FRB",
                "FRB-MP",
                "ECB",
                "IBKR:BRFG",
                "NASDAQ-HALTS",
            ];
            let syms = [",GLDM,", ",SPY,AAPL,", ",AAPL,", ",", ",OTHER,"];
            let tops = [",MARKETS,", ",FED,", ",OIL,", ",FED,MARKETS,", ","];
            for i in 0..2600usize {
                let src = sources[i % sources.len()];
                let at = if (900..1550).contains(&i) {
                    "2026-11-29T14:00:00Z".to_string()
                } else {
                    format!(
                        "2026-11-{:02}T{:02}:{:02}:00Z",
                        12 + (i / 160) % 17,
                        (i / 7) % 24,
                        i % 60
                    )
                };
                let link = if matches!(src, "FRB" | "FRB-MP") {
                    Some(format!("https://www.federalreserve.gov/r/{}", i / 2))
                } else if i.is_multiple_of(11) {
                    Some(format!("https://e.x/{i}"))
                } else {
                    None
                };
                let sym = if src == "NASDAQ-HALTS" {
                    if i.is_multiple_of(3) {
                        ",GLDM,"
                    } else {
                        ",HALT,"
                    }
                } else {
                    syms[i % syms.len()]
                };
                let top = if src == "NASDAQ-HALTS" {
                    ","
                } else {
                    tops[i % tops.len()]
                };
                tx.execute(
                    "INSERT INTO news_items (key, published_at, source, headline, link, symbols, topics, fetched_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'x')",
                    params![format!("{src}|seed-{i}"), at, src, format!("h-{i}"), link, sym, top],
                )
                .unwrap();
            }
            tx.commit().unwrap();
        }
        let mine = ["GLDM".to_string(), "SPY".to_string()];
        let aapl = ["AAPL".to_string()];
        let rare = ["RARE".to_string()];
        let halt = ["HALT".to_string()];
        let none = vec!["MISSING".to_string()];
        let empty: [String; 0] = [];
        for (topic, symbols, halts) in [
            (None, &empty[..], Some(&mine[..])),
            (None, &mine[..], Some(&mine[..])),
            (Some("MARKETS"), &empty[..], Some(&mine[..])),
            (Some("FED"), &empty[..], Some(&mine[..])),
            (Some("OIL"), &empty[..], Some(&mine[..])),
            (None, &aapl[..], None),
            (None, &rare[..], None),
            (None, &halt[..], None),
            (None, &none[..], None),
        ] {
            for limit in [5, 60, 200] {
                assert_eq!(
                    s.news(topic, symbols, halts, limit).unwrap(),
                    old_news_for(&s, topic, symbols, halts, limit, false),
                    "news {topic:?} {symbols:?} {limit}"
                );
                assert_eq!(
                    s.news_screen(topic, symbols, halts, limit).unwrap(),
                    old_news_for(&s, topic, symbols, halts, limit, true),
                    "screen {topic:?} {symbols:?} {limit}"
                );
            }
        }
        assert_eq!(s.news(None, &rare, None, 60).unwrap().len(), 1);

        many_news(&s, 30_000, "FINNHUB");
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let reader = std::thread::spawn({
            let (s, done, none) = (s.clone(), done.clone(), none.clone());
            move || {
                for _ in 0..3 {
                    assert!(s.news_screen(None, &none, None, 60).unwrap().is_empty());
                }
                done.store(true, std::sync::atomic::Ordering::SeqCst);
            }
        });
        let (mut most, mut writes) = (std::time::Duration::ZERO, 0);
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !done.load(std::sync::atomic::Ordering::SeqCst) && std::time::Instant::now() < end {
            let t = std::time::Instant::now();
            s.probe_write().unwrap();
            most = most.max(t.elapsed());
            writes += 1;
        }
        assert!(done.load(std::sync::atomic::Ordering::SeqCst));
        reader.join().unwrap();
        assert!(writes > 5, "{writes}");
        assert!(most < std::time::Duration::from_millis(40), "{most:?}");
    }

    #[test]
    fn news_cleanup_batches_by_row_id_and_releases_the_lock() {
        let s = std::sync::Arc::new(Store::open_in_memory().unwrap());
        s.set_news_switch("BRFG", false, "jeszie").unwrap();
        s.set_news_switch("DJ-N", false, "jeszie").unwrap();
        s.set_news_switch("FLY", true, "jeszie").unwrap();
        {
            let mut c = s.conn();
            let tx = c.transaction().unwrap();
            let sources = [
                ("IBKR:BRFG", ",MARKETS,"),
                ("IBKR:DJ-N", ",FED,"),
                ("IBKR:FLY", ",MARKETS,"),
                ("NASDAQ-HALTS", ",MARKETS,"),
                ("NASDAQ-HALTS", ","),
                ("FRB", ",FED,"),
            ];
            for i in 0..1800usize {
                let (src, top) = sources[i % sources.len()];
                tx.execute(
                    "INSERT INTO news_items (key, published_at, source, headline, topics, fetched_at) VALUES (?1, '2026-11-30T15:00:00Z', ?2, 'h', ?3, 'x')",
                    params![format!("c|{i}"), src, top],
                )
                .unwrap();
            }
            tx.commit().unwrap();
        }
        assert_eq!(s.news_cleanup().unwrap(), 600);
        assert_eq!(s.count("news_items").unwrap(), 1200);
        let left = s
            .query_json(
                "SELECT source, topics, COUNT(*) AS n FROM news_items GROUP BY source, topics ORDER BY source",
                &[],
            )
            .unwrap();
        assert_eq!(
            serde_json::json!(left),
            serde_json::json!([
                {"source": "FRB", "topics": ",FED,", "n": 300},
                {"source": "IBKR:FLY", "topics": ",MARKETS,", "n": 300},
                {"source": "NASDAQ-HALTS", "topics": ",", "n": 600},
            ])
        );
        assert_eq!(s.news_cleanup().unwrap(), 0);

        many_news(&s, 25_000, "FINNHUB");
        many_news(&s, 5_000, "IBKR:BRFG");
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let cleaner = std::thread::spawn({
            let (s, done) = (s.clone(), done.clone());
            move || {
                assert_eq!(s.news_cleanup().unwrap(), 5_000);
                done.store(true, std::sync::atomic::Ordering::SeqCst);
            }
        });
        let (mut most, mut writes) = (std::time::Duration::ZERO, 0);
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !done.load(std::sync::atomic::Ordering::SeqCst) && std::time::Instant::now() < end {
            let t = std::time::Instant::now();
            s.probe_write().unwrap();
            most = most.max(t.elapsed());
            writes += 1;
        }
        assert!(done.load(std::sync::atomic::Ordering::SeqCst));
        cleaner.join().unwrap();
        assert!(writes > 5, "{writes}");
        assert!(most < std::time::Duration::from_millis(40), "{most:?}");
    }

    #[test]
    fn give_way_parks_without_spinning_and_wakes_when_served() {
        let s = std::sync::Arc::new(Store::open_in_memory().unwrap());
        assert_eq!(s.give_way_waits(), 0);

        let ready = std::sync::Arc::new(std::sync::Barrier::new(2));
        let holder = {
            let (s, ready) = (s.clone(), ready.clone());
            std::thread::spawn(move || {
                let _c = s.conn();
                ready.wait();
                std::thread::sleep(std::time::Duration::from_millis(15));
            })
        };
        ready.wait();
        let waiter = {
            let s = s.clone();
            std::thread::spawn(move || {
                let _c = s.conn();
            })
        };
        while s.turn.0.lock().unwrap().waiting == 0 {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let t = std::time::Instant::now();
        let waits = s.give_way_waits();
        let woke = t.elapsed();
        holder.join().unwrap();
        waiter.join().unwrap();
        assert!((1..=3).contains(&waits), "{waits}");
        assert!(woke < std::time::Duration::from_millis(45), "{woke:?}");
        assert_eq!(s.give_way_waits(), 0);

        let ready = std::sync::Arc::new(std::sync::Barrier::new(2));
        let holder = {
            let (s, ready) = (s.clone(), ready.clone());
            std::thread::spawn(move || {
                let _c = s.conn();
                ready.wait();
                std::thread::sleep(std::time::Duration::from_millis(80));
            })
        };
        ready.wait();
        let waiter = {
            let s = s.clone();
            std::thread::spawn(move || {
                let _c = s.conn();
            })
        };
        while s.turn.0.lock().unwrap().waiting == 0 {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let t = std::time::Instant::now();
        let waits = s.give_way_waits();
        let took = t.elapsed();
        holder.join().unwrap();
        waiter.join().unwrap();
        assert!((1..=3).contains(&waits), "{waits}");
        assert!(took >= std::time::Duration::from_millis(45), "{took:?}");
        assert!(took < std::time::Duration::from_millis(75), "{took:?}");
    }

    #[test]
    fn a_write_waits_for_one_piece_of_a_long_read_at_most() {
        let s = std::sync::Arc::new(Store::open_in_memory().unwrap());
        many_news(&s, 40_000, "FINNHUB");
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let reader = std::thread::spawn({
            let (s, done) = (s.clone(), done.clone());
            move || {
                for _ in 0..3 {
                    s.news_newest_in_pieces(usize::MAX, |_| true).unwrap();
                }
                done.store(true, std::sync::atomic::Ordering::SeqCst);
            }
        });
        let (mut most, mut writes) = (std::time::Duration::ZERO, 0);
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !done.load(std::sync::atomic::Ordering::SeqCst) && std::time::Instant::now() < end {
            let t = std::time::Instant::now();
            s.probe_write().unwrap();
            most = most.max(t.elapsed());
            writes += 1;
        }
        assert!(
            done.load(std::sync::atomic::Ordering::SeqCst),
            "the read did not finish in 20 seconds"
        );
        reader.join().unwrap();
        eprintln!("a write waited {most:?} at most, over {writes} writes");
        assert!(writes > 10, "{writes}");
        assert!(most < std::time::Duration::from_millis(40), "{most:?}");
    }

    fn money() -> BTreeMap<String, f64> {
        [("bot1", 5000.0), ("bot1_ai", 5000.0), ("claude", 5000.0)]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect()
    }

    fn order(r: &str, side: Side, shares: f64) -> NewOrder {
        NewOrder {
            strategy: "bot1".into(),
            mode: Mode::Paper,
            version: "v".into(),
            order_ref: r.into(),
            parent_ref: None,
            session_day: "2026-11-27".into(),
            symbol: "QQQM".into(),
            side,
            shares,
            order_type: "LMT".into(),
            limit_price: Some(100.0),
            stop_price: None,
            est_price: 100.0,
        }
    }

    fn monday() -> Store {
        let s = Store::open_in_memory().unwrap();
        s.seed_books(Mode::Paper, &money()).unwrap();
        for who in ["bot1", "bot1_ai"] {
            let r = format!("{who}-20261130-GLDM-BUY");
            s.insert_order(&NewOrder {
                strategy: who.into(),
                order_ref: r.clone(),
                symbol: "GLDM".into(),
                shares: 69.0,
                session_day: "2026-11-30".into(),
                ..order(&r, Side::Buy, 69.0)
            })
            .unwrap();
            s.record_fill(&Fill {
                mode: Mode::Paper,
                order_ref: r.clone(),
                exec_id: format!("x-{who}"),
                symbol: "GLDM".into(),
                side: Side::Buy,
                shares: 69.0,
                price: 71.5,
                commission: 1.0,
                filled_at: "2026-11-30T14:30:00Z".into(),
            })
            .unwrap();
        }
        s
    }

    fn read_back(s: &Store, who: &str) -> BookReset {
        let b = s.book(who, Mode::Paper).unwrap().unwrap();
        BookReset {
            strategy: who.into(),
            money: b.money,
            cash: b.cash,
            held: s.positions(who, Mode::Paper).unwrap(),
        }
    }

    #[test]
    fn a_paper_book_reset_is_flat_at_its_money_with_no_order_or_fill_and_said() {
        let s = monday();
        let before = (s.count("orders").unwrap(), s.count("fills").unwrap());
        let claude = s.book("claude", Mode::Paper).unwrap();
        let resets = [read_back(&s, "bot1"), read_back(&s, "bot1_ai")];
        assert_eq!(resets[0].held_words(), "69 GLDM at $71.50 average");
        for who in ["bot1", "bot1_ai"] {
            s.set_halt(who, Mode::Paper, "books_mismatch", "GLDM: 138 against 0")
                .unwrap();
        }
        s.reset_paper_books("2026-12-01", &resets, "the paper account was reset", "t")
            .unwrap();
        for who in ["bot1", "bot1_ai"] {
            let b = s.book(who, Mode::Paper).unwrap().unwrap();
            assert_eq!((b.money, b.cash), (5000.0, 5000.0));
            assert!(s.positions(who, Mode::Paper).unwrap().is_empty());
        }
        assert!(s.all_positions(Mode::Paper).unwrap().is_empty());
        assert_eq!(s.halts(None, Mode::Paper).unwrap().len(), 2);
        assert_eq!(s.book("claude", Mode::Paper).unwrap(), claude);
        assert_eq!(
            (s.count("orders").unwrap(), s.count("fills").unwrap()),
            before
        );
        let notes = s.notes(BOOKS_RESET, Some("2026-12-01")).unwrap();
        assert_eq!(notes.len(), 2);
        let kept: serde_json::Value = serde_json::from_str(&notes[0].text).unwrap();
        assert_eq!(kept["before"]["held"][0]["shares"], 69.0);
        assert!((kept["before"]["cash"].as_f64().unwrap() - 65.5).abs() < 1e-6);
        let changes = s
            .query_json(
                "SELECT before, after FROM changes WHERE what = 'paper_books_reset' ORDER BY id",
                &[],
            )
            .unwrap();
        assert_eq!(changes.len(), 2);
        assert!(changes[0]["before"].as_str().unwrap().contains("69 GLDM"));
        assert!(
            changes[0]["after"]
                .as_str()
                .unwrap()
                .contains("holds nothing")
        );
        let again = s.reset_paper_books("2026-12-01", &[read_back(&s, "bot1")], "x", "t");
        assert!(again.unwrap_err().to_string().contains("already reset"));
    }

    #[test]
    fn a_paper_book_reset_writes_all_or_nothing() {
        let s = monday();
        let mut stale = read_back(&s, "bot1_ai");
        stale.cash += 1.0;
        let r = s.reset_paper_books("2026-12-01", &[read_back(&s, "bot1"), stale], "x", "t");
        assert!(
            r.unwrap_err()
                .to_string()
                .contains("changed after it was read")
        );
        assert_eq!(s.position("bot1", Mode::Paper, "GLDM").unwrap(), 69.0);
        assert!(s.notes(BOOKS_RESET, None).unwrap().is_empty());
        assert_eq!(s.count("changes").unwrap(), 0);
    }

    #[test]
    fn two_processes_running_a_new_migration_at_once_both_succeed() {
        let dir = std::env::temp_dir().join(format!("ts-migrate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("station.db");
        {
            let s = Store::open(&db).unwrap();
            s.conn()
                .execute_batch(
                    "DELETE FROM schema_migrations WHERE version = 14; DROP TABLE bot_instructions;",
                )
                .unwrap();
        }
        let hs: Vec<_> = (0..4)
            .map(|_| {
                let db = db.clone();
                std::thread::spawn(move || Store::open(&db).map(|_| ()))
            })
            .collect();
        for h in hs {
            h.join().unwrap().unwrap();
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_order_keeps_its_session_and_limit_day_and_the_guard_counts_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data/station.db");
        let s = Store::open(&path).unwrap();
        let mut a = order("me-20261208-QQQM-BUY", Side::Buy, 2.0);
        a.session_day = "2026-12-08".into();
        s.insert_order_in(&a, "extended", "2026-12-07").unwrap();
        let mut b = order("me-20261208-QQQM-SELL", Side::Sell, 1.0);
        b.session_day = "2026-12-08".into();
        s.insert_order(&b).unwrap();
        assert_eq!(
            s.limit_day_value("bot1", Mode::Paper, "2026-12-07")
                .unwrap(),
            200.0
        );
        assert_eq!(
            s.limit_day_value("bot1", Mode::Paper, "2026-12-08")
                .unwrap(),
            100.0
        );
        assert_eq!(
            s.day_value("bot1", Mode::Paper, "2026-12-08").unwrap(),
            300.0
        );
        assert_eq!(
            s.order_session(Mode::Paper, "me-20261208-QQQM-BUY")
                .unwrap(),
            Some(("extended".into(), "2026-12-07".into()))
        );
        assert_eq!(
            s.order_session(Mode::Paper, "me-20261208-QQQM-SELL")
                .unwrap(),
            Some(("regular".into(), "2026-12-08".into()))
        );
        let lines = outside_session_working(&path).unwrap();
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].contains("me-20261208-QQQM-BUY extended sending"));
        s.update_order(Mode::Paper, "me-20261208-QQQM-BUY", "working", Some(7), "")
            .unwrap();
        assert_eq!(outside_session_working(&path).unwrap().len(), 1);
        s.update_order(Mode::Paper, "me-20261208-QQQM-BUY", "cancelled", None, "")
            .unwrap();
        assert!(outside_session_working(&path).unwrap().is_empty());
        drop(s);
        let old = dir.path().join("old.db");
        let c = Connection::open(&old).unwrap();
        c.execute_batch(
            "CREATE TABLE orders (id INTEGER PRIMARY KEY, order_ref TEXT, status TEXT);
             INSERT INTO orders (order_ref, status) VALUES ('x', 'working');",
        )
        .unwrap();
        drop(c);
        assert!(outside_session_working(&old).unwrap().is_empty());
        let c = Connection::open(&old).unwrap();
        let n: i64 = c
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE name = 'schema_migrations'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 0);
    }

    #[test]
    fn migrates_once_and_survives_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data/station.db");
        {
            let s = Store::open(&path).unwrap();
            assert_eq!(s.schema_version().unwrap(), MIGRATIONS.last().unwrap().0);
            s.seed_books(Mode::Paper, &money()).unwrap();
            s.insert_order(&order("r1", Side::Buy, 1.0)).unwrap();
        }
        let s = Store::open(&path).unwrap();
        assert_eq!(s.schema_version().unwrap(), MIGRATIONS.last().unwrap().0);
        assert_eq!(s.count("orders").unwrap(), 1);
    }

    #[test]
    fn three_books_seeded_and_never_reset() {
        let s = Store::open_in_memory().unwrap();
        s.seed_books(Mode::Paper, &money()).unwrap();
        assert_eq!(s.books(Mode::Paper).unwrap().len(), 3);
        assert!(s.books(Mode::Live).unwrap().is_empty());
        s.insert_order(&order("r1", Side::Buy, 2.0)).unwrap();
        s.record_fill(&Fill {
            mode: Mode::Paper,
            order_ref: "r1".into(),
            exec_id: "e1".into(),
            symbol: "QQQM".into(),
            side: Side::Buy,
            shares: 2.0,
            price: 100.0,
            commission: 1.0,
            filled_at: now(),
        })
        .unwrap();
        s.seed_books(Mode::Paper, &money()).unwrap();
        assert_eq!(s.book("bot1", Mode::Paper).unwrap().unwrap().cash, 4799.0);
    }

    #[test]
    fn duplicate_reference_is_refused_by_the_index() {
        let s = Store::open_in_memory().unwrap();
        assert!(matches!(
            s.insert_order(&order("r1", Side::Buy, 1.0)).unwrap(),
            Insert::Inserted(_)
        ));
        assert_eq!(
            s.insert_order(&order("r1", Side::Buy, 1.0)).unwrap(),
            Insert::Duplicate
        );
        let mut live = order("r1", Side::Buy, 1.0);
        live.mode = Mode::Live;
        assert!(matches!(
            s.insert_order(&live).unwrap(),
            Insert::Inserted(_)
        ));
    }

    #[test]
    fn fills_book_once_and_move_position_and_cash() {
        let s = Store::open_in_memory().unwrap();
        s.seed_books(Mode::Paper, &money()).unwrap();
        s.insert_order(&order("b", Side::Buy, 10.0)).unwrap();
        let f = Fill {
            mode: Mode::Paper,
            order_ref: "b".into(),
            exec_id: "e1".into(),
            symbol: "QQQM".into(),
            side: Side::Buy,
            shares: 4.0,
            price: 100.0,
            commission: 1.0,
            filled_at: now(),
        };
        assert_eq!(s.record_fill(&f).unwrap(), FillOutcome::Booked);
        assert_eq!(s.record_fill(&f).unwrap(), FillOutcome::AlreadyBooked);
        assert_eq!(
            s.order_by_ref(Mode::Paper, "b").unwrap().unwrap().status,
            "sending"
        );
        let f2 = Fill {
            exec_id: "e2".into(),
            shares: 6.0,
            price: 110.0,
            ..f.clone()
        };
        assert_eq!(s.record_fill(&f2).unwrap(), FillOutcome::Booked);
        assert_eq!(
            s.order_by_ref(Mode::Paper, "b").unwrap().unwrap().status,
            "filled"
        );
        assert_eq!(s.position("bot1", Mode::Paper, "QQQM").unwrap(), 10.0);
        let p = &s.positions("bot1", Mode::Paper).unwrap()[0];
        assert!((p.avg_price - 106.0).abs() < 1e-9);
        assert!(
            (s.book("bot1", Mode::Paper).unwrap().unwrap().cash - (5000.0 - 1060.0 - 2.0)).abs()
                < 1e-9
        );
        let stray = Fill {
            order_ref: "nobody".into(),
            exec_id: "e3".into(),
            ..f
        };
        assert_eq!(s.record_fill(&stray).unwrap(), FillOutcome::UnknownOrder);
        assert_eq!(s.count("fills").unwrap(), 2);
    }

    #[test]
    fn working_and_day_totals() {
        let s = Store::open_in_memory().unwrap();
        s.insert_order(&order("a", Side::Buy, 3.0)).unwrap();
        s.insert_order(&order("b", Side::Sell, 2.0)).unwrap();
        let mut stop = order("a-STOP", Side::Sell, 3.0);
        stop.parent_ref = Some("a".into());
        stop.order_type = "STP".into();
        s.insert_order(&stop).unwrap();
        assert!(
            s.working_order("bot1", Mode::Paper, "QQQM", Side::Buy)
                .unwrap()
                .is_some()
        );
        assert_eq!(s.working_buy_value("bot1", Mode::Paper).unwrap(), 300.0);
        assert_eq!(
            s.working_sell_shares("bot1", Mode::Paper, "QQQM").unwrap(),
            2.0
        );
        assert_eq!(
            s.day_value("bot1", Mode::Paper, "2026-11-27").unwrap(),
            500.0
        );
        s.update_order(Mode::Paper, "a", "cancelled", Some(7), "")
            .unwrap();
        assert!(
            s.working_order("bot1", Mode::Paper, "QQQM", Side::Buy)
                .unwrap()
                .is_none()
        );
        assert_eq!(
            s.day_value("bot1", Mode::Paper, "2026-11-27").unwrap(),
            500.0
        );
        s.update_order(Mode::Paper, "b", "rejected", None, "")
            .unwrap();
        assert_eq!(
            s.day_value("bot1", Mode::Paper, "2026-11-27").unwrap(),
            300.0
        );
    }

    #[test]
    fn skip_reasons_are_a_fixed_list() {
        let s = Store::open_in_memory().unwrap();
        for r in SkipReason::ALL {
            s.insert_skip(&Skip {
                strategy: "bot1".into(),
                mode: Mode::Paper,
                version: "v".into(),
                order_ref: "r".into(),
                symbol: "QQQM".into(),
                side: Side::Buy,
                shares: 1.0,
                reason: r,
                detail: String::new(),
            })
            .unwrap();
        }
        assert_eq!(s.count("skips").unwrap(), 13);
        let bad = s.conn().execute(
            "INSERT INTO skips (strategy, mode, version, order_ref, symbol, side, shares, reason, created_at) \
             VALUES ('bot1', 'paper', 'v', 'r', 'X', 'BUY', 1, 'because', 'now')",
            [],
        );
        assert!(bad.is_err());
    }

    #[test]
    fn a_sell_never_takes_a_position_below_zero() {
        let s = Store::open_in_memory().unwrap();
        s.seed_books(Mode::Paper, &money()).unwrap();
        s.insert_order(&order("b", Side::Buy, 2.0)).unwrap();
        s.insert_order(&order("s", Side::Sell, 3.0)).unwrap();
        let buy = Fill {
            mode: Mode::Paper,
            order_ref: "b".into(),
            exec_id: "e1".into(),
            symbol: "QQQM".into(),
            side: Side::Buy,
            shares: 2.0,
            price: 100.0,
            commission: 1.0,
            filled_at: "t".into(),
        };
        assert_eq!(s.record_fill(&buy).unwrap(), FillOutcome::Booked);
        let sell = Fill {
            order_ref: "s".into(),
            exec_id: "e2".into(),
            side: Side::Sell,
            shares: 3.0,
            ..buy.clone()
        };
        assert_eq!(
            s.record_fill(&sell).unwrap(),
            FillOutcome::WouldGoNegative { held: 2.0 }
        );
        assert_eq!(s.position("bot1", Mode::Paper, "QQQM").unwrap(), 2.0);
        assert_eq!(s.count("fills").unwrap(), 1);
        assert!((s.book("bot1", Mode::Paper).unwrap().unwrap().cash - 4799.0).abs() < 1e-9);
    }

    #[test]
    fn halts_set_once_and_clear() {
        let s = Store::open_in_memory().unwrap();
        assert!(
            s.set_halt("bot1", Mode::Paper, "books_mismatch", "x")
                .unwrap()
        );
        assert!(
            !s.set_halt("bot1", Mode::Paper, "books_mismatch", "y")
                .unwrap()
        );
        let h = s.halts(Some("bot1"), Mode::Paper).unwrap();
        assert_eq!(h.len(), 1);
        assert_eq!(h[0].detail, "y");
        assert!(s.halts(Some("bot1"), Mode::Live).unwrap().is_empty());
        assert_eq!(
            s.clear_halt("bot1", Mode::Paper, "books_mismatch", "reconcile")
                .unwrap(),
            1
        );
        assert!(s.halts(None, Mode::Paper).unwrap().is_empty());
    }

    #[test]
    fn interest_is_charged_once_a_night_on_borrowed_money() {
        let s = Store::open_in_memory().unwrap();
        s.seed_books(Mode::Paper, &money()).unwrap();
        let f = |b: f64| b * 0.055 / 360.0;
        assert_eq!(
            s.charge_interest("bot1", Mode::Paper, "2026-11-27", 0.055, f)
                .unwrap(),
            0.0
        );
        s.conn()
            .execute("UPDATE books SET cash = -1000 WHERE strategy = 'bot1'", [])
            .unwrap();
        assert_eq!(
            s.book("bot1", Mode::Paper).unwrap().unwrap().borrowed(),
            1000.0
        );
        let a = s
            .charge_interest("bot1", Mode::Paper, "2026-11-27", 0.055, f)
            .unwrap();
        assert!((a - 1000.0 * 0.055 / 360.0).abs() < 1e-12);
        assert_eq!(
            s.charge_interest("bot1", Mode::Paper, "2026-11-27", 0.055, f)
                .unwrap(),
            0.0
        );
        let cash = s.book("bot1", Mode::Paper).unwrap().unwrap().cash;
        assert!((cash - (-1000.0 - a)).abs() < 1e-12);
    }

    #[test]
    fn moo_sell_proceeds_and_stops() {
        let s = Store::open_in_memory().unwrap();
        let mut sell = order("s", Side::Sell, 3.0);
        sell.order_type = "MOO".into();
        s.insert_order(&sell).unwrap();
        let mut stop = order("x-STOP", Side::Sell, 3.0);
        stop.order_type = "STP".into();
        s.insert_order(&stop).unwrap();
        assert_eq!(
            s.working_moo_sell_value("bot1", Mode::Paper, "2026-11-27")
                .unwrap(),
            300.0
        );
        assert_eq!(
            s.working_moo_sell_value("bot1", Mode::Paper, "2026-11-28")
                .unwrap(),
            0.0
        );
        assert_eq!(
            s.working_stops("bot1", Mode::Paper, "QQQM").unwrap().len(),
            1
        );
        assert_eq!(
            s.working_sell_shares("bot1", Mode::Paper, "QQQM").unwrap(),
            3.0
        );
        assert!(
            s.working_order("bot1", Mode::Paper, "QQQM", Side::Sell)
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn the_screen_hash_is_set_once() {
        let s = Store::open_in_memory().unwrap();
        assert_eq!(s.screen_hash().unwrap(), None);
        assert!(s.set_screen_hash_once("$argon2id$a", "t").unwrap());
        assert!(!s.set_screen_hash_once("$argon2id$b", "t").unwrap());
        assert_eq!(s.screen_hash().unwrap().as_deref(), Some("$argon2id$a"));
        s.conn().execute("DELETE FROM screen_auth", []).unwrap();
        assert!(s.password_ever_set().unwrap());
        assert!(!s.set_screen_hash_once("$argon2id$c", "t").unwrap());
        assert_eq!(s.screen_hash().unwrap(), None);
        s.replace_screen_hash("$argon2id$d", "reset", "t").unwrap();
        assert_eq!(s.screen_hash().unwrap().as_deref(), Some("$argon2id$d"));
        assert_eq!(s.count("changes").unwrap(), 2);
    }

    #[test]
    fn sessions_are_kept_ended_pruned_and_capped() {
        let s = Store::open_in_memory().unwrap();
        let row = |k: &str, started: &str, ends: &str, pw: &str| SessionRow {
            key_hash: k.into(),
            started: started.into(),
            ends: ends.into(),
            password: pw.into(),
        };
        let t0 = "2026-12-01T10:00:00.000Z";
        s.session_add(&row("a", t0, "2026-12-08T10:00:00.000Z", "p1"), t0, 3)
            .unwrap();
        assert_eq!(
            s.session("a").unwrap(),
            Some(row("a", t0, "2026-12-08T10:00:00.000Z", "p1"))
        );
        assert_eq!(s.session("b").unwrap(), None);
        s.session_add(&row("b", t0, "2026-12-01T11:00:00.000Z", "p1"), t0, 3)
            .unwrap();
        let t1 = "2026-12-01T12:00:00.000Z";
        s.session_add(&row("c", t1, "2026-12-08T12:00:00.000Z", "p2"), t1, 3)
            .unwrap();
        assert_eq!(s.session("a").unwrap(), None);
        assert_eq!(s.session("b").unwrap(), None);
        for (k, t) in [
            ("d", "2026-12-01T12:00:01.000Z"),
            ("e", "2026-12-01T12:00:02.000Z"),
        ] {
            s.session_add(&row(k, t, "2026-12-08T12:00:00.000Z", "p2"), t, 3)
                .unwrap();
        }
        s.session_add(
            &row(
                "f",
                "2026-12-01T12:00:03.000Z",
                "2026-12-08T12:00:00.000Z",
                "p2",
            ),
            "2026-12-01T12:00:03.000Z",
            3,
        )
        .unwrap();
        assert_eq!(s.session("c").unwrap(), None);
        for k in ["d", "e", "f"] {
            assert!(s.session(k).unwrap().is_some(), "{k}");
        }
        s.session_end("d").unwrap();
        assert_eq!(s.session("d").unwrap(), None);
        assert_eq!(
            s.sessions_prune("2026-12-09T00:00:00.000Z", "p2").unwrap(),
            2
        );
        s.session_add(&row("g", t1, "2026-12-08T12:00:00.000Z", "p2"), t1, 3)
            .unwrap();
        s.replace_screen_hash("$argon2id$x", "reset", "t").unwrap();
        assert_eq!(s.session("g").unwrap(), None, "a new password ends all");
        s.session_add(&row("h", t1, "2026-12-08T12:00:00.000Z", "p3"), t1, 3)
            .unwrap();
        assert_eq!(s.sessions_end_all().unwrap(), 1);
        assert_eq!(s.session("h").unwrap(), None);
    }

    #[test]
    fn migration_5_marks_a_password_already_set() {
        let s = Store::open_in_memory().unwrap();
        s.conn()
            .execute_batch(
                "DELETE FROM schema_migrations WHERE version >= 5 AND version <> 37; DROP TABLE signin_keys; DROP TABLE book_adjustments; DROP TABLE reconcile_orders; DROP TABLE reconcile_fills; DROP TABLE schwab_orders; DROP TABLE schwab_limits; DROP TABLE schwab_drafts; DROP TABLE schwab_trading; DROP TABLE research_tries; DROP TABLE research_gate_log; DROP TABLE kalshi_orders; DROP TABLE kalshi_fills; DROP TABLE kalshi_event_caps; DROP TABLE kalshi_limits; DROP TABLE kalshi_stops; DROP TABLE kalshi_day_loss; DROP TABLE kalshi_live_trading; DROP TABLE mode_switches; DROP TABLE strategy_modes; DROP TABLE live_account; DROP TABLE live_baseline; DROP TABLE askj_pack; DROP TABLE watches; DROP TABLE watch_events; DROP TABLE ideas; DROP TABLE bot_instructions; DROP TABLE vendor_usage; DROP TABLE store_seal; DROP TABLE news_switches; DROP TABLE chat_settings; DROP TABLE ticket_drafts; DROP TABLE claude_usage; DROP TABLE chat_tool_calls; DROP TABLE chat_messages; DROP TABLE chat_conversations; DROP TABLE news_items; DROP TABLE news_sources; DROP TABLE watchlist_items; DROP TABLE watchlists; DROP TABLE drawings; DROP TABLE drawing_changes; DROP TABLE screen_marks; DROP TABLE limit_settings; DROP TABLE last_good; DROP TABLE fills_taken_back; \
                 ALTER TABLE allowances DROP COLUMN expires_at; ALTER TABLE allowances DROP COLUMN revoked_at; \
                 ALTER TABLE fills DROP COLUMN shares_before; ALTER TABLE fills DROP COLUMN avg_before; ALTER TABLE fills DROP COLUMN status_before; \
                 INSERT INTO screen_auth (id, hash, created_at) VALUES (1, 'h', '2026-11-27T22:36:15.876Z');",
            )
            .unwrap();
        s.migrate().unwrap();
        assert!(s.password_ever_set().unwrap());
        assert_eq!(s.screen_hash().unwrap().as_deref(), Some("h"));
        assert_eq!(
            s.screen_hash_set_at().unwrap().as_deref(),
            Some("2026-11-27T22:36:15.876Z")
        );
    }

    #[test]
    fn an_allowance_is_used_once() {
        let s = Store::open_in_memory().unwrap();
        let at = chrono::DateTime::parse_from_rfc3339("2026-11-27T21:00:00Z")
            .unwrap()
            .with_timezone(&chrono::Utc);
        assert_eq!(
            s.open_allowance("me", Mode::Paper, "MSFT", at).unwrap(),
            None
        );
        let id = s
            .add_allowance(
                "me",
                Mode::Paper,
                "msft",
                "2999-01-01T00:00:00.000Z",
                at,
                ("allowance", "", "id {id}", "t"),
            )
            .unwrap();
        assert!(
            s.add_allowance(
                "me",
                Mode::Paper,
                "MSFT",
                "2999-01-01T00:00:00.000Z",
                at,
                ("allowance", "", "", "t")
            )
            .is_err()
        );
        assert_eq!(
            s.open_allowance("me", Mode::Paper, "MSFT", at).unwrap(),
            Some(id)
        );
        assert_eq!(
            s.open_allowance("bot1", Mode::Paper, "MSFT", at).unwrap(),
            None
        );
        assert_eq!(
            s.open_allowance("me", Mode::Live, "MSFT", at).unwrap(),
            None
        );
        assert!(s.use_allowance(id, "me-20261130-MSFT-BUY").unwrap());
        assert!(!s.use_allowance(id, "again").unwrap());
        assert_eq!(
            s.open_allowance("me", Mode::Paper, "MSFT", at).unwrap(),
            None
        );
        let old = s
            .add_allowance(
                "me",
                Mode::Paper,
                "MSFT",
                "2020-01-01T00:00:00.000Z",
                at,
                ("allowance", "", "", "t"),
            )
            .unwrap();
        assert_eq!(
            s.open_allowance("me", Mode::Paper, "MSFT", at).unwrap(),
            None
        );
        assert!(s.revoke_allowance(old, "x", "t").unwrap());
        let id = s
            .add_allowance(
                "me",
                Mode::Paper,
                "MSFT",
                "2999-01-01T00:00:00.000Z",
                at,
                ("allowance", "", "", "t"),
            )
            .unwrap();
        assert!(s.revoke_allowance(id, "taken back", "t").unwrap());
        assert!(!s.revoke_allowance(id, "again", "t").unwrap());
        assert_eq!(
            s.open_allowance("me", Mode::Paper, "MSFT", at).unwrap(),
            None
        );
        let id = s
            .add_allowance(
                "me",
                Mode::Paper,
                "MSFT",
                "2026-11-30T21:00:00.000Z",
                at,
                ("allowance", "", "", "t"),
            )
            .unwrap();
        assert_eq!(
            s.open_allowance("me", Mode::Paper, "MSFT", at).unwrap(),
            Some(id)
        );
        let later = at + chrono::Duration::days(5);
        assert_eq!(
            s.open_allowance("me", Mode::Paper, "MSFT", later).unwrap(),
            None
        );
    }

    #[test]
    fn a_fill_booked_by_hand_is_taken_back_exactly_and_kept() {
        let s = Store::open_in_memory().unwrap();
        s.seed_books(Mode::Paper, &money()).unwrap();
        let fill = |r: &str, id: &str, side, sh, p| Fill {
            mode: Mode::Paper,
            order_ref: r.into(),
            exec_id: id.into(),
            symbol: "QQQM".into(),
            side,
            shares: sh,
            price: p,
            commission: 1.0,
            filled_at: "2026-11-27T14:30:00Z".into(),
        };
        s.insert_order(&order("b1", Side::Buy, 10.0)).unwrap();
        s.record_fill(&fill("b1", "api-1", Side::Buy, 4.0, 99.0))
            .unwrap();
        let book = |s: &Store| s.book("bot1", Mode::Paper).unwrap().unwrap().cash;
        let pos = |s: &Store| {
            let p = s
                .query_json(
                    "SELECT shares, avg_price FROM positions WHERE strategy = 'bot1'",
                    &[],
                )
                .unwrap();
            (
                p[0]["shares"].as_f64().unwrap(),
                p[0]["avg_price"].as_f64().unwrap(),
            )
        };
        let (cash0, pos0) = (book(&s), pos(&s));
        let status0 = s.order_by_ref(Mode::Paper, "b1").unwrap().unwrap().status;
        let f = fill("b1", "manual-b1-x", Side::Buy, 6.0, 101.37);
        let out = s
            .record_manual_fill(&f, "bot1", "note", ("manual_fill", "", "w", "t"))
            .unwrap();
        assert_eq!(out, FillOutcome::Booked);
        assert_eq!(
            s.order_by_ref(Mode::Paper, "b1").unwrap().unwrap().status,
            "filled"
        );
        assert!(
            s.take_back_manual_fill(Mode::Paper, "api-1", "x", "t", false)
                .is_err()
        );
        s.take_back_manual_fill(
            Mode::Paper,
            "manual-b1-x",
            "typed the wrong price",
            "t",
            false,
        )
        .unwrap();
        assert_eq!(book(&s), cash0);
        assert_eq!(pos(&s), pos0);
        assert_eq!(
            s.order_by_ref(Mode::Paper, "b1").unwrap().unwrap().status,
            status0
        );
        assert_eq!(s.fills(Mode::Paper, "b1").unwrap().len(), 1);
        assert_eq!(s.count("changes").unwrap(), 2);
        let kept = s
            .query_json("SELECT why, shares, price FROM fills_taken_back", &[])
            .unwrap();
        assert_eq!(kept[0]["why"], "typed the wrong price");
        s.insert_order(&order("s1", Side::Sell, 4.0)).unwrap();
        let before = pos(&s);
        s.record_manual_fill(
            &fill("s1", "manual-s1-x", Side::Sell, 4.0, 102.0),
            "bot1",
            "n",
            ("manual_fill", "", "w", "t"),
        )
        .unwrap();
        assert_eq!(pos(&s).0, 0.0);
        s.take_back_manual_fill(Mode::Paper, "manual-s1-x", "no such sale", "t", false)
            .unwrap();
        assert_eq!(pos(&s), before);
        assert_eq!(book(&s), cash0);
        s.record_manual_fill(&f, "bot1", "n", ("manual_fill", "", "w", "t"))
            .unwrap();
        s.insert_order(&order("b2", Side::Buy, 1.0)).unwrap();
        s.record_fill(&fill("b2", "api-2", Side::Buy, 1.0, 100.0))
            .unwrap();
        assert!(
            s.take_back_manual_fill(Mode::Paper, "manual-b1-x", "x", "t", false)
                .is_err()
        );
        s.take_back_manual_fill(Mode::Paper, "manual-b1-x", "x", "t", true)
            .unwrap();
        let (sh, avg) = pos(&s);
        assert_eq!(sh, 5.0);
        assert!((avg - 99.2).abs() < 1e-9, "{avg}");
        assert!((book(&s) - (cash0 - 101.0)).abs() < 1e-9);
        let b2 = s
            .query_json(
                "SELECT shares_before, avg_before FROM fills WHERE exec_id = 'api-2'",
                &[],
            )
            .unwrap();
        assert_eq!(b2[0]["shares_before"], 4.0);
        assert_eq!(b2[0]["avg_before"], 99.0);
    }

    #[test]
    fn book_money_moves_cash_by_the_same_amount() {
        let s = Store::open_in_memory().unwrap();
        s.seed_books(Mode::Paper, &money()).unwrap();
        let before = s.book("bot1", Mode::Paper).unwrap().unwrap();
        assert_eq!(
            s.set_book_money("bot1", Mode::Paper, before.money + 1000.0, "t")
                .unwrap(),
            (before.money, before.money + 1000.0)
        );
        let after = s.book("bot1", Mode::Paper).unwrap().unwrap();
        assert_eq!(after.cash, before.cash + 1000.0);
        assert!(s.set_book_money("nobody", Mode::Paper, 1.0, "t").is_err());
        s.conn()
            .execute("UPDATE books SET cash = 100 WHERE strategy = 'bot1'", [])
            .unwrap();
        let e = s.set_book_money("bot1", Mode::Paper, 1.0, "t").unwrap_err();
        assert!(e.to_string().contains("below zero"), "{e}");
        assert_eq!(s.count("changes").unwrap(), 1);
    }

    #[test]
    fn query_json_reads_only() {
        let s = Store::open_in_memory().unwrap();
        s.seed_books(Mode::Paper, &money()).unwrap();
        let rows = s
            .query_json(
                "SELECT strategy, cash FROM books WHERE mode = ?1",
                &[&"paper"],
            )
            .unwrap();
        assert!(!rows.is_empty() && rows[0].contains_key("cash"));
        for bad in [
            "DELETE FROM books",
            "UPDATE books SET cash = 0",
            "SELECT 1; DELETE FROM books",
            "INSERT INTO notes (strategy) VALUES ('x')",
        ] {
            assert!(s.query_json(bad, &[]).is_err(), "{bad}");
        }
        assert!(s.count("books").unwrap() > 0);
    }
    #[test]
    fn watchlists_are_named_lists_kept_in_the_store() {
        let s = Store::open_in_memory().unwrap();
        let first = s.watchlists().unwrap();
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].name, "Bot 1");
        let syms: Vec<_> = first[0].items.iter().map(|i| i.symbol.as_str()).collect();
        assert_eq!(syms, ["GLDM", "QQQM", "QQQ", "XLC", "XLY"]);
        let l = s.create_watchlist("Gold", "jeszie").unwrap();
        assert!(
            s.create_watchlist("Gold", "claude").is_err(),
            "names are unique"
        );
        let l = s.add_watch_item(l.id, "GLD", "fund", "jeszie").unwrap();
        let l = s.add_watch_item(l.id, "NEM", "stock", "claude").unwrap();
        assert_eq!(l.items.len(), 2);
        assert_eq!(l.items[1].added_by, "claude");
        assert!(s.add_watch_item(l.id, "X", "crypto", "jeszie").is_err());
        let l = s.remove_watch_item(l.id, "GLD").unwrap();
        assert_eq!(l.items.len(), 1);
        assert!(s.delete_watchlist(l.id).unwrap());
        assert!(s.watchlist(l.id).unwrap().is_none());
        assert!(s.add_watch_item(l.id, "GLD", "fund", "jeszie").is_err());
        s.create_watchlist("Gold", "jeszie").unwrap();
    }
    #[test]
    fn a_future_date_is_clamped_and_old_matches_are_found_behind_new_rows() {
        let s = Store::open_in_memory().unwrap();
        let now = chrono::Utc::now();
        let future = stamp(now + chrono::Duration::days(30));
        let old = stamp(now - chrono::Duration::days(2));
        let none: Vec<String> = vec![];
        let fed = vec!["FED".to_string()];
        s.add_news(
            &[
                NewNews {
                    key: "f",
                    published_at: &future,
                    source: "FRB",
                    headline: "From the future",
                    link: None,
                    symbols: &none,
                    topics: &none,
                },
                NewNews {
                    key: "o",
                    published_at: &old,
                    source: "FRB",
                    headline: "An older Fed item",
                    link: None,
                    symbols: &none,
                    topics: &fed,
                },
            ],
            now,
        )
        .unwrap();
        let f = s.news(None, &[], None, 5).unwrap();
        let fut = f.iter().find(|r| r.headline == "From the future").unwrap();
        assert!(
            fut.published_at <= stamp(now + chrono::Duration::minutes(5)),
            "{}",
            fut.published_at
        );
        let keys: Vec<String> = (0..2100).map(|i| format!("n{i}")).collect();
        let at = stamp(now);
        for chunk in keys.chunks(NEWS_PER_READ) {
            let rows: Vec<NewNews<'_>> = chunk
                .iter()
                .map(|k| NewNews {
                    key: k,
                    published_at: &at,
                    source: "ECB",
                    headline: "x",
                    link: None,
                    symbols: &none,
                    topics: &none,
                })
                .collect();
            s.add_news(&rows, now).unwrap();
        }
        let fed_rows = s.news(Some("FED"), &[], None, 10).unwrap();
        assert_eq!(fed_rows.len(), 1);
        assert_eq!(fed_rows[0].headline, "An older Fed item");
    }

    #[test]
    fn news_is_kept_without_bodies_filtered_and_merged() {
        let s = Store::open_in_memory().unwrap();
        let soon = (chrono::Utc::now() - chrono::Duration::hours(1)).to_rfc3339();
        let old = (chrono::Utc::now() - chrono::Duration::days(40)).to_rfc3339();
        let g = vec!["GLDM".to_string()];
        let q = vec!["QQQ".to_string()];
        let fed = vec!["FED".to_string()];
        let none: Vec<String> = vec![];
        let n = s
            .add_news(
                &[
                    NewNews {
                        key: "a",
                        published_at: &soon,
                        source: "FRB",
                        headline: "Fed holds",
                        link: Some("https://x.example/a"),
                        symbols: &none,
                        topics: &fed,
                    },
                    NewNews {
                        key: "b",
                        published_at: &soon,
                        source: "IBKR:BRFG",
                        headline: "Gold fund inflows",
                        link: None,
                        symbols: &g,
                        topics: &none,
                    },
                    NewNews {
                        key: "c",
                        published_at: &old,
                        source: "FRB",
                        headline: "Too old",
                        link: None,
                        symbols: &none,
                        topics: &fed,
                    },
                ],
                chrono::Utc::now(),
            )
            .unwrap();
        assert_eq!(n, 3);
        assert_eq!(
            s.news(None, &[], None, 50).unwrap().len(),
            2,
            "older than 30 days is dropped"
        );
        assert_eq!(
            s.news(Some("FED"), &[], None, 50).unwrap()[0].headline,
            "Fed holds"
        );
        assert_eq!(s.news(None, &g, None, 50).unwrap().len(), 1);
        assert_eq!(
            s.add_news(
                &[NewNews {
                    key: "b",
                    published_at: &soon,
                    source: "IBKR:BRFG",
                    headline: "Gold fund inflows",
                    link: None,
                    symbols: &q,
                    topics: &none
                }],
                chrono::Utc::now()
            )
            .unwrap(),
            0
        );
        assert_eq!(
            s.news(None, &q, None, 50).unwrap()[0].symbols,
            ["GLDM", "QQQ"]
        );
        s.set_news_source("FRB", "Fed", "feed", "public domain", false, "HTTP 404", 0)
            .unwrap();
        s.set_news_source("FRB", "Fed", "feed", "public domain", true, "", 20)
            .unwrap();
        s.set_news_source("FRB", "Fed", "feed", "public domain", false, "timeout", 0)
            .unwrap();
        let src = &s.news_sources().unwrap()[0];
        assert_eq!(src.state, "down");
        assert!(src.last_ok.is_some(), "the last good read is kept");
    }

    #[test]
    fn chart_settings_keeps_one_versioned_row() {
        let s = Store::open_in_memory().unwrap();
        assert!(
            s.schema_version().unwrap() >= 41,
            "chart_settings (0041) is applied"
        );
        assert_eq!(s.chart_settings().unwrap(), None);
        let r1 = s.set_chart_settings(1, "{\"version\":1}").unwrap();
        assert_eq!(r1.version, 1);
        assert_eq!(r1.body, "{\"version\":1}");
        let r2 = s
            .set_chart_settings(1, "{\"version\":1,\"updated\":true}")
            .unwrap();
        assert_eq!(r2.body, "{\"version\":1,\"updated\":true}");
        assert_eq!(s.chart_settings().unwrap(), Some(r2));
    }

    #[test]
    fn preheld_sale_loss_uses_broker_average_cost() {
        let fill = || TicketGuardFill {
            symbol: "SPY".into(),
            side: "sell".into(),
            status: "sent".into(),
            qty: Some("2".into()),
            price: Some("90".into()),
            sent_at: "2026-12-08T15:00:00.000Z".into(),
            read_at: "2026-12-08T15:01:00.000Z".into(),
        };
        let costs = BTreeMap::from([("SPY".into(), 100.0)]);
        let activity = risk_activity(
            vec![fill()],
            "2026-12-08T04:00:00.000Z",
            "2026-12-07T21:00:00.000Z",
            &costs,
        );
        assert_eq!(
            activity.last_loss_at.as_deref(),
            Some(fill().read_at.as_str())
        );
        assert!(!activity.cooldown_unchecked);
        assert_eq!(activity.realized, Some(vec![-20.0]));

        let missing = risk_activity(
            vec![fill()],
            "2026-12-08T04:00:00.000Z",
            "2026-12-07T21:00:00.000Z",
            &BTreeMap::new(),
        );
        assert_eq!(missing.last_loss_at, None);
        assert!(missing.cooldown_unchecked);
        assert_eq!(missing.realized, None);
    }

    #[test]
    fn a_round_trip_is_one_trade_on_the_day_it_was_sent_and_an_oversold_lot_recovers() {
        let row = |side: &str, qty: &str, price: &str, sent_at: &str| TicketGuardFill {
            symbol: "SPY".into(),
            side: side.into(),
            status: "sent".into(),
            qty: Some(qty.into()),
            price: Some(price.into()),
            sent_at: sent_at.into(),
            read_at: "2026-12-09T16:00:00.000Z".into(),
        };
        let rows = vec![
            // Yesterday: sold past the tracked lot with no broker cost; read again only today.
            row("sell", "5", "90", "2026-12-08T15:00:00.000Z"),
            // Today: one round trip closed by two sells.
            row("buy", "2", "100", "2026-12-09T15:00:00.000Z"),
            row("sell", "1", "90", "2026-12-09T15:10:00.000Z"),
            row("sell", "1", "95", "2026-12-09T15:20:00.000Z"),
        ];
        let a = risk_activity(
            rows,
            "2026-12-09T09:00:00.000Z",
            "2026-12-08T21:00:00.000Z",
            &BTreeMap::new(),
        );
        assert!(
            !a.cooldown_unchecked,
            "yesterday's unknown sale stays yesterday's"
        );
        assert_eq!(a.realized, Some(vec![-10.0, -5.0]));
        assert_eq!(a.closed_trades, Some(vec![-15.0]));
    }

    #[test]
    fn a_sale_sent_after_the_close_counts_on_the_day_it_filled() {
        let row = |side: &str, price: &str, sent_at: &str, read_at: &str| TicketGuardFill {
            symbol: "SPY".into(),
            side: side.into(),
            status: "sent".into(),
            qty: Some("1".into()),
            price: Some(price.into()),
            sent_at: sent_at.into(),
            read_at: read_at.into(),
        };
        // Monday: bought at 100; a market SELL sent at 18:00 NY waits for Tuesday's open.
        let rows = |sale_read: &str| {
            vec![
                row(
                    "buy",
                    "100",
                    "2026-12-07T15:00:00.000Z",
                    "2026-12-07T15:01:00.000Z",
                ),
                row("sell", "90", "2026-12-07T23:00:00.000Z", sale_read),
            ]
        };
        let tue = risk_activity(
            rows("2026-12-08T14:31:00.000Z"),
            "2026-12-08T09:00:00.000Z",
            "2026-12-07T21:00:00.000Z",
            &BTreeMap::new(),
        );
        assert_eq!(tue.realized, Some(vec![-10.0]));
        assert_eq!(tue.closed_trades, Some(vec![-10.0]));
        // Read again on Wednesday, it stays Tuesday's.
        let wed = risk_activity(
            rows("2026-12-09T15:00:00.000Z"),
            "2026-12-09T09:00:00.000Z",
            "2026-12-08T21:00:00.000Z",
            &BTreeMap::new(),
        );
        assert_eq!(wed.realized, Some(vec![]));
    }

    #[test]
    fn daily_guards_keep_the_morning_check_when_settings_are_saved() {
        let s = Store::open_in_memory().unwrap();
        assert!(s.schema_version().unwrap() >= 45);
        assert_eq!(s.ticket_guard_daily().unwrap(), None);
        let started = s.set_ticket_guard_morning_check("2026-12-04").unwrap();
        assert!(!started.giveback_on);
        assert_eq!(started.giveback_pct.as_deref(), Some("50"));
        assert_eq!(started.giveback_min_peak.as_deref(), Some("100"));
        assert_eq!(started.strikes, Some(3));
        assert_eq!(started.no_buys_before.as_deref(), Some("09:45"));
        assert_eq!(started.no_buys_after.as_deref(), Some("15:30"));
        let row = s
            .set_ticket_guard_daily(&TicketGuardDailyInput {
                giveback_on: true,
                giveback_pct: Some("40"),
                giveback_min_peak: Some("250"),
                strikes_on: true,
                strikes: Some(4),
                morning_check_on: true,
                trading_hours_on: true,
                no_buys_before: Some("10:00"),
                no_buys_after: Some("15:00"),
            })
            .unwrap();
        assert!(row.giveback_on);
        assert_eq!(row.giveback_pct.as_deref(), Some("40"));
        assert_eq!(row.giveback_min_peak.as_deref(), Some("250"));
        assert_eq!(row.strikes, Some(4));
        assert!(row.morning_check_on);
        assert!(row.trading_hours_on);
        assert_eq!(row.morning_check_day.as_deref(), Some("2026-12-04"));
        assert_eq!(s.ticket_guard_daily().unwrap(), Some(row));
    }

    #[test]
    fn ticket_guards_and_stops_round_trip() {
        let s = Store::open_in_memory().unwrap();
        assert!(s.schema_version().unwrap() >= 44);
        assert_eq!(s.ticket_guards().unwrap(), None);
        assert_eq!(s.ticket_guard_risk().unwrap(), None);
        let row = s
            .set_ticket_guards(true, false, Some("50"), Some("0.25"))
            .unwrap();
        assert!(row.stop_required);
        assert!(!row.no_avg_down);
        assert_eq!(row.default_risk_dollars.as_deref(), Some("50"));
        assert_eq!(row.default_stop_offset.as_deref(), Some("0.25"));
        assert_eq!(s.ticket_guards().unwrap(), Some(row));
        assert_eq!(s.ticket_guard_stop("ref-1").unwrap(), None);
        s.set_ticket_guard_stop("ref-1", "99.50").unwrap();
        assert_eq!(
            s.ticket_guard_stop("ref-1").unwrap().as_deref(),
            Some("99.50")
        );
        let risk = s
            .set_ticket_guard_risk(&TicketGuardRiskInput {
                daily_loss_on: true,
                daily_loss_dollars: Some("300"),
                max_trades_on: true,
                max_trades_per_day: Some(5),
                cooldown_on: true,
                cooldown_minutes: Some(15),
                fat_finger_on: true,
                fat_finger_pct: Some("25"),
                fat_finger_dollars: Some("5000"),
                stale_quote_on: true,
                stale_quote_seconds: Some(10),
            })
            .unwrap();
        assert!(risk.daily_loss_on);
        assert_eq!(risk.daily_loss_dollars.as_deref(), Some("300"));
        assert_eq!(risk.max_trades_per_day, Some(5));
        assert_eq!(risk.cooldown_minutes, Some(15));
        assert_eq!(risk.fat_finger_pct.as_deref(), Some("25"));
        assert_eq!(risk.fat_finger_dollars.as_deref(), Some("5000"));
        assert_eq!(risk.stale_quote_seconds, Some(10));
        assert_eq!(s.ticket_guard_risk().unwrap(), Some(risk));
    }

    #[test]
    fn cross_source_dedupe_suppresses_duplicates_without_hiding_from_non_screen_readers() {
        let s = Store::open_in_memory().unwrap();
        let now = chrono::Utc::now();
        let m_early = "2026-12-06T15:10:03.000Z";
        let m_late = "2026-12-06T15:10:48.000Z";
        let aapl = vec!["AAPL".to_string()];
        let none: Vec<String> = vec![];

        let (n1, p1) = s
            .add_news_pushed(
                &[NewNews {
                    key: "ALPACA|1",
                    published_at: m_early,
                    source: "ALPACA",
                    headline: "Apple launches new studio display",
                    link: Some("https://www.benzinga.com/1"),
                    symbols: &aapl,
                    topics: &none,
                }],
                now,
            )
            .unwrap();
        assert_eq!((n1, p1.len()), (1, 1));

        let (n2, p2) = s
            .add_news_pushed(
                &[NewNews {
                    key: "FINNHUB|99",
                    published_at: m_late,
                    source: "FINNHUB",
                    headline: "BREAKING: Apple launches new studio display!",
                    link: Some("https://finnhub.example/99"),
                    symbols: &aapl,
                    topics: &none,
                }],
                now,
            )
            .unwrap();
        assert_eq!((n2, p2.len()), (1, 0));
        assert_eq!(s.news_screen(None, &aapl, None, 20).unwrap().len(), 1);
        let non_screen = s.news(None, &aapl, None, 20).unwrap();
        assert_eq!(non_screen.len(), 1);
        assert_eq!(non_screen[0].source, "FINNHUB");

        let (n3, p3) = s
            .add_news_pushed(
                &[
                    NewNews {
                        key: "WIREALPHA|7",
                        published_at: m_late,
                        source: "WIREALPHA",
                        headline: "Apple launches new studio display",
                        link: None,
                        symbols: &aapl,
                        topics: &none,
                    },
                    NewNews {
                        key: "IBKR|DJ-N$2",
                        published_at: m_late,
                        source: "IBKR:DJ-N",
                        headline: "Apple launches new studio display -2-",
                        link: None,
                        symbols: &aapl,
                        topics: &none,
                    },
                ],
                now,
            )
            .unwrap();
        assert_eq!((n3, p3.len()), (2, 0));
        assert_eq!(s.news_screen(None, &aapl, None, 20).unwrap().len(), 1);
        assert_eq!(s.news(None, &aapl, None, 20).unwrap().len(), 1);
    }
    #[test]
    fn a_release_marketnewsapi_gives_again_minutes_apart_shows_once() {
        let s = Store::open_in_memory().unwrap();
        let now = chrono::Utc::now();
        let ago = |m| stamp(now - chrono::Duration::minutes(m));
        let (plmf, none) = (vec!["PLMF".to_string()], Vec::<String>::new());
        let add = |key: &str, at: &str, headline: &str, link: Option<&str>, symbols: &[String]| {
            let one = NewNews {
                key,
                published_at: at,
                source: key.split('|').next().unwrap(),
                headline,
                link,
                symbols,
                topics: &none,
            };
            s.add_news_pushed(&[one], now).unwrap().1.len()
        };
        let listed = |of: &[String]| s.news_screen(None, of, None, 50).unwrap();
        const DEAL: &str = "Palmfield Foods to be acquired by Oakridge Partners";
        const WIN: &str = "Palmfield Foods wins a contract";
        // Another minute and link: one story, whichever source has it first.
        assert_eq!(
            add(
                "WIREALPHA|1",
                &ago(30),
                DEAL,
                Some("https://a.example/1"),
                &plmf
            ),
            1
        );
        assert_eq!(
            add(
                "MARKETNEWS|1",
                &ago(27),
                DEAL,
                Some("https://b.example/1"),
                &plmf
            ),
            0
        );
        assert_eq!(add("MARKETNEWS|2", &ago(20), WIN, None, &plmf), 1);
        assert_eq!(add("FINNHUB|2", &ago(17), WIN, None, &plmf), 0);
        assert_eq!(listed(&plmf).len(), 2);
        assert_eq!(listed(&[]).len(), 2);
        // Two other sources keep to the minute, and a day later it is another story.
        assert_eq!(add("ALPACA|2", &ago(14), WIN, None, &plmf), 0);
        assert_eq!(add("MARKETNEWS|3", &ago(20 + 7 * 60), WIN, None, &plmf), 1);
        assert_eq!(
            add(
                "WIREALPHA|4",
                &ago(9),
                "Oakridge names a chief",
                None,
                &plmf
            ),
            1
        );
        assert_eq!(
            add("FINNHUB|4", &ago(6), "Oakridge names a chief", None, &plmf),
            1
        );
        // The same link: told again only when it brings the ticker.
        let link = Some("https://a.example/5");
        assert_eq!(
            add(
                "WIREALPHA|5",
                &ago(5),
                "Palmfield Foods recalls bread",
                link,
                &none
            ),
            1
        );
        let before = listed(&[]).len();
        assert_eq!(
            add(
                "MARKETNEWS|5",
                &ago(4),
                "PLMF recalls its bread",
                link,
                &plmf
            ),
            1
        );
        assert_eq!(
            add("FINNHUB|5", &ago(4), "A recall of bread", link, &plmf),
            0
        );
        assert_eq!(listed(&[]).len(), before);
        assert!(listed(&plmf).iter().any(|r| r.link.as_deref() == link));
        // Its own copy of each, by the headline and then by the link.
        for (of, copy) in [
            ("WIREALPHA|1", Some("MARKETNEWS|1")),
            ("MARKETNEWS|2", Some("MARKETNEWS|2")),
            ("FINNHUB|2", Some("MARKETNEWS|2")),
            ("MARKETNEWS|3", Some("MARKETNEWS|3")),
            ("WIREALPHA|4", None),
            ("WIREALPHA|5", Some("MARKETNEWS|5")),
        ] {
            let row = s.query_json("SELECT id FROM news_items WHERE key = ?1", &[&of]);
            let id = row.unwrap()[0]["id"].as_i64().unwrap();
            assert_eq!(s.news_retold(id).unwrap().as_deref(), copy, "{of}");
        }
        assert_eq!(s.news_retold(999).unwrap(), None);
    }

    #[test]
    fn update_and_correction_headlines_are_not_collapsed() {
        let s = Store::open_in_memory().unwrap();
        let now = chrono::Utc::now();
        let m = stamp(now - chrono::Duration::seconds(30));
        let aapl = vec!["AAPL".to_string()];
        let none: Vec<String> = Vec::new();
        let mk = |key, source, headline| NewNews {
            key,
            published_at: m.as_str(),
            source,
            headline,
            link: None,
            symbols: &aapl,
            topics: &none,
        };
        let (_, p1) = s
            .add_news_pushed(&[mk("A|1", "A", "Update: Apple cuts guidance")], now)
            .unwrap();
        let (_, p2) = s
            .add_news_pushed(&[mk("B|1", "B", "Correction: Apple cuts guidance")], now)
            .unwrap();
        assert_eq!((p1.len(), p2.len()), (1, 1));
    }
    #[test]
    fn duplicate_is_found_in_a_busy_minute() {
        let s = Store::open_in_memory().unwrap();
        let now = chrono::Utc::now();
        let m = stamp(now - chrono::Duration::seconds(30));
        let aapl = vec!["AAPL".to_string()];
        let none: Vec<String> = Vec::new();
        let heads: Vec<String> = (0..250)
            .map(|n| format!("Filler story number {n}"))
            .collect();
        let keys: Vec<String> = (0..250).map(|n| format!("A|{n}")).collect();
        let items: Vec<NewNews<'_>> = (0..250)
            .map(|n| NewNews {
                key: &keys[n],
                published_at: m.as_str(),
                source: "A",
                headline: &heads[n],
                link: None,
                symbols: &aapl,
                topics: &none,
            })
            .collect();
        for c in items.chunks(50) {
            s.add_news_pushed(c, now).unwrap();
        }
        let (_, p) = s
            .add_news_pushed(
                &[NewNews {
                    key: "B|1",
                    published_at: m.as_str(),
                    source: "B",
                    headline: "Filler story number 249",
                    link: None,
                    symbols: &aapl,
                    topics: &none,
                }],
                now,
            )
            .unwrap();
        assert!(p.is_empty());
    }

    #[test]
    fn a_duplicate_is_found_among_over_two_thousand_same_minute_rows_of_other_symbols() {
        let s = Store::open_in_memory().unwrap();
        let now = chrono::Utc::now();
        let m = stamp(now - chrono::Duration::seconds(30));
        let none: Vec<String> = Vec::new();
        let other = vec!["MSFT".to_string()];
        let aapl = vec!["AAPL".to_string()];
        let heads: Vec<String> = (0..2100).map(|n| format!("Other story {n}")).collect();
        let keys: Vec<String> = (0..2100).map(|n| format!("A|{n}")).collect();
        let items: Vec<NewNews<'_>> = (0..2100)
            .map(|n| NewNews {
                key: &keys[n],
                published_at: m.as_str(),
                source: "A",
                headline: &heads[n],
                link: None,
                symbols: &other,
                topics: &none,
            })
            .collect();
        for c in items.chunks(100) {
            s.add_news_pushed(c, now).unwrap();
        }
        let real = |key, source| NewNews {
            key,
            published_at: m.as_str(),
            source,
            headline: "Apple real duplicate",
            link: None,
            symbols: &aapl,
            topics: &none,
        };
        let (_, p) = s.add_news_pushed(&[real("A|real", "A")], now).unwrap();
        assert_eq!(p.len(), 1);
        let (_, p) = s.add_news_pushed(&[real("B|real", "B")], now).unwrap();
        assert!(p.is_empty(), "the duplicate is not pushed again");
    }

    #[test]
    fn symbols_of_only_blanks_match_a_stored_blank_symbol_duplicate() {
        let now = chrono::Utc::now();
        let m = stamp(now - chrono::Duration::seconds(30));
        let none: Vec<String> = Vec::new();
        for blanks in [vec!["".to_string()], vec!["".to_string(), " ".to_string()]] {
            let s = Store::open_in_memory().unwrap();
            let item = |key, source, symbols| NewNews {
                key,
                published_at: m.as_str(),
                source,
                headline: "Blank symbol story",
                link: None,
                symbols,
                topics: &none,
            };
            let (_, p) = s.add_news_pushed(&[item("A|1", "A", &none)], now).unwrap();
            assert_eq!(p.len(), 1);
            let (_, p) = s
                .add_news_pushed(&[item("B|1", "B", &blanks)], now)
                .unwrap();
            assert!(
                p.is_empty(),
                "{blanks:?} matches the blank-symbol duplicate"
            );
        }
    }

    #[test]
    fn set_mark_if_leaves_pending_mark_when_final_update_fails() {
        let s = Store::open_in_memory().unwrap();
        s.set_mark("probe_mark", Some(r#"{"ok":true}"#)).unwrap();
        s.set_mark("probe_mark", Some(r#"{"ok":false,"pending":"p1"}"#))
            .unwrap();
        s.conn()
            .execute(
                "CREATE TRIGGER fail_probe_update BEFORE UPDATE ON screen_marks \
                 WHEN NEW.key = 'probe_mark' \
                 BEGIN SELECT RAISE(ABORT, 'disk full'); END;",
                [],
            )
            .unwrap();
        assert!(
            s.set_mark_if("probe_mark", Some(r#"{"ok":false,"words":"err"}"#), |_| {
                true
            })
            .is_err()
        );
        s.conn()
            .execute("DROP TRIGGER fail_probe_update", [])
            .unwrap();
        assert_eq!(
            s.mark("probe_mark").unwrap().as_deref(),
            Some(r#"{"ok":false,"pending":"p1"}"#)
        );
    }

    #[test]
    fn cross_source_dedupe_matches_headline_symbol_and_minute() {
        let aapl = vec!["AAPL".to_string()];
        let both = vec!["AAPL".to_string(), "MSFT".to_string()];
        let nvda = vec!["NVDA".to_string()];
        assert!(same_headline_minute(
            "BREAKING: Apple unveils new server chip!",
            &aapl,
            "2026-12-06T14:32:04Z",
            "Apple unveils new server chip -2-",
            &both,
            "2026-12-06T14:32:58.900Z",
        ));
        assert!(!same_headline_minute(
            "Shares halted pending news",
            &aapl,
            "2026-12-06T14:32:04Z",
            "Shares halted pending news",
            &nvda,
            "2026-12-06T14:32:10Z",
        ));
        assert!(!same_headline_minute(
            "Apple unveils new server chip",
            &aapl,
            "2026-12-06T14:32:59Z",
            "Apple unveils new server chip",
            &aapl,
            "2026-12-06T14:33:00Z",
        ));
        assert_eq!(
            norm_headline("Exclusive: Apple unveils chip"),
            "apple unveils chip"
        );
        assert_eq!(
            minute_bounds("2026-12-06T14:32:19Z").unwrap().0,
            "2026-12-06T14:32"
        );
        for lead in ["Update", "Correction", "Corrected", "Updated"] {
            assert!(!same_headline_minute(
                &format!("{lead}: Apple cuts guidance"),
                &aapl,
                "2026-12-06T14:32:04Z",
                "Apple cuts guidance",
                &aapl,
                "2026-12-06T14:32:10Z",
            ));
        }
        assert!(!same_headline_minute(
            "Update: Apple cuts guidance",
            &aapl,
            "2026-12-06T14:32:04Z",
            "Correction: Apple cuts guidance",
            &aapl,
            "2026-12-06T14:32:10Z",
        ));
    }
}
