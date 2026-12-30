use super::{Answer, ApiError, App, Inner, drawings, symbol_ok};
use alerts::Messenger;
use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
};
use chrono::{DateTime, Duration, TimeZone, Utc};
use engine::OrderPort;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use store::{NewReplay, NewReplayNote, REPLAY_CAP, REPLAY_NOTES_CAP, ReplayMetaPatch, stamp};

pub(crate) const BAR_SIZES: &[&str] = &[
    "1m", "2m", "3m", "5m", "10m", "15m", "30m", "1h", "2h", "3h", "4h", "1D", "1W", "1M",
];
const MAX_BARS: usize = 5_000;
const MAX_TICKS: usize = 20_000;
const MAX_EXECUTIONS: usize = 2_000;
const MAX_EXEC_DAYS: i64 = 366;
const MAX_CREATE_DAYS: i64 = 3_700;
const MAX_TITLE: usize = 120;
const MAX_NOTE_TEXT: usize = 500;
const MAX_TAGS: usize = 10;
const MAX_TAG_LEN: usize = 32;

pub(crate) fn stamp_utc(t: DateTime<Utc>) -> String {
    stamp(t)
}

pub(crate) fn parse_broker_time(s: &str) -> Option<DateTime<Utc>> {
    let s = s.trim();
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Some(dt.to_utc());
    }
    let mut parts = s.split_whitespace();
    let date = parts.next()?;
    let clock = parts.next()?;
    let tz = parts.next();
    if parts.next().is_some() {
        return None;
    }
    let stamp_text = format!("{date} {clock}");
    let ndt = chrono::NaiveDateTime::parse_from_str(&stamp_text, "%Y%m%d %H:%M:%S")
        .or_else(|_| chrono::NaiveDateTime::parse_from_str(&stamp_text, "%Y-%m-%d %H:%M:%S"))
        .ok()?;
    match tz {
        Some("US/Eastern" | "America/New_York") | None => engine::calendar::ny_datetime(ndt),
        Some("EST") => chrono::FixedOffset::west_opt(5 * 3600)?
            .from_local_datetime(&ndt)
            .single()
            .map(|t| t.to_utc()),
        Some("EDT") => chrono::FixedOffset::west_opt(4 * 3600)?
            .from_local_datetime(&ndt)
            .single()
            .map(|t| t.to_utc()),
        Some("UTC" | "GMT") => Some(DateTime::<Utc>::from_naive_utc_and_offset(ndt, Utc)),
        Some(_) => None,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrokerExecution {
    pub broker: String,
    pub mode: String,
    pub account: String,
    pub symbol: String,
    pub side: String,
    pub order_type: String,
    pub qty: f64,
    pub filled_qty: Option<f64>,
    pub price: Option<f64>,
    pub limit_price: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_limit_price: Option<f64>,
    pub session: String,
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_state: Option<String>,
    pub commission: Option<f64>,
    pub strategy: Option<String>,
    pub at: String,
    pub src: String,
}

pub(crate) struct ExecutionPack {
    pub executions: Vec<BrokerExecution>,
    pub warnings: Vec<String>,
    pub truncated: bool,
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    pub(crate) fn replay_executions(
        &self,
        symbol: &str,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
        include_live: bool,
    ) -> Result<ExecutionPack, ApiError> {
        type OrderKey = (&'static str, String);
        type OrderFill = (Option<DateTime<Utc>>, usize, String, f64);
        let store_err = |msg: String| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, msg);
        let fills = self
            .store()
            .fills_for_symbol(symbol, include_live)
            .map_err(|e| store_err(format!("IBKR executions unavailable: {e}")))?;
        let mut order_cache = std::collections::HashMap::<OrderKey, _>::new();
        let mut fills_by_order: std::collections::HashMap<OrderKey, Vec<OrderFill>> =
            std::collections::HashMap::new();
        let mut ibkr_skipped = 0usize;
        enum ExecItem {
            Ibkr(store::Fill),
            Ready(Box<BrokerExecution>),
        }
        let mut candidates: Vec<(DateTime<Utc>, String, usize, ExecItem)> = Vec::new();
        for (idx, f) in fills.into_iter().enumerate() {
            let parsed = parse_broker_time(&f.filled_at);
            fills_by_order
                .entry((f.mode.as_str(), f.order_ref.clone()))
                .or_default()
                .push((parsed, idx, f.exec_id.clone(), f.shares));
            let Some(dt) = parsed else {
                ibkr_skipped += 1;
                continue;
            };
            if dt < from || dt > to {
                continue;
            }
            if !matches!(f.side.as_str(), "BUY" | "SELL") {
                continue;
            }
            candidates.push((dt, "fills".into(), idx, ExecItem::Ibkr(f)));
        }

        let (alpaca_rows, alpaca_skipped) = self
            .alpaca_replay_executions(symbol, from, to, include_live)
            .map_err(store_err)?;
        let (webull_rows, webull_skipped) = self
            .webull_replay_executions(symbol, from, to, include_live)
            .map_err(store_err)?;
        let (schwab_rows, schwab_skipped) = self
            .schwab_replay_executions(symbol, from, to, include_live)
            .map_err(store_err)?;

        for (idx, row) in alpaca_rows
            .into_iter()
            .chain(webull_rows)
            .chain(schwab_rows)
            .enumerate()
        {
            if !matches!(row.side.as_str(), "BUY" | "SELL") {
                continue;
            }
            if let Some(dt) = parse_broker_time(&row.at) {
                let src = row.src.clone();
                candidates.push((dt, src, idx, ExecItem::Ready(Box::new(row))));
            }
        }

        candidates.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| a.1.cmp(&b.1))
                .then_with(|| a.2.cmp(&b.2))
        });

        let mut warnings = Vec::new();
        for (name, count) in [
            ("IBKR", ibkr_skipped),
            ("Alpaca", alpaca_skipped),
            ("Webull", webull_skipped),
            ("Schwab", schwab_skipped),
        ] {
            if count > 0 {
                warnings.push(format!(
                    "Skipped {count} {name} execution(s) (invalid record or unrecognized timestamp)"
                ));
            }
        }
        let truncated = candidates.len() > MAX_EXECUTIONS;
        if truncated {
            candidates.truncate(MAX_EXECUTIONS);
            warnings.push(format!(
                "Execution history truncated to {MAX_EXECUTIONS} items; narrow the range."
            ));
        }

        let mut executions = Vec::with_capacity(candidates.len());
        for (dt, _, _, item) in candidates {
            match item {
                ExecItem::Ready(row) => executions.push(*row),
                ExecItem::Ibkr(f) => {
                    let key = (f.mode.as_str(), f.order_ref.clone());
                    let (order, session, fill_states) = if let Some(cached) = order_cache.get(&key)
                    {
                        cached
                    } else {
                        let order =
                            self.store()
                                .order_by_ref(f.mode, &f.order_ref)
                                .map_err(|e| {
                                    store_err(format!("IBKR order lookup unavailable: {e}"))
                                })?;
                        let session = self
                            .store()
                            .order_session(f.mode, &f.order_ref)
                            .map_err(|e| {
                                store_err(format!("IBKR session lookup unavailable: {e}"))
                            })?
                            .map(|r| r.0)
                            .unwrap_or_default();
                        let mut fill_states = std::collections::HashMap::<String, String>::new();
                        if let Some(ref o) = order
                            && let Some(mut ordered) = fills_by_order.remove(&key)
                        {
                            ordered.sort_by(|a, b| {
                                a.0.is_none()
                                    .cmp(&b.0.is_none())
                                    .then_with(|| a.0.cmp(&b.0))
                                    .then_with(|| a.1.cmp(&b.1))
                            });
                            let mut cum = 0.0f64;
                            for (_, _, exec_id, shares) in ordered {
                                cum += shares;
                                let state = if o.shares > 0.0 && cum + 1e-9 < o.shares {
                                    "PARTIAL FILL"
                                } else {
                                    "FILLED"
                                };
                                fill_states.insert(exec_id, state.to_string());
                            }
                        }
                        order_cache
                            .entry(key)
                            .or_insert((order, session, fill_states))
                    };
                    executions.push(BrokerExecution {
                        broker: "IBKR".into(),
                        mode: f.mode.as_str().to_ascii_uppercase(),
                        account: String::new(),
                        symbol: f.symbol,
                        side: f.side.as_str().into(),
                        order_type: order
                            .as_ref()
                            .map(|o| o.order_type.clone())
                            .unwrap_or_default(),
                        qty: order.as_ref().map_or(f.shares, |o| o.shares),
                        filled_qty: Some(f.shares),
                        price: Some(f.price),
                        limit_price: None,
                        latest_limit_price: order.as_ref().and_then(|o| o.limit_price),
                        session: session.clone(),
                        state: fill_states
                            .get(&f.exec_id)
                            .cloned()
                            .unwrap_or_else(|| "FILLED".into()),
                        latest_state: None,
                        commission: Some(f.commission),
                        strategy: order.as_ref().map(|o| o.strategy.clone()),
                        at: stamp(dt),
                        src: "fills".into(),
                    });
                }
            }
        }
        Ok(ExecutionPack {
            executions,
            warnings,
            truncated,
        })
    }
}

fn missing() -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, "Replay or note missing")
}

fn check(ok: bool, msg: &str) -> Result<(), ApiError> {
    if ok { Ok(()) } else { Err(ApiError::bad(msg)) }
}

fn clean(s: &str, max: usize) -> Result<(), ApiError> {
    check(
        s.chars().count() <= max && !s.chars().any(|c| {
            c.is_control()
                || matches!(c as u32,0x061c|0x200b..=0x200f|0x202a..=0x202e|0x2060..=0x206f|0xfeff)
        }),
        "Invalid text or length",
    )
}

fn symbol(s: &str) -> Result<String, ApiError> {
    clean(s, 32)?;
    let s = s.trim().to_ascii_uppercase();
    check(symbol_ok(&s), "Invalid symbol")?;
    Ok(s)
}

fn time(s: &str) -> Result<DateTime<Utc>, ApiError> {
    DateTime::parse_from_rfc3339(s)
        .map(|t| t.to_utc())
        .map_err(|_| ApiError::bad("Expected RFC3339 time"))
}

fn window(from: &str, to: &str) -> Result<(DateTime<Utc>, DateTime<Utc>), ApiError> {
    let (a, b) = (time(from)?, time(to)?);
    check(a <= b, "Reversed time range")?;
    Ok((a, b))
}

fn grade(s: &str) -> Result<(), ApiError> {
    check(matches!(s, "" | "A" | "B" | "C" | "D"), "Invalid grade")
}

fn tags(v: &[String]) -> Result<String, ApiError> {
    check(v.len() <= MAX_TAGS, "Too many tags")?;
    for t in v {
        clean(t, MAX_TAG_LEN)?;
        check(!t.trim().is_empty(), "Empty tag")?;
    }
    Ok(json!(v).to_string())
}

fn unpack(row: impl Serialize, keys: &[&str]) -> Value {
    let mut v = json!(row);
    for key in keys {
        let raw = v
            .as_object_mut()
            .and_then(|obj| obj.remove(&format!("{key}_json")));
        v[*key] = raw
            .as_ref()
            .and_then(Value::as_str)
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or_else(|| json!([]));
    }
    v
}

#[derive(Deserialize)]
pub struct List {
    symbol: Option<String>,
    grade: Option<String>,
    tag: Option<String>,
    limit: Option<usize>,
}

pub async fn list<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<List>,
) -> Answer {
    app.require(&headers)?;
    let sym = q
        .symbol
        .filter(|s| !s.is_empty())
        .as_deref()
        .map(symbol)
        .transpose()?;
    let g = q.grade.filter(|s| !s.is_empty());
    grade(g.as_deref().unwrap_or_default())?;
    let tag = q.tag.as_deref().map(str::trim).filter(|s| !s.is_empty());
    if let Some(t) = tag {
        clean(t, MAX_TAG_LEN)?;
    }
    let rows = app.store().replays_list(
        sym.as_deref(),
        g.as_deref(),
        tag,
        q.limit.unwrap_or(REPLAY_CAP),
    )?;
    let summaries: Vec<_> = rows
        .into_iter()
        .map(|r| unpack(r, &["tags", "brokers", "warnings"]))
        .collect();
    Ok(Json(json!({"replays":summaries})))
}

#[derive(Deserialize)]
pub struct Range {
    symbol: String,
    from: String,
    to: String,
    #[serde(default)]
    include_live: bool,
}

pub async fn executions<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<Range>,
) -> Answer {
    app.require(&headers)?;
    let sym = symbol(&q.symbol)?;
    let (a, b) = window(&q.from, &q.to)?;
    check(
        b - a <= Duration::days(MAX_EXEC_DAYS),
        "Time range exceeds 366 days",
    )?;
    let pack = app.replay_executions(&sym, a, b, q.include_live)?;
    Ok(Json(json!({
        "executions": pack.executions,
        "warnings": pack.warnings,
        "truncated": pack.truncated,
    })))
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BarBaseline {
    at: String,
    open: f64,
    high: f64,
    low: f64,
    close: f64,
    #[serde(default)]
    volume: f64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Bar {
    pub(crate) time: String,
    pub(crate) open: f64,
    pub(crate) high: f64,
    pub(crate) low: f64,
    pub(crate) close: f64,
    #[serde(default)]
    pub(crate) volume: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) baseline: Option<BarBaseline>,
    /// The moment the replay opens at, on the first bar still unfinished then. Never from a client.
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub(crate) start_at: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Tick {
    at: String,
    price: f64,
    #[serde(default)]
    volume: f64,
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Capture {
    pub(crate) symbol: String,
    pub(crate) title: String,
    pub(crate) capture_mode: String,
    pub(crate) bar_size: String,
    pub(crate) source: String,
    pub(crate) started_at: String,
    pub(crate) ended_at: String,
    pub(crate) grade: String,
    pub(crate) tags: Vec<String>,
    pub(crate) trade_id: Option<i64>,
    pub(crate) bars: Vec<Bar>,
    pub(crate) ticks: Vec<Tick>,
    pub(crate) stream_safe: bool,
}

pub async fn create<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Json(r): Json<Capture>,
) -> Answer {
    app.require(&headers)?;
    save(&app, r)
}

/// Checks a capture and saves it: the one way a replay is made.
pub(crate) fn save<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    mut r: Capture,
) -> Answer {
    let sym = symbol(&r.symbol)?;
    let (a, b) = window(&r.started_at, &r.ended_at)?;
    clean(&r.title, MAX_TITLE)?;
    clean(&r.source, 100)?;
    grade(&r.grade)?;
    let tags_json = tags(&r.tags)?;
    if r.bar_size.is_empty() {
        r.bar_size = "1m".into()
    }
    check(BAR_SIZES.contains(&r.bar_size.as_str()), "Invalid interval")?;
    check(
        matches!(r.capture_mode.as_str(), "snapshot" | "live")
            && (r.capture_mode == "live" || r.ticks.is_empty()),
        "Invalid capture mode",
    )?;
    check(
        !r.bars.is_empty() && r.bars.len() <= MAX_BARS && r.ticks.len() <= MAX_TICKS,
        "Invalid sample count",
    )?;
    check(r.trade_id.is_none_or(|id| id > 0), "Invalid trade id")?;
    check(
        b - a <= Duration::days(MAX_CREATE_DAYS),
        "Time range too wide",
    )?;
    let intra_bounds: Option<(i64, i64)> = match r.bar_size.as_str() {
        "1m" => Some((60_000, 60_000)),
        "2m" => Some((120_000, 120_000)),
        "3m" => Some((180_000, 180_000)),
        "5m" => Some((300_000, 300_000)),
        "10m" => Some((600_000, 600_000)),
        "15m" => Some((900_000, 900_000)),
        "30m" => Some((1_800_000, 1_800_000)),
        "1h" => Some((3_600_000, 1_800_000)),
        "2h" => Some((7_200_000, 1_800_000)),
        "3h" => Some((10_800_000, 1_800_000)),
        "4h" => Some((14_400_000, 1_800_000)),
        "1D" | "1W" | "1M" => None,
        _ => return Err(ApiError::bad("Invalid interval")),
    };
    let a_ms = a.timestamp_millis();
    let b_ms = b.timestamp_millis();
    let mut prev_ms: Option<i64> = None;
    let mut prev_bucket: Option<(i32, u32, u32)> = None;
    let mut bar_starts = Vec::with_capacity(r.bars.len());
    let mut bar_dts = Vec::with_capacity(r.bars.len());
    for bar in &mut r.bars {
        let t_raw = time(&bar.time)?;
        let t_ms = t_raw.timestamp_millis();
        let t_norm =
            DateTime::from_timestamp_millis(t_ms).ok_or_else(|| ApiError::bad("Invalid candle"))?;
        let spacing_ok = if let Some((_, min_step_ms)) = intra_bounds {
            prev_ms.is_none_or(|p| t_ms >= p + min_step_ms)
        } else {
            let bucket = engine::calendar::ny_bar_bucket(t_norm, &r.bar_size)
                .ok_or_else(|| ApiError::bad("Invalid interval"))?;
            let ok = prev_bucket.is_none_or(|pb| pb < bucket);
            prev_bucket = Some(bucket);
            ok
        };
        check(
            (a_ms..=b_ms).contains(&t_ms)
                && spacing_ok
                && bar.open.is_finite()
                && bar.high.is_finite()
                && bar.low.is_finite()
                && bar.close.is_finite()
                && bar.volume.is_finite()
                && bar.low > 0.
                && bar.low <= bar.open.min(bar.close)
                && bar.high >= bar.open.max(bar.close)
                && bar.volume >= 0.,
            "Invalid candle",
        )?;
        bar.time = stamp(t_norm);
        prev_ms = Some(t_ms);
        bar_starts.push(t_ms);
        bar_dts.push(t_norm);
    }
    let mut eff_ends = Vec::with_capacity(r.bars.len());
    for i in 0..r.bars.len() {
        let nat_end = if let Some((dur_ms, _)) = intra_bounds {
            bar_starts[i] + dur_ms
        } else {
            engine::calendar::ny_bar_end(bar_dts[i], &r.bar_size)
                .ok_or_else(|| ApiError::bad("Invalid interval"))?
                .timestamp_millis()
        };
        let eff_end = if i + 1 < bar_starts.len() {
            nat_end.min(bar_starts[i + 1])
        } else {
            nat_end
        };
        eff_ends.push(eff_end);
    }
    let mut bar_has_baseline = Vec::with_capacity(r.bars.len());
    let mut bar_base_ms = Vec::with_capacity(r.bars.len());
    let mut bar_base_vol = Vec::with_capacity(r.bars.len());
    for (i, bar) in r.bars.iter_mut().enumerate() {
        if let Some(ref mut bl) = bar.baseline {
            check(r.capture_mode == "live", "Invalid baseline")?;
            let bt_raw = time(&bl.at)?;
            let bt_ms = bt_raw.timestamp_millis();
            let bt_norm = DateTime::from_timestamp_millis(bt_ms)
                .ok_or_else(|| ApiError::bad("Invalid baseline"))?;
            check(
                bt_ms >= bar_starts[i]
                    && bt_ms < eff_ends[i]
                    && bt_ms <= b_ms
                    && bl.open.is_finite()
                    && bl.high.is_finite()
                    && bl.low.is_finite()
                    && bl.close.is_finite()
                    && bl.volume.is_finite()
                    && bl.low > 0.
                    && bl.low <= bl.open.min(bl.close)
                    && bl.high >= bl.open.max(bl.close)
                    && bl.volume >= 0.
                    && bar.low <= bl.low
                    && bl.high <= bar.high
                    && bl.volume <= bar.volume,
                "Invalid baseline",
            )?;
            bl.at = stamp(bt_norm);
            bar_has_baseline.push(true);
            bar_base_ms.push(bt_ms);
            bar_base_vol.push(bl.volume);
        } else {
            bar_has_baseline.push(false);
            bar_base_ms.push(bar_starts[i]);
            bar_base_vol.push(0.0);
        }
    }
    let first_bar_ms = bar_starts[0];
    let mut bi = 0usize;
    let mut cur_bar = 0usize;
    let mut bar_tick_vol = 0.0_f64;
    let mut prev_tick: Option<(i64, f64, f64)> = None;
    let mut cleaned_ticks = Vec::with_capacity(r.ticks.len());
    for mut tick in r.ticks {
        let t_raw = time(&tick.at)?;
        let t_ms = t_raw.timestamp_millis();
        let t_norm =
            DateTime::from_timestamp_millis(t_ms).ok_or_else(|| ApiError::bad("Invalid tick"))?;
        while bi + 1 < bar_starts.len() && t_ms >= bar_starts[bi + 1] {
            bi += 1;
        }
        if bi != cur_bar {
            cur_bar = bi;
            bar_tick_vol = 0.0;
        }
        bar_tick_vol += tick.volume;
        check(
            (first_bar_ms..=b_ms).contains(&t_ms)
                && if bar_has_baseline[bi] {
                    t_ms > bar_base_ms[bi]
                } else {
                    t_ms >= bar_base_ms[bi]
                }
                && t_ms < eff_ends[bi]
                && prev_tick.is_none_or(|(pt_ms, _, _)| pt_ms <= t_ms)
                && tick.price.is_finite()
                && tick.volume.is_finite()
                && tick.price > 0.
                && tick.volume >= 0.
                && bar_base_vol[bi] + bar_tick_vol <= r.bars[bi].volume + 1e-6,
            "Invalid tick",
        )?;
        tick.at = stamp(t_norm);
        if prev_tick.is_some_and(|(pt_ms, pp, pv)| {
            pt_ms == t_ms && tick.price == pp && tick.volume == 0. && pv == 0.
        }) {
            continue;
        }
        prev_tick = Some((t_ms, tick.price, tick.volume));
        cleaned_ticks.push(tick);
    }
    r.ticks = cleaned_ticks;
    let pack = app.replay_executions(
        &sym,
        a - Duration::minutes(15),
        b + Duration::minutes(15),
        true,
    )?;
    let executions = pack.executions;
    let brokers: Vec<String> = executions
        .iter()
        .map(|e| e.broker.clone())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    let drawings: Vec<_> = app
        .store()
        .drawings(&sym, None)?
        .iter()
        .map(drawings::to_json)
        .collect();
    let news_refs = app
        .replay_news_ids(&sym, a - Duration::minutes(15), b, 50)
        .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let row = app
        .store()
        .replay_add(
            &NewReplay {
                symbol: sym,
                title: r.title,
                capture_mode: r.capture_mode,
                bar_size: r.bar_size,
                source: r.source,
                started_at: stamp(a),
                ended_at: stamp(b),
                grade: r.grade,
                tags_json,
                trade_id: r.trade_id,
                bar_count: r.bars.len(),
                tick_count: r.ticks.len(),
                execution_count: executions.len(),
                brokers_json: json!(brokers).to_string(),
                warnings_json: json!(pack.warnings).to_string(),
                executions_truncated: pack.truncated,
                bars_json: json!(r.bars).to_string(),
                ticks_json: json!(r.ticks).to_string(),
                executions_json: json!(executions).to_string(),
                drawings_json: json!(drawings).to_string(),
                news_json: json!(news_refs).to_string(),
                stream_safe: r.stream_safe,
                created_by: "jeszie".into(),
            },
            REPLAY_CAP,
        )
        .map_err(|_| ApiError::bad("Cannot save replay. Check saved setup limit."))?;
    Ok(Json(
        json!({"id": row.id, "warnings": pack.warnings, "executions_truncated": pack.truncated}),
    ))
}

pub async fn detail<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Answer {
    app.require(&headers)?;
    let (r, notes) = app.store().replay_get(id)?.ok_or_else(missing)?;
    let start_dt = time(&r.started_at)?;
    let end_dt = time(&r.ended_at)?;
    let news_refs: Vec<crate::newsfeed::NewsRef> =
        serde_json::from_str(&r.news_json).unwrap_or_default();
    let news = app
        .replay_news_by_ids(
            &news_refs,
            &r.symbol,
            start_dt - Duration::minutes(15),
            end_dt,
            50,
        )
        .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let mut v = unpack(
        r,
        &[
            "tags",
            "bars",
            "ticks",
            "drawings",
            "executions",
            "brokers",
            "warnings",
        ],
    );
    if let Some(obj) = v.as_object_mut() {
        obj.remove("news_json");
    }
    v["news"] = Value::Array(news);
    v["notes"] = json!(notes);
    Ok(Json(v))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Patch {
    title: Option<String>,
    grade: Option<String>,
    tags: Option<Vec<String>>,
    stream_safe: Option<bool>,
}

pub async fn edit<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(p): Json<Patch>,
) -> Answer {
    app.require(&headers)?;
    clean(p.title.as_deref().unwrap_or_default(), MAX_TITLE)?;
    grade(p.grade.as_deref().unwrap_or_default())?;
    app.store()
        .replay_update_meta(
            id,
            &ReplayMetaPatch {
                title: p.title,
                grade: p.grade,
                tags_json: p.tags.as_deref().map(tags).transpose()?,
                stream_safe: p.stream_safe,
            },
        )?
        .ok_or_else(missing)?;
    Ok(Json(json!({"id":id})))
}

pub async fn delete<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Answer {
    app.require(&headers)?;
    if !app.store().replay_delete(id)? {
        return Err(missing());
    }
    Ok(Json(json!({"deleted":true})))
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Note {
    at_ms: Option<i64>,
    bar_time: String,
    price: Option<f64>,
    kind: String,
    tag: String,
    text: String,
}

impl Note {
    fn validate(&self) -> Result<(), ApiError> {
        clean(&self.text, MAX_NOTE_TEXT)?;
        if !self.bar_time.is_empty() {
            time(&self.bar_time)?;
        }
        check(
            !self.text.trim().is_empty()
                && self.price.is_none_or(|p| p > 0.)
                && matches!(self.kind.as_str(), "" | "note" | "level")
                && (self.kind != "level" || self.price.is_some())
                && matches!(
                    self.tag.as_str(),
                    "" | "entry" | "exit" | "good" | "mistake" | "idea"
                ),
            "Invalid note",
        )
    }
}

pub async fn add_note<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(n): Json<Note>,
) -> Answer {
    app.require(&headers)?;
    n.validate()?;
    let at_ms = n.at_ms.ok_or_else(|| ApiError::bad("Missing time"))?;
    let (r, _) = app.store().replay_get(id)?.ok_or_else(missing)?;
    let start_dt = time(&r.started_at)?;
    let end_dt = time(&r.ended_at)?;
    check(
        (start_dt.timestamp_millis()..=end_dt.timestamp_millis()).contains(&at_ms),
        "Time outside setup",
    )?;
    let bar_time = if n.bar_time.is_empty() {
        String::new()
    } else {
        let bt = time(&n.bar_time)?;
        check((start_dt..=end_dt).contains(&bt), "Bar time outside setup")?;
        stamp(bt)
    };
    let saved = app
        .store()
        .replay_note_add(
            &NewReplayNote {
                replay_id: id,
                at_ms,
                bar_time,
                price: n.price,
                kind: if n.kind.is_empty() {
                    "note".into()
                } else {
                    n.kind
                },
                tag: n.tag,
                text: n.text,
                author: "jeszie".into(),
            },
            REPLAY_NOTES_CAP,
        )
        .map_err(|_| ApiError::bad("Cannot add note. Check note limit."))?;
    Ok(Json(json!(saved)))
}

pub async fn edit_note<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Path((id, nid)): Path<(i64, i64)>,
    Json(n): Json<Note>,
) -> Answer {
    app.require(&headers)?;
    n.validate()?;
    let existing = app.store().replay_note_get(id, nid)?.ok_or_else(missing)?;
    check(
        existing.kind != "level" || n.price.is_some(),
        "Level note requires price",
    )?;
    let saved = app
        .store()
        .replay_note_edit(id, nid, &n.text, &n.tag, n.price)?
        .ok_or_else(missing)?;
    Ok(Json(json!(saved)))
}

pub async fn delete_note<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Path((id, nid)): Path<(i64, i64)>,
) -> Answer {
    app.require(&headers)?;
    if !app.store().replay_note_delete(id, nid)? {
        return Err(missing());
    }
    Ok(Json(json!({"deleted":true})))
}
