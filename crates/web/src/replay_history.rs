use std::path::PathBuf;
use std::sync::Mutex;

use alerts::Messenger;
use axum::{
    Json,
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
};
use chrono::{DateTime, Datelike, NaiveDate, NaiveTime, Timelike, Utc};
use engine::{OrderPort, calendar};
use jzhistory::{Library, SESSION_SECONDS, Size, date_text};
use serde::Deserialize;
use serde_json::{Value, json};
use store::stamp;

use super::replays::{BAR_SIZES, Bar, Capture, save};
use super::{Answer, ApiError, App, Inner};

pub const SOURCE: &str = "Price history";
const BACK: usize = 1_000;
const AHEAD: usize = 4_000;

#[derive(Default)]
pub struct HState {
    dir: Mutex<Option<PathBuf>>,
}

impl HState {
    /// Tests: the folder of packs, in place of the settings'.
    pub fn use_dir(&self, d: PathBuf) {
        *self.dir.lock().expect("price history") = Some(d);
    }
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    fn price_history_dir(&self) -> Option<PathBuf> {
        let named = self
            .price_history
            .dir
            .lock()
            .expect("price history")
            .clone();
        named.or_else(|| self.host.price_history_dir()).or_else(|| {
            let home = std::env::var_os("HOME").filter(|h| !h.is_empty())?;
            Some(PathBuf::from(home).join("datasets/price-history"))
        })
    }
}

async fn off_task<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, ApiError> + Send + 'static,
) -> Result<T, ApiError> {
    tokio::task::spawn_blocking(f)
        .await
        .unwrap_or_else(|_| Err(unread("the read did not finish")))
}

fn unread(why: impl std::fmt::Display) -> ApiError {
    ApiError::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        format!("Price history could not be read: {why}"),
    )
}

fn open(dir: Option<PathBuf>) -> Library {
    dir.map(|d| Library::open(&d)).unwrap_or_default()
}

pub async fn list<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(stretch): Query<Stretch>,
) -> Answer {
    app.require(&headers)?;
    let dir = app.price_history_dir();
    if let Some(market) = stretch.market.clone() {
        return off_task(move || inside(dir, &market, &stretch))
            .await
            .map(Json);
    }
    let lib = off_task(move || Ok(open(dir))).await?;
    let markets: Vec<Value> = lib
        .markets
        .iter()
        .map(|m| {
            let all = &m.minutes.sessions;
            json!({
                "id": m.info.market,
                "name": m.info.name,
                "tick": m.info.tick,
                "decimals": m.info.decimals,
                "point_value": m.info.point_value,
                "first": all.first().map(|s| date_text(s.date)),
                "last": all.last().map(|s| date_text(s.date)),
                "sessions": all.iter().map(|s| date_text(s.date)).collect::<Vec<_>>(),
                "rolls": all
                    .iter()
                    .filter_map(|s| {
                        let (from, _) = s.roll.as_ref()?;
                        Some(json!({"session": date_text(s.date), "from": from, "to": s.contract}))
                    })
                    .collect::<Vec<_>>(),
            })
        })
        .collect();
    Ok(Json(
        json!({"markets": markets, "bar_sizes": BAR_SIZES, "refused": lib.refused}),
    ))
}

/// With a market, the list answers with that market's recorded bars instead: those of `step`
/// seconds (1 or 60) that start in `from..to`, for the candle a replay is forming.
#[derive(Deserialize)]
pub struct Stretch {
    market: Option<String>,
    #[serde(default)]
    step: u32,
    #[serde(default)]
    from: i64,
    #[serde(default)]
    to: i64,
}

fn inside(dir: Option<PathBuf>, market: &str, ask: &Stretch) -> Result<Value, ApiError> {
    // Half an hour of seconds, or a day of minutes.
    let most = match ask.step {
        1 => 1_800,
        60 => 86_400,
        _ => return Err(ApiError::bad("Invalid step: use 1 or 60")),
    };
    let long = ask.to.checked_sub(ask.from);
    if ask.from < 0 || !long.is_some_and(|n| (1..=most).contains(&n)) {
        return Err(ApiError::bad("Invalid stretch of time"));
    }
    let lib = open(dir);
    let market = lib
        .markets
        .iter()
        .find(|m| m.info.market == market)
        .ok_or_else(|| ApiError::bad("No price history for that market"))?;
    let bars = market.between(ask.step, ask.from, ask.to).map_err(unread)?;
    Ok(json!({
        "step": ask.step,
        "recorded": bars.is_some(),
        "bars": bars
            .unwrap_or_default()
            .iter()
            .map(|b| json!([b.time, b.open, b.high, b.low, b.close, b.volume]))
            .collect::<Vec<_>>(),
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ask {
    market: String,
    session: String,
    start: String,
    bar_size: String,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    stream_safe: bool,
}

pub async fn create<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Json(ask): Json<Ask>,
) -> Answer {
    app.require(&headers)?;
    let dir = app.price_history_dir();
    let capture = off_task(move || capture(dir, ask)).await?;
    save(&app, capture)
}

pub(crate) fn size_of(bar_size: &str) -> Option<Size> {
    if !BAR_SIZES.contains(&bar_size) {
        return None;
    }
    match bar_size {
        "1D" => Some(Size::Days(1)),
        "1W" => Some(Size::Weeks(1)),
        "1M" => Some(Size::Months(1)),
        _ => {
            let (n, unit) = bar_size.split_at(bar_size.len() - 1);
            let secs = if unit == "h" { 3600 } else { 60 };
            Some(Size::Seconds(n.parse::<u32>().ok()? * secs))
        }
    }
}

fn session_date(s: &str) -> Option<u32> {
    let d = NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()?;
    let date = u32::try_from(d.year()).ok()? * 10_000 + d.month() * 100 + d.day();
    (date_text(date) == s).then_some(date)
}

/// Seconds from the 18:00 New York open to a clock time, for a time the session trades.
fn into_session(s: &str) -> Option<i64> {
    let t = NaiveTime::parse_from_str(s, "%H:%M").ok()?;
    if t.format("%H:%M").to_string() != s {
        return None;
    }
    let secs = (t.num_seconds_from_midnight() + 6 * 3600) % 86_400;
    (secs < SESSION_SECONDS).then_some(i64::from(secs))
}

/// A bar's start and end. From 1D up the library names the day at UTC midnight; replays use the
/// New York day.
fn bounds(time: i64, size: Size, bar_size: &str) -> Option<(DateTime<Utc>, DateTime<Utc>)> {
    let t = DateTime::from_timestamp(time, 0)?;
    if let Size::Seconds(n) = size {
        return Some((t, t + chrono::Duration::seconds(i64::from(n))));
    }
    let start = calendar::ny_time(t.date_naive(), 0, 0);
    Some((start, calendar::ny_bar_end(start, bar_size)?))
}

fn capture(dir: Option<PathBuf>, ask: Ask) -> Result<Capture, ApiError> {
    let size = size_of(&ask.bar_size).ok_or_else(|| ApiError::bad("Invalid candle size"))?;
    let date = session_date(&ask.session)
        .ok_or_else(|| ApiError::bad("Invalid session date: use YYYY-MM-DD"))?;
    let into = into_session(&ask.start).ok_or_else(|| {
        ApiError::bad("Invalid start time: use HH:MM New York time, 18:00 to 16:59")
    })?;
    let lib = open(dir);
    if lib.markets.is_empty() {
        return Err(ApiError::new(
            StatusCode::NOT_FOUND,
            "No price history found on this machine",
        ));
    }
    let market = lib
        .markets
        .iter()
        .find(|m| m.info.market == ask.market)
        .ok_or_else(|| ApiError::bad("No price history for that market"))?;
    let session = market
        .minutes
        .sessions
        .iter()
        .find(|s| s.date == date)
        .ok_or_else(|| ApiError::bad("No price history for that session"))?;
    let at = DateTime::from_timestamp(session.open + into, 0)
        .ok_or_else(|| ApiError::bad("Invalid start time"))?;
    let window = market
        .around(size, at.timestamp(), BACK, AHEAD)
        .map_err(unread)?;
    let mut bars = Vec::with_capacity(window.bars.len());
    let mut ended = at;
    let mut opened = false;
    for b in window.bars {
        let (start, end) =
            bounds(b.time, size, &ask.bar_size).ok_or_else(|| unread("a candle has no time"))?;
        let opens_here = !opened && end > at;
        opened |= opens_here;
        ended = end;
        bars.push(Bar {
            time: stamp(start),
            open: b.open,
            high: b.high,
            low: b.low,
            close: b.close,
            volume: b.volume,
            baseline: None,
            start_at: opens_here.then(|| stamp(at)),
        });
    }
    if !opened {
        return Err(ApiError::bad("No recorded prices after that time"));
    }
    let (day, clock) = calendar::ny(at);
    let title = ask
        .title
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| {
            format!(
                "{} {}, {}",
                ask.market,
                day.format("%B %-d, %Y"),
                clock.format("%-I:%M %P")
            )
        });
    Ok(Capture {
        // Never the bare market: ES and CL are stock tickers too.
        symbol: format!("{}-FUT", ask.market),
        title,
        capture_mode: "snapshot".into(),
        bar_size: ask.bar_size,
        source: SOURCE.into(),
        started_at: bars[0].time.clone().min(stamp(at)),
        ended_at: stamp(ended),
        bars,
        stream_safe: ask.stream_safe,
        ..Default::default()
    })
}
