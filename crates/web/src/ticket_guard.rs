use std::net::SocketAddr;

use alerts::Messenger;
use axum::Json;
use axum::extract::{ConnectInfo, State};
use axum::http::HeaderMap;
use chrono::{DateTime, Utc};
use engine::OrderPort;
use serde::Deserialize;
use serde_json::{Value, json};
use store::{TicketGuardActivity, TicketGuardDailyRow, TicketGuardRiskRow};

use super::{Answer, ApiError, App};

pub const DEFAULT_STOP_OFFSET: &str = "0.20";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuardConfig {
    pub stop_required: bool,
    pub no_avg_down: bool,
    pub default_risk_dollars: Option<String>,
    pub default_stop_offset: Option<String>,
    pub updated_at: Option<String>,
    pub src: &'static str,
    pub risk: RiskConfig,
    pub daily: DailyConfig,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RiskConfig {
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
}

impl From<TicketGuardRiskRow> for RiskConfig {
    fn from(r: TicketGuardRiskRow) -> Self {
        Self {
            daily_loss_on: r.daily_loss_on,
            daily_loss_dollars: r.daily_loss_dollars,
            max_trades_on: r.max_trades_on,
            max_trades_per_day: r.max_trades_per_day,
            cooldown_on: r.cooldown_on,
            cooldown_minutes: r.cooldown_minutes,
            fat_finger_on: r.fat_finger_on,
            fat_finger_pct: r.fat_finger_pct,
            fat_finger_dollars: r.fat_finger_dollars,
            stale_quote_on: r.stale_quote_on,
            stale_quote_seconds: r.stale_quote_seconds,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DailyConfig {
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
}

impl Default for DailyConfig {
    fn default() -> Self {
        Self {
            giveback_on: false,
            giveback_pct: Some("50".into()),
            giveback_min_peak: Some("100".into()),
            strikes_on: false,
            strikes: Some(3),
            morning_check_on: false,
            morning_check_day: None,
            trading_hours_on: false,
            no_buys_before: Some("09:45".into()),
            no_buys_after: Some("15:30".into()),
        }
    }
}

impl From<TicketGuardDailyRow> for DailyConfig {
    fn from(r: TicketGuardDailyRow) -> Self {
        Self {
            giveback_on: r.giveback_on,
            giveback_pct: r.giveback_pct,
            giveback_min_peak: r.giveback_min_peak,
            strikes_on: r.strikes_on,
            strikes: r.strikes,
            morning_check_on: r.morning_check_on,
            morning_check_day: r.morning_check_day,
            trading_hours_on: r.trading_hours_on,
            no_buys_before: r.no_buys_before,
            no_buys_after: r.no_buys_after,
        }
    }
}

#[derive(Debug, Clone)]
pub struct RiskFacts {
    pub now: DateTime<Utc>,
    pub activity: TicketGuardActivity,
    pub day_pnl: Option<f64>,
    /// The account's value before today's result.
    pub day_value: Option<f64>,
    pub buying_power: Option<f64>,
    pub order_value: Option<f64>,
    pub market: bool,
    pub quote_age_s: Option<i64>,
}

impl RiskFacts {
    /// Today's result and the account's value now, as a broker's read gives them.
    pub fn set_day(&mut self, pnl: Option<f64>, value: Option<f64>) {
        self.day_pnl = pnl;
        self.day_value = value.zip(pnl).map(|(v, p)| v - p);
    }

    pub fn at(now: DateTime<Utc>, activity: TicketGuardActivity) -> Self {
        Self {
            now,
            activity,
            day_pnl: None,
            day_value: None,
            buying_power: None,
            order_value: None,
            market: false,
            quote_age_s: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PositionGuard {
    pub held_qty: f64,
    pub avg_cost: Option<f64>,
    pub current_price: Option<f64>,
    pub fresh: bool,
}

pub fn load(store: &store::Store) -> Result<GuardConfig, String> {
    let row = store
        .ticket_guards()
        .map_err(|e| format!("could not read Ticket guards: {e}"))?;
    let risk = store
        .ticket_guard_risk()
        .map_err(|e| format!("could not read Ticket guards: {e}"))?
        .map(RiskConfig::from)
        .unwrap_or_default();
    let daily = store
        .ticket_guard_daily()
        .map_err(|e| format!("could not read Ticket guards: {e}"))?
        .map(DailyConfig::from)
        .unwrap_or_default();
    Ok(match row {
        Some(r) => GuardConfig {
            stop_required: r.stop_required,
            no_avg_down: r.no_avg_down,
            default_risk_dollars: r.default_risk_dollars,
            default_stop_offset: r.default_stop_offset,
            updated_at: Some(r.updated_at),
            src: "table ticket_guards, row id=1",
            risk,
            daily,
        },
        None => GuardConfig {
            stop_required: true,
            no_avg_down: true,
            default_risk_dollars: None,
            default_stop_offset: Some(DEFAULT_STOP_OFFSET.into()),
            updated_at: None,
            src: "defaults (table ticket_guards is unset)",
            risk,
            daily,
        },
    })
}

pub fn config_json(cfg: &GuardConfig) -> Value {
    let r = &cfg.risk;
    let d = &cfg.daily;
    json!({
        "stop_required": cfg.stop_required,
        "no_avg_down": cfg.no_avg_down,
        "default_risk_dollars": cfg.default_risk_dollars,
        "default_stop_offset": cfg.default_stop_offset,
        "updated_at": cfg.updated_at,
        "src": cfg.src,
        "daily_loss_on": r.daily_loss_on,
        "daily_loss_dollars": r.daily_loss_dollars,
        "max_trades_on": r.max_trades_on,
        "max_trades_per_day": r.max_trades_per_day,
        "cooldown_on": r.cooldown_on,
        "cooldown_minutes": r.cooldown_minutes,
        "fat_finger_on": r.fat_finger_on,
        "fat_finger_pct": r.fat_finger_pct,
        "fat_finger_dollars": r.fat_finger_dollars,
        "stale_quote_on": r.stale_quote_on,
        "stale_quote_seconds": r.stale_quote_seconds,
        "giveback_on": d.giveback_on,
        "giveback_pct": d.giveback_pct,
        "giveback_min_peak": d.giveback_min_peak,
        "strikes_on": d.strikes_on,
        "strikes": d.strikes,
        "morning_check_on": d.morning_check_on,
        "morning_check_day": d.morning_check_day,
        "trading_hours_on": d.trading_hours_on,
        "no_buys_before": d.no_buys_before,
        "no_buys_after": d.no_buys_after,
    })
}

/// The day's loss limit as typed: dollars, or a percent of the account like 20%.
fn clean_loss(raw: Option<&str>) -> Result<Option<String>, String> {
    const LABEL: &str = "Daily loss";
    let t = raw.map(str::trim).unwrap_or_default();
    let Some(p) = t.strip_suffix('%') else {
        return clean_positive_text(Some(t.trim_start_matches('$')), LABEL);
    };
    match clean_positive_text(Some(p), LABEL)? {
        Some(p) if p.parse::<f64>().is_ok_and(|n| n <= 100.0) => Ok(Some(format!("{p}%"))),
        _ => Err("Daily loss must be dollars, or a percent from 1% to 100%.".into()),
    }
}

pub fn clean_positive_text(raw: Option<&str>, label: &str) -> Result<Option<String>, String> {
    let Some(s) = raw else {
        return Ok(None);
    };
    let t = s.trim();
    if t.is_empty() {
        return Ok(None);
    }
    let n: f64 = t
        .parse()
        .map_err(|_| format!("{label} must be a positive number."))?;
    if !n.is_finite() || n <= 0.0 || n > 10_000_000.0 {
        return Err(format!("{label} must be greater than zero."));
    }
    Ok(Some(t.to_string()))
}

fn clean_clock(raw: Option<&str>, label: &str) -> Result<Option<String>, String> {
    let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let shape = s.len() == 5
        && s.as_bytes()[2] == b':'
        && s.bytes()
            .enumerate()
            .all(|(i, b)| i == 2 || b.is_ascii_digit());
    if !shape || chrono::NaiveTime::parse_from_str(s, "%H:%M").is_err() {
        return Err(format!("{label} must be HH:MM."));
    }
    Ok(Some(s.to_string()))
}

pub fn validate_stop(stop_price: Option<&str>) -> Result<Option<f64>, String> {
    let Some(t) = stop_price.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let p: f64 = t
        .parse()
        .map_err(|_| "Refused: stop price must be a positive number.".to_string())?;
    if !p.is_finite() || p <= 0.0 || p > 10_000_000.0 {
        return Err("Refused: stop price must be greater than zero.".into());
    }
    Ok(Some(p))
}

/// The two prices as the refusal says them: to the cent, or up to four decimals where cents would
/// read the same or either is under a dollar.
fn price_words(cur: f64, avg: f64) -> (String, String) {
    let cents = (format!("{cur:.2}"), format!("{avg:.2}"));
    if cents.0 != cents.1 && cur >= 1.0 && avg >= 1.0 {
        return cents;
    }
    let fine = |p: f64| {
        let s = format!("{p:.4}");
        let (to_cents, rest) = s.split_at(s.len() - 2);
        format!("{to_cents}{}", rest.trim_end_matches('0'))
    };
    (fine(cur), fine(avg))
}

pub fn check_buy(
    store: &store::Store,
    symbol: &str,
    stop_price: Option<&str>,
    pos: Option<&PositionGuard>,
    entry: Option<f64>,
) -> Result<(), String> {
    let cfg = load(store)?;
    let stop = validate_stop(stop_price)?;
    if cfg.stop_required && stop.is_none() {
        return Err("Refused: BUY requires a stop price (Ticket guards).".into());
    }
    if let (Some(s), Some(e)) = (stop, entry)
        && e.is_finite()
        && e > 0.0
        && s >= e
    {
        return Err("Refused: BUY stop must be below the entry price (Ticket guards).".into());
    }
    if cfg.no_avg_down
        && let Some(p) = pos
        && p.fresh
        && p.held_qty > 0.0
        && let (Some(avg), Some(cur)) = (p.avg_cost, p.current_price)
        && avg.is_finite()
        && avg > 0.0
        && cur.is_finite()
        && cur > 0.0
        && cur < avg
    {
        let (cur, avg) = price_words(cur, avg);
        return Err(format!(
            "Refused: {symbol} at {cur} is below avg cost {avg}; no averaging down (Ticket guards)."
        ));
    }
    Ok(())
}

fn number(raw: Option<&String>) -> Option<f64> {
    raw.and_then(|s| s.parse::<f64>().ok())
        .filter(|n| n.is_finite() && *n > 0.0)
}

/// The day's loss limit in dollars: as set, or its percent of the account's value before today's result.
fn loss_limit(cfg: &RiskConfig, facts: &RiskFacts) -> Option<f64> {
    let set = cfg.daily_loss_dollars.as_ref()?;
    match set.strip_suffix('%') {
        Some(p) => {
            let value = facts.day_value.filter(|v| v.is_finite() && *v > 0.0)?;
            Some(value * number(Some(&p.to_string()))? / 100.0)
        }
        None => number(Some(set)),
    }
}

fn cooldown_left(cfg: &RiskConfig, facts: &RiskFacts) -> Option<i64> {
    if !cfg.cooldown_on {
        return None;
    }
    let minutes = cfg.cooldown_minutes.filter(|n| *n > 0)?;
    let at = DateTime::parse_from_rfc3339(facts.activity.last_loss_at.as_deref()?).ok()?;
    let elapsed = facts.now.signed_duration_since(at.with_timezone(&Utc));
    let left = chrono::Duration::minutes(minutes) - elapsed;
    (left.num_seconds() > 0).then_some(left.num_seconds())
}

fn giveback_lockout(cfg: &DailyConfig, facts: &RiskFacts) -> Option<String> {
    if !cfg.giveback_on {
        return None;
    }
    let pct = number(cfg.giveback_pct.as_ref())?;
    let min_peak = number(cfg.giveback_min_peak.as_ref())?;
    let mut pnl = 0.0;
    let mut peak: f64 = 0.0;
    for trade in facts.activity.realized.as_ref()? {
        pnl += *trade;
        peak = peak.max(pnl);
        if peak >= min_peak && pnl <= peak * (1.0 - pct / 100.0) {
            let gave_back = (peak - pnl) / peak * 100.0;
            return Some(format!(
                "Giveback lockout: gave back {gave_back:.0}% of today's ${peak:.0} peak"
            ));
        }
    }
    None
}

fn strikes_lockout(cfg: &DailyConfig, facts: &RiskFacts) -> Option<String> {
    if !cfg.strikes_on {
        return None;
    }
    let cap = cfg.strikes.filter(|n| *n > 0)?;
    let mut streak = 0;
    for trade in facts.activity.closed_trades.as_ref()? {
        if *trade < 0.0 {
            streak += 1;
            if streak >= cap {
                return Some(format!(
                    "Three strikes: {streak} losing closed trades in a row today"
                ));
            }
        } else if *trade > 0.0 {
            streak = 0;
        }
    }
    None
}

fn trading_hours_closed(cfg: &DailyConfig, facts: &RiskFacts) -> Option<String> {
    if !cfg.trading_hours_on {
        return None;
    }
    let before = cfg.no_buys_before.as_deref()?;
    let after = cfg.no_buys_after.as_deref()?;
    let start = chrono::NaiveTime::parse_from_str(before, "%H:%M").ok()?;
    let end = chrono::NaiveTime::parse_from_str(after, "%H:%M").ok()?;
    let (_, now) = engine::calendar::ny(facts.now);
    if now < start {
        Some(format!("Buys closed until {before}"))
    } else if now > end {
        Some("Buys closed for today".into())
    } else {
        None
    }
}

fn morning_check_done(cfg: &DailyConfig, facts: &RiskFacts) -> bool {
    let today = engine::calendar::ny(facts.now).0.to_string();
    cfg.morning_check_day.as_deref() == Some(today.as_str())
}

/// The most trades a day, when that guard is on.
fn most_trades(cfg: &RiskConfig) -> Option<i64> {
    cfg.max_trades_per_day
        .filter(|n| cfg.max_trades_on && *n > 0)
}

pub fn max_trades_words(taken: i64, cap: i64) -> String {
    format!("Refused: max trades a day ({taken}/{cap}).")
}

/// The most trades a day an opening's take counts against, read now: None when that guard is off.
pub fn trades_cap(store: &store::Store) -> Result<Option<i64>, String> {
    Ok(most_trades(&load(store)?.risk))
}

pub fn check_buy_risk(
    store: &store::Store,
    symbol: &str,
    stop_price: Option<&str>,
    pos: Option<&PositionGuard>,
    entry: Option<f64>,
    facts: &RiskFacts,
) -> Result<(), String> {
    check_buy(store, symbol, stop_price, pos, entry)?;
    check_day(store, facts)
}

/// The guards of the day and of the size: all but the planned stop and averaging down.
pub fn check_day(store: &store::Store, facts: &RiskFacts) -> Result<(), String> {
    let loaded = load(store)?;
    let cfg = &loaded.risk;
    if cfg.daily_loss_on
        && let (Some(limit), Some(pnl)) = (
            loss_limit(cfg, facts),
            facts.day_pnl.filter(|n| n.is_finite()),
        )
        && -pnl >= limit
    {
        return Err(format!(
            "Refused: daily loss lockout ({:.0}/{limit:.0}).",
            -pnl
        ));
    }
    if let Some(cap) = most_trades(cfg)
        && facts.activity.sent_buys >= cap
    {
        return Err(max_trades_words(facts.activity.sent_buys, cap));
    }
    if let Some(left) = cooldown_left(cfg, facts) {
        return Err(format!(
            "Refused: cooldown after a loss ({}m left).",
            (left + 59) / 60
        ));
    }
    if cfg.fat_finger_on
        && let Some(value) = facts.order_value.filter(|n| n.is_finite())
    {
        if let Some(cap) = number(cfg.fat_finger_dollars.as_ref())
            && value > cap
        {
            return Err(format!("Refused: fat-finger ${cap:.0} cap."));
        }
        if let (Some(pct), Some(bp)) = (
            number(cfg.fat_finger_pct.as_ref()),
            facts.buying_power.filter(|n| n.is_finite() && *n > 0.0),
        ) && value > bp * pct / 100.0
        {
            return Err(format!("Refused: fat-finger {pct:.0}% buying-power cap."));
        }
    }
    if cfg.stale_quote_on
        && facts.market
        && let (Some(max), Some(age)) = (cfg.stale_quote_seconds, facts.quote_age_s)
        && age > max
    {
        return Err(format!("Refused: stale quote ({age}s old; max {max}s)."));
    }
    if let Some(w) = giveback_lockout(&loaded.daily, facts) {
        return Err(format!("Refused: {w}."));
    }
    if let Some(w) = strikes_lockout(&loaded.daily, facts) {
        return Err(format!("Refused: {w}."));
    }
    if loaded.daily.morning_check_on && !morning_check_done(&loaded.daily, facts) {
        return Err("Refused: Morning check not done.".into());
    }
    if let Some(w) = trading_hours_closed(&loaded.daily, facts) {
        return Err(format!("Refused: {w}."));
    }
    Ok(())
}

pub fn status(store: &store::Store, facts: &RiskFacts) -> Result<String, String> {
    let loaded = load(store)?;
    let cfg = &loaded.risk;
    let daily = &loaded.daily;
    let mut parts = vec![];
    if cfg.max_trades_on
        && let Some(cap) = cfg.max_trades_per_day
    {
        parts.push(format!("{}/{cap} trades", facts.activity.sent_buys));
    }
    if cfg.daily_loss_on && cfg.daily_loss_dollars.is_some() {
        let pnl = facts.day_pnl.filter(|n| n.is_finite());
        parts.push(match loss_limit(cfg, facts).zip(pnl) {
            Some((limit, pnl)) => format!("loss {:.0}/{limit:.0}", (-pnl).max(0.0)),
            None => "loss unchecked".into(),
        });
    }
    if let Some(left) = cooldown_left(cfg, facts) {
        parts.push(format!("cooldown {}m", (left + 59) / 60));
    } else if cfg.cooldown_on && facts.activity.cooldown_unchecked {
        parts.push("cooldown: unchecked".into());
    }
    if cfg.stale_quote_on && facts.market && facts.quote_age_s.is_none() {
        parts.push("stale: unchecked".into());
    }
    if let Some(w) = giveback_lockout(daily, facts) {
        parts.push(w);
    } else if daily.giveback_on && facts.activity.realized.is_none() {
        parts.push("giveback: unchecked".into());
    }
    if let Some(w) = strikes_lockout(daily, facts) {
        parts.push(w);
    } else if daily.strikes_on && facts.activity.closed_trades.is_none() {
        parts.push("three strikes: unchecked".into());
    }
    if daily.morning_check_on && !morning_check_done(daily, facts) {
        parts.push("Morning check not done".into());
    }
    if let Some(w) = trading_hours_closed(daily, facts) {
        parts.push(w);
    }
    Ok(parts.join(" · "))
}

pub fn day_start(now: DateTime<Utc>) -> String {
    store::stamp(engine::calendar::scanner_day_start(now))
}

/// The last regular close before today: an order sent after it waited for today's open.
pub fn after_close(now: DateTime<Utc>) -> String {
    use chrono::Timelike;
    use engine::calendar as cal;
    let mut d = cal::scanner_day(now);
    for _ in 0..10 {
        d = d.pred_opt().unwrap_or(d);
        if cal::is_trading_day(d) {
            break;
        }
    }
    let t = cal::close_time(d);
    store::stamp(cal::ny_time(d, t.hour(), t.minute()))
}

pub fn save_stop(
    store: &store::Store,
    preview_ref: &str,
    stop_price: Option<&str>,
) -> Result<(), String> {
    let Some(t) = stop_price.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(());
    };
    validate_stop(Some(t))?;
    store
        .set_ticket_guard_stop(preview_ref, t)
        .map_err(|e| format!("could not keep stop price: {e}"))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveBody {
    stop_required: bool,
    no_avg_down: bool,
    #[serde(default)]
    default_risk_dollars: Option<String>,
    #[serde(default)]
    default_stop_offset: Option<String>,
    #[serde(default)]
    daily_loss_on: bool,
    #[serde(default)]
    daily_loss_dollars: Option<String>,
    #[serde(default)]
    max_trades_on: bool,
    #[serde(default)]
    max_trades_per_day: Option<i64>,
    #[serde(default)]
    cooldown_on: bool,
    #[serde(default)]
    cooldown_minutes: Option<i64>,
    #[serde(default)]
    fat_finger_on: bool,
    #[serde(default)]
    fat_finger_pct: Option<String>,
    #[serde(default)]
    fat_finger_dollars: Option<String>,
    #[serde(default)]
    stale_quote_on: bool,
    #[serde(default)]
    stale_quote_seconds: Option<i64>,
    #[serde(default)]
    giveback_on: bool,
    #[serde(default)]
    giveback_pct: Option<String>,
    #[serde(default)]
    giveback_min_peak: Option<String>,
    #[serde(default)]
    strikes_on: bool,
    #[serde(default)]
    strikes: Option<i64>,
    #[serde(default)]
    morning_check_on: bool,
    #[serde(default)]
    trading_hours_on: bool,
    #[serde(default)]
    no_buys_before: Option<String>,
    #[serde(default)]
    no_buys_after: Option<String>,
}

pub async fn get<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    let cfg = load(app.store()).map_err(ApiError::bad)?;
    Ok(Json(config_json(&cfg)))
}

pub async fn save<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<SaveBody>,
) -> Answer {
    app.require(&headers)?;
    let risk = clean_positive_text(b.default_risk_dollars.as_deref(), "Default risk $")
        .map_err(ApiError::bad)?;
    let offset = clean_positive_text(b.default_stop_offset.as_deref(), "Default stop offset")
        .map_err(ApiError::bad)?;
    let daily_loss = clean_loss(b.daily_loss_dollars.as_deref()).map_err(ApiError::bad)?;
    let fat_pct =
        clean_positive_text(b.fat_finger_pct.as_deref(), "Fat-finger %").map_err(ApiError::bad)?;
    let fat_dollars = clean_positive_text(b.fat_finger_dollars.as_deref(), "Fat-finger $")
        .map_err(ApiError::bad)?;
    let giveback_pct =
        clean_positive_text(b.giveback_pct.as_deref(), "Giveback %").map_err(ApiError::bad)?;
    let giveback_min_peak =
        clean_positive_text(b.giveback_min_peak.as_deref(), "Giveback min peak $")
            .map_err(ApiError::bad)?;
    let no_buys_before =
        clean_clock(b.no_buys_before.as_deref(), "No buys before").map_err(ApiError::bad)?;
    let no_buys_after =
        clean_clock(b.no_buys_after.as_deref(), "No buys after").map_err(ApiError::bad)?;
    let count = |v: Option<i64>, on: bool, label: &str| match v {
        Some(n) if n > 0 && n <= 1_000_000 => Ok(Some(n)),
        Some(_) => Err(ApiError::bad(format!("{label} must be greater than zero."))),
        None if on => Err(ApiError::bad(format!("{label} is needed when ON."))),
        None => Ok(None),
    };
    let max_trades = count(b.max_trades_per_day, b.max_trades_on, "Max trades")?;
    let cooldown = count(b.cooldown_minutes, b.cooldown_on, "Cooldown minutes")?;
    let stale = count(
        b.stale_quote_seconds,
        b.stale_quote_on,
        "Stale quote seconds",
    )?;
    let strikes = count(b.strikes, b.strikes_on, "Strikes")?;
    if b.daily_loss_on && daily_loss.is_none() {
        return Err(ApiError::bad(
            "Daily loss is needed when ON: dollars, or a percent.",
        ));
    }
    if b.fat_finger_on && fat_pct.is_none() && fat_dollars.is_none() {
        return Err(ApiError::bad("Fat-finger needs a % or $ cap when ON."));
    }
    if b.giveback_on && (giveback_pct.is_none() || giveback_min_peak.is_none()) {
        return Err(ApiError::bad(
            "Giveback % and min peak $ are needed when ON.",
        ));
    }
    if number(giveback_pct.as_ref()).is_some_and(|n| n > 100.0) {
        return Err(ApiError::bad("Giveback % must be 100 or less."));
    }
    if b.trading_hours_on && (no_buys_before.is_none() || no_buys_after.is_none()) {
        return Err(ApiError::bad(
            "No buys before and after are needed when ON.",
        ));
    }
    let daily_row = app
        .store()
        .set_ticket_guard_daily(&store::TicketGuardDailyInput {
            giveback_on: b.giveback_on,
            giveback_pct: giveback_pct.as_deref(),
            giveback_min_peak: giveback_min_peak.as_deref(),
            strikes_on: b.strikes_on,
            strikes,
            morning_check_on: b.morning_check_on,
            trading_hours_on: b.trading_hours_on,
            no_buys_before: no_buys_before.as_deref(),
            no_buys_after: no_buys_after.as_deref(),
        })?;
    let risk_row = app
        .store()
        .set_ticket_guard_risk(&store::TicketGuardRiskInput {
            daily_loss_on: b.daily_loss_on,
            daily_loss_dollars: daily_loss.as_deref(),
            max_trades_on: b.max_trades_on,
            max_trades_per_day: max_trades,
            cooldown_on: b.cooldown_on,
            cooldown_minutes: cooldown,
            fat_finger_on: b.fat_finger_on,
            fat_finger_pct: fat_pct.as_deref(),
            fat_finger_dollars: fat_dollars.as_deref(),
            stale_quote_on: b.stale_quote_on,
            stale_quote_seconds: stale,
        })?;
    let row = app.store().set_ticket_guards(
        b.stop_required,
        b.no_avg_down,
        risk.as_deref(),
        offset.as_deref(),
    )?;
    app.log(
        "/api/setup/ticket-guards",
        peer,
        &format!(
            "saved (stop_required={}, no_avg_down={})",
            row.stop_required, row.no_avg_down
        ),
    );
    let cfg = GuardConfig {
        stop_required: row.stop_required,
        no_avg_down: row.no_avg_down,
        default_risk_dollars: row.default_risk_dollars,
        default_stop_offset: row.default_stop_offset,
        updated_at: Some(row.updated_at),
        src: "table ticket_guards, row id=1",
        risk: RiskConfig::from(risk_row),
        daily: DailyConfig::from(daily_row),
    };
    Ok(Json(config_json(&cfg)))
}

pub async fn morning_check<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    let day = engine::calendar::ny(app.host.now()).0.to_string();
    app.store().set_ticket_guard_morning_check(&day)?;
    app.log(
        "/api/setup/ticket-guards/morning-check",
        peer,
        &format!("morning check done for {day}"),
    );
    Ok(Json(config_json(
        &load(app.store()).map_err(ApiError::bad)?,
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_require_stop_and_block_averaging_down() {
        let s = store::Store::open_in_memory().unwrap();
        let cfg = load(&s).unwrap();
        assert!(cfg.stop_required);
        assert!(cfg.no_avg_down);
        assert_eq!(cfg.default_risk_dollars, None);
        assert_eq!(cfg.default_stop_offset.as_deref(), Some("0.20"));
        assert!(!cfg.daily.giveback_on);
        assert!(!cfg.daily.strikes_on);
        assert!(!cfg.daily.morning_check_on);
        assert!(!cfg.daily.trading_hours_on);
        assert_eq!(cfg.daily.giveback_pct.as_deref(), Some("50"));
        assert_eq!(cfg.daily.giveback_min_peak.as_deref(), Some("100"));
        assert_eq!(cfg.daily.strikes, Some(3));
        assert_eq!(cfg.daily.no_buys_before.as_deref(), Some("09:45"));
        assert_eq!(cfg.daily.no_buys_after.as_deref(), Some("15:30"));

        let err = check_buy(&s, "SPY", None, None, None).unwrap_err();
        assert!(err.contains("requires a stop price"), "{err}");
        assert!(check_buy(&s, "SPY", Some("0"), None, None).is_err());
        assert!(check_buy(&s, "SPY", Some("bad"), None, None).is_err());
        assert!(check_buy(&s, "SPY", Some("99.50"), None, Some(100.0)).is_ok());
        assert!(check_buy(&s, "SPY", Some("100.00"), None, Some(100.0)).is_err());
        let err = check_buy(&s, "SPY", Some("101.00"), None, Some(100.0)).unwrap_err();
        assert!(err.contains("below the entry price"), "{err}");
        assert!(check_buy(&s, "SPY", Some("101.00"), None, None).is_ok());

        let under = PositionGuard {
            held_qty: 10.0,
            avg_cost: Some(100.0),
            current_price: Some(98.5),
            fresh: true,
        };
        let err = check_buy(&s, "SPY", Some("97.00"), Some(&under), Some(98.5)).unwrap_err();
        assert!(err.contains("averaging down"), "{err}");

        // Finer than cents only where cents would not tell the two apart, or under a dollar.
        for (cur, avg, words) in [
            (98.5, 100.0, "SPY at 98.50 is below avg cost 100.00;"),
            (9.998, 10.0, "SPY at 9.998 is below avg cost 10.00;"),
            (10.0, 10.00333, "SPY at 10.00 is below avg cost 10.0033;"),
            (0.985, 1.02, "SPY at 0.985 is below avg cost 1.02;"),
            (0.1234, 0.5, "SPY at 0.1234 is below avg cost 0.50;"),
        ] {
            let at = PositionGuard {
                avg_cost: Some(avg),
                current_price: Some(cur),
                ..under
            };
            let err = check_buy(&s, "SPY", Some("0.01"), Some(&at), None).unwrap_err();
            assert!(err.contains(words), "{err}");
        }

        let stale = PositionGuard {
            fresh: false,
            ..under
        };
        assert!(check_buy(&s, "SPY", Some("97.00"), Some(&stale), Some(98.5)).is_ok());

        let missing_avg = PositionGuard {
            avg_cost: None,
            ..under
        };
        assert!(check_buy(&s, "SPY", Some("97.00"), Some(&missing_avg), Some(98.5)).is_ok());

        let winner = PositionGuard {
            current_price: Some(101.0),
            ..under
        };
        assert!(check_buy(&s, "SPY", Some("99.00"), Some(&winner), Some(101.0)).is_ok());
    }

    #[test]
    fn disabled_guards_allow_missing_stop_and_averaging_down() {
        let s = store::Store::open_in_memory().unwrap();
        s.set_ticket_guards(false, false, Some("25"), Some("0.15"))
            .unwrap();
        let under = PositionGuard {
            held_qty: 5.0,
            avg_cost: Some(50.0),
            current_price: Some(45.0),
            fresh: true,
        };
        assert!(check_buy(&s, "SPY", None, Some(&under), Some(45.0)).is_ok());
    }

    #[test]
    fn market_buy_without_quote_age_is_unchecked_not_refused() {
        let s = store::Store::open_in_memory().unwrap();
        s.set_ticket_guards(false, false, None, None).unwrap();
        s.set_ticket_guard_risk(&store::TicketGuardRiskInput {
            stale_quote_on: true,
            stale_quote_seconds: Some(10),
            ..Default::default()
        })
        .unwrap();
        let mut facts = RiskFacts::at(Utc::now(), TicketGuardActivity::default());
        facts.market = true;
        assert!(check_buy_risk(&s, "SPY", None, None, None, &facts).is_ok());
        assert_eq!(status(&s, &facts).unwrap(), "stale: unchecked");
    }

    #[test]
    fn schwab_cooldown_is_unchecked_not_refused() {
        let s = store::Store::open_in_memory().unwrap();
        s.set_ticket_guards(false, false, None, None).unwrap();
        s.set_ticket_guard_risk(&store::TicketGuardRiskInput {
            cooldown_on: true,
            cooldown_minutes: Some(15),
            ..Default::default()
        })
        .unwrap();
        let now = Utc::now();
        let activity = s
            .ticket_guard_activity(
                store::TicketGuardBook::Schwab,
                "account",
                &day_start(now),
                &after_close(now),
                &Default::default(),
            )
            .unwrap();
        let facts = RiskFacts::at(now, activity);
        assert!(facts.activity.cooldown_unchecked);
        assert!(check_buy_risk(&s, "SPY", None, None, None, &facts).is_ok());
        assert_eq!(status(&s, &facts).unwrap(), "cooldown: unchecked");
    }

    #[test]
    fn daily_rules_latch_and_use_the_new_york_day_and_clock() {
        let s = store::Store::open_in_memory().unwrap();
        s.set_ticket_guards(false, false, None, None).unwrap();
        let day = chrono::NaiveDate::from_ymd_opt(2026, 12, 4).unwrap();
        let now = engine::calendar::ny_time(day, 10, 0);
        let mut facts = RiskFacts::at(
            now,
            TicketGuardActivity {
                realized: Some(vec![100.0, -50.0]),
                ..Default::default()
            },
        );
        let set = |v: store::TicketGuardDailyInput<'_>| {
            s.set_ticket_guard_daily(&v).unwrap();
        };
        set(store::TicketGuardDailyInput {
            giveback_on: true,
            giveback_pct: Some("50"),
            giveback_min_peak: Some("100"),
            ..Default::default()
        });
        let e = check_buy_risk(&s, "SPY", None, None, None, &facts).unwrap_err();
        assert_eq!(
            e,
            "Refused: Giveback lockout: gave back 50% of today's $100 peak."
        );
        facts.activity.realized = Some(vec![100.0, -50.0, 100.0]);
        assert!(check_buy_risk(&s, "SPY", None, None, None, &facts).is_err());

        set(store::TicketGuardDailyInput {
            strikes_on: true,
            strikes: Some(3),
            ..Default::default()
        });
        facts.activity.closed_trades = Some(vec![-1.0, 1.0, -1.0, -1.0]);
        assert!(check_buy_risk(&s, "SPY", None, None, None, &facts).is_ok());
        facts.activity.closed_trades = Some(vec![-1.0, 1.0, -1.0, -1.0, -1.0, 1.0]);
        let e = check_buy_risk(&s, "SPY", None, None, None, &facts).unwrap_err();
        assert!(e.contains("Three strikes: 3 losing"), "{e}");

        set(store::TicketGuardDailyInput {
            morning_check_on: true,
            ..Default::default()
        });
        let e = check_buy_risk(&s, "SPY", None, None, None, &facts).unwrap_err();
        assert!(e.contains("Morning check not done"), "{e}");
        assert_eq!(status(&s, &facts).unwrap(), "Morning check not done");
        s.set_ticket_guard_morning_check("2026-12-04").unwrap();
        assert!(check_buy_risk(&s, "SPY", None, None, None, &facts).is_ok());

        set(store::TicketGuardDailyInput {
            trading_hours_on: true,
            no_buys_before: Some("10:01"),
            no_buys_after: Some("15:30"),
            ..Default::default()
        });
        let e = check_buy_risk(&s, "SPY", None, None, None, &facts).unwrap_err();
        assert!(e.contains("Buys closed until 10:01"), "{e}");
        set(store::TicketGuardDailyInput {
            trading_hours_on: true,
            no_buys_before: Some("09:45"),
            no_buys_after: Some("09:59"),
            ..Default::default()
        });
        let e = check_buy_risk(&s, "SPY", None, None, None, &facts).unwrap_err();
        assert!(e.contains("Buys closed for today"), "{e}");
        set(store::TicketGuardDailyInput {
            trading_hours_on: true,
            no_buys_before: Some("09:45"),
            no_buys_after: Some("15:30"),
            ..Default::default()
        });
        assert!(check_buy_risk(&s, "SPY", None, None, None, &facts).is_ok());

        set(store::TicketGuardDailyInput {
            giveback_on: true,
            giveback_pct: Some("50"),
            giveback_min_peak: Some("100"),
            strikes_on: true,
            strikes: Some(3),
            ..Default::default()
        });
        facts.activity.realized = None;
        facts.activity.closed_trades = None;
        assert!(check_buy_risk(&s, "SPY", None, None, None, &facts).is_ok());
        assert_eq!(
            status(&s, &facts).unwrap(),
            "giveback: unchecked · three strikes: unchecked"
        );
    }

    #[test]
    fn risk_rules_fire_only_with_their_numbers_and_exits_do_not_call_them() {
        let s = store::Store::open_in_memory().unwrap();
        s.set_ticket_guards(false, false, None, None).unwrap();
        let now = Utc::now();
        let mut facts = RiskFacts::at(
            now,
            TicketGuardActivity {
                sent_buys: 5,
                last_loss_at: Some(store::stamp(now - chrono::Duration::minutes(2))),
                cooldown_unchecked: false,
                realized: Some(vec![]),
                closed_trades: Some(vec![]),
            },
        );
        facts.day_pnl = Some(-300.0);
        facts.buying_power = Some(1_000.0);
        facts.order_value = Some(600.0);
        facts.market = true;
        facts.quote_age_s = Some(20);
        assert!(check_buy_risk(&s, "SPY", None, None, None, &facts).is_ok());

        let set = |v: store::TicketGuardRiskInput<'_>| {
            s.set_ticket_guard_risk(&v).unwrap();
        };
        set(store::TicketGuardRiskInput {
            daily_loss_on: true,
            daily_loss_dollars: Some("300"),
            ..Default::default()
        });
        let e = check_buy_risk(&s, "SPY", None, None, None, &facts).unwrap_err();
        assert!(e.contains("daily loss lockout"), "{e}");
        set(store::TicketGuardRiskInput {
            daily_loss_on: true,
            daily_loss_dollars: Some("20%"),
            ..Default::default()
        });
        assert!(check_buy_risk(&s, "SPY", None, None, None, &facts).is_ok());
        assert!(status(&s, &facts).unwrap().contains("loss unchecked"));
        facts.set_day(Some(-300.0), Some(1_300.0));
        assert!(check_buy_risk(&s, "SPY", None, None, None, &facts).is_ok());
        facts.set_day(Some(-300.0), Some(1_200.0));
        let e = check_buy_risk(&s, "SPY", None, None, None, &facts).unwrap_err();
        assert!(e.contains("daily loss lockout (300/300)"), "{e}");
        for (typed, kept) in [
            ("20%", "20%"),
            (" 7.5 % ", "7.5%"),
            ("$300", "300"),
            ("300", "300"),
        ] {
            assert_eq!(clean_loss(Some(typed)).unwrap().as_deref(), Some(kept));
        }
        assert_eq!(clean_loss(Some(" ")).unwrap(), None);
        for bad in ["%", "0%", "101%", "-5%", "x"] {
            assert!(clean_loss(Some(bad)).is_err(), "{bad}");
        }
        set(store::TicketGuardRiskInput {
            daily_loss_on: true,
            daily_loss_dollars: Some("300"),
            ..Default::default()
        });
        facts.day_pnl = None;
        assert!(check_buy_risk(&s, "SPY", None, None, None, &facts).is_ok());
        facts.day_pnl = Some(-300.0);

        set(store::TicketGuardRiskInput {
            max_trades_on: true,
            max_trades_per_day: Some(5),
            ..Default::default()
        });
        let e = check_buy_risk(&s, "SPY", None, None, None, &facts).unwrap_err();
        assert!(e.contains("max trades a day"), "{e}");

        set(store::TicketGuardRiskInput {
            cooldown_on: true,
            cooldown_minutes: Some(5),
            ..Default::default()
        });
        let e = check_buy_risk(&s, "SPY", None, None, None, &facts).unwrap_err();
        assert!(e.contains("cooldown after a loss (3m left)"), "{e}");

        set(store::TicketGuardRiskInput {
            fat_finger_on: true,
            fat_finger_pct: Some("50"),
            fat_finger_dollars: Some("500"),
            ..Default::default()
        });
        let e = check_buy_risk(&s, "SPY", None, None, None, &facts).unwrap_err();
        assert!(e.contains("fat-finger $500 cap"), "{e}");
        facts.buying_power = Some(800.0);
        facts.order_value = Some(450.0);
        let e = check_buy_risk(&s, "SPY", None, None, None, &facts).unwrap_err();
        assert!(e.contains("50% buying-power cap"), "{e}");
        facts.buying_power = None;
        facts.order_value = Some(400.0);
        assert!(check_buy_risk(&s, "SPY", None, None, None, &facts).is_ok());

        set(store::TicketGuardRiskInput {
            stale_quote_on: true,
            stale_quote_seconds: Some(10),
            ..Default::default()
        });
        let e = check_buy_risk(&s, "SPY", None, None, None, &facts).unwrap_err();
        assert!(e.contains("stale quote (20s old"), "{e}");
        facts.market = false;
        assert!(check_buy_risk(&s, "SPY", None, None, None, &facts).is_ok());

        set(store::TicketGuardRiskInput {
            daily_loss_on: true,
            daily_loss_dollars: Some("300"),
            max_trades_on: true,
            max_trades_per_day: Some(8),
            cooldown_on: true,
            cooldown_minutes: Some(5),
            ..Default::default()
        });
        assert_eq!(
            status(&s, &facts).unwrap(),
            "5/8 trades · loss 300/300 · cooldown 3m"
        );
    }
}
