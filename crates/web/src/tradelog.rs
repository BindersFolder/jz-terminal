use std::net::SocketAddr;

use axum::Json;
use axum::extract::{ConnectInfo, Query, State};
use axum::http::HeaderMap;
use chrono::{Datelike, NaiveDate};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Answer, ApiError, App, BY, symbol_ok};
use alerts::Messenger;
use engine::{OrderPort, calendar};

pub const LIST_MAX: usize = 500;
pub const ENTRY_GRADE_WITHIN: chrono::Duration = chrono::Duration::hours(4);

fn time_ok(s: &str) -> bool {
    chrono::DateTime::parse_from_rfc3339(s).is_ok()
        || NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok()
}

fn month_bounds(
    asked: Option<&str>,
    now: chrono::DateTime<chrono::Utc>,
) -> Result<(String, String, String), ApiError> {
    let first = match asked {
        Some(m) => {
            if m.len() != 7 {
                return Err(ApiError::bad("grade_month: YYYY-MM"));
            }
            NaiveDate::parse_from_str(&format!("{m}-01"), "%Y-%m-%d")
                .map_err(|_| ApiError::bad("grade_month: YYYY-MM"))?
        }
        None => {
            let d = calendar::scanner_day(now);
            NaiveDate::from_ymd_opt(d.year(), d.month(), 1)
                .ok_or_else(|| ApiError::bad("grade_month: YYYY-MM"))?
        }
    };
    let next = if first.month() == 12 {
        NaiveDate::from_ymd_opt(first.year() + 1, 1, 1)
    } else {
        NaiveDate::from_ymd_opt(first.year(), first.month() + 1, 1)
    }
    .ok_or_else(|| ApiError::bad("grade_month: YYYY-MM"))?;
    let label = format!("{:04}-{:02}", first.year(), first.month());
    Ok((
        label,
        store::stamp(calendar::ny_time(first, 4, 0)),
        store::stamp(calendar::ny_time(next, 4, 0)),
    ))
}

pub fn row_json(r: &store::TradeRow) -> Value {
    let mut v = serde_json::to_value(r).unwrap_or(Value::Null);
    v["src"] = json!(format!(
        "scanner_trades row {}; fills rows {:?} and {:?}",
        r.id, r.entry_fill_ids, r.exit_fill_ids
    ));
    if r.scan_at_entry.is_none() {
        v["scan_at_entry"] = json!("no scan at entry");
    }
    v
}

fn same_f64(a: f64, b: f64) -> bool {
    a.is_finite() && b.is_finite() && (a - b).abs() <= 1e-6 * (1.0 + a.abs().max(b.abs()))
}

fn trip_matches(a: &store::RoundTrip, b: &store::RoundTrip) -> bool {
    a.strategy == b.strategy
        && a.mode == b.mode
        && a.symbol == b.symbol
        && a.side == b.side
        && a.entry_at == b.entry_at
        && a.exit_at == b.exit_at
        && a.hold_secs == b.hold_secs
        && same_f64(a.shares, b.shares)
        && same_f64(a.entry_price, b.entry_price)
        && same_f64(a.exit_price, b.exit_price)
        && same_f64(a.gross_usd, b.gross_usd)
        && same_f64(a.commission_usd, b.commission_usd)
        && same_f64(a.pnl_usd, b.pnl_usd)
        && same_f64(a.cents_per_share, b.cents_per_share)
}

fn fill_matches(a: &store::LogFill, b: &store::LogFill) -> bool {
    a.strategy == b.strategy
        && a.mode == b.mode
        && a.symbol == b.symbol
        && a.side == b.side
        && a.filled_at == b.filled_at
        && same_f64(a.shares, b.shares)
        && same_f64(a.price, b.price)
        && same_f64(a.commission, b.commission)
}

fn taken_back_after(taken_back_at: &str, created_at: &str) -> bool {
    match (
        crate::replays::parse_broker_time(taken_back_at),
        crate::replays::parse_broker_time(created_at),
    ) {
        (Some(tb), Some(cr)) => tb >= cr,
        _ => taken_back_at >= created_at,
    }
}

fn rows_json_with_bounds(
    store: &store::Store,
    rows: &[store::TradeRow],
) -> Result<Vec<Value>, ApiError> {
    let mut all_ids = Vec::new();
    for r in rows {
        all_ids.extend_from_slice(&r.entry_fill_ids);
        all_ids.extend_from_slice(&r.exit_fill_ids);
    }
    let (by_id, taken_back_by_id) = if all_ids.is_empty() {
        (
            std::collections::HashMap::new(),
            std::collections::HashMap::new(),
        )
    } else {
        (
            store.trade_fills_by_ids(&all_ids)?,
            store.trade_fills_taken_back_by_ids(&all_ids)?,
        )
    };
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let mut v = row_json(r);
        let parsed = if r.entry_fill_ids.is_empty() && r.exit_fill_ids.is_empty() {
            [
                crate::replays::parse_broker_time(&r.trip.entry_at),
                crate::replays::parse_broker_time(&r.trip.exit_at),
            ]
            .into_iter()
            .collect::<Option<Vec<_>>>()
        } else if r.entry_fill_ids.is_empty() || r.exit_fill_ids.is_empty() {
            None
        } else {
            let entry: Option<Vec<store::LogFill>> = r
                .entry_fill_ids
                .iter()
                .map(|id| by_id.get(id).cloned())
                .collect();
            let exit: Option<Vec<store::LogFill>> = r
                .exit_fill_ids
                .iter()
                .map(|id| by_id.get(id).cloned())
                .collect();
            match (entry, exit) {
                (Some(entry), Some(exit))
                    if store::round_trip(&entry, &exit)
                        .ok()
                        .is_some_and(|rt| trip_matches(&rt, &r.trip))
                        && entry.iter().chain(exit.iter()).all(|f| {
                            taken_back_by_id.get(&f.id).is_none_or(|hist| {
                                hist.iter()
                                    .find(|(tb_at, _)| taken_back_after(tb_at, &r.created_at))
                                    .is_none_or(|(_, orig)| fill_matches(f, orig))
                            })
                        }) =>
                {
                    entry
                        .iter()
                        .chain(exit.iter())
                        .map(|f| crate::replays::parse_broker_time(&f.filled_at))
                        .collect::<Option<Vec<_>>>()
                }
                _ => None,
            }
        };
        if let Some(dts) = parsed.filter(|v| !v.is_empty()) {
            let min_dt = dts.iter().min().copied().unwrap();
            let max_dt = dts.iter().max().copied().unwrap();
            v["replay_from"] = json!(crate::replays::stamp_utc(min_dt));
            v["replay_to"] = json!(crate::replays::stamp_utc(max_dt));
        } else {
            v["replay_from"] = Value::Null;
            v["replay_to"] = Value::Null;
        }
        out.push(v);
    }
    Ok(out)
}

#[derive(Deserialize)]
pub struct ListQ {
    #[serde(default)]
    from: Option<String>,
    #[serde(default)]
    to: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
    #[serde(default)]
    days: Option<i64>,
    #[serde(default)]
    grade_month: Option<String>,
}

pub async fn list<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<ListQ>,
) -> Answer {
    app.require(&headers)?;
    for b in [&q.from, &q.to].into_iter().flatten() {
        if !time_ok(b) {
            return Err(ApiError::bad("from and to: a date (YYYY-MM-DD) or a time"));
        }
    }
    let since = q
        .days
        .filter(|d| (1..=3650).contains(d))
        .map(|d| store::stamp(app.host.now() - chrono::Duration::days(d)));
    if q.days.is_some() && since.is_none() {
        return Err(ApiError::bad("days: 1 to 3650"));
    }
    let (grade_month, m_from, m_to) = month_bounds(q.grade_month.as_deref(), app.host.now())?;
    let rows = app.store().trade_log_list(
        since.as_deref().or(q.from.as_deref()),
        q.to.as_deref(),
        q.limit.unwrap_or(LIST_MAX).min(LIST_MAX),
    )?;
    let month_rows = app
        .store()
        .trade_log_list(Some(&m_from), Some(&m_to), usize::MAX)?;
    let entry_grades = app.store().entry_grades_recent(15)?;
    let json_rows = rows_json_with_bounds(app.store(), &rows)?;
    Ok(Json(json!({
        "rows": json_rows,
        "week": store::week_strip(&rows),
        "grade_month": grade_month,
        "by_grade": store::results_by_grade(&month_rows),
        "by_grade_src": format!("tables scanner_trades and scanner_trade_grades for {grade_month}"),
        "entry_grades": entry_grades,
        "src": "table scanner_trades (worked out from table fills)",
    })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AddBody {
    entry_fill_ids: Vec<i64>,
    exit_fill_ids: Vec<i64>,
    #[serde(default)]
    grade: Option<String>,
    #[serde(default)]
    stop_price: Option<f64>,
}

pub async fn add<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<AddBody>,
) -> Answer {
    app.require(&headers)?;
    if let Some(g) = &b.grade
        && let Err(e) = store::grade_ok(g)
    {
        return Err(ApiError::bad(e.to_string()));
    }
    if let Err(e) = store::stop_ok(b.stop_price) {
        return Err(ApiError::bad(e.to_string()));
    }
    let scan = scan_at_entry(app.store(), &b.entry_fill_ids);
    let id = match app.store().trade_log_add_graded(
        &b.entry_fill_ids,
        &b.exit_fill_ids,
        scan.as_ref(),
        BY,
        b.grade.as_deref(),
        b.stop_price,
        ENTRY_GRADE_WITHIN,
    ) {
        Ok(id) => id,
        Err(e) => {
            app.log("/api/tradelog/add", peer, &format!("refused: {e}"));
            return Err(ApiError::bad(e.to_string()));
        }
    };
    app.log("/api/tradelog/add", peer, &format!("row {id}"));
    let r = app
        .store()
        .trade_log_get(id)?
        .ok_or_else(|| ApiError::bad("the row was not found after it was made"))?;
    let row = rows_json_with_bounds(app.store(), std::slice::from_ref(&r))?
        .into_iter()
        .next()
        .ok_or_else(|| ApiError::bad("the row was not found after it was made"))?;
    Ok(Json(json!({"saved": true, "row": row})))
}

pub const SCAN_WITHIN: chrono::Duration = chrono::Duration::minutes(15);

pub fn scan_at_entry(store: &store::Store, entry_fill_ids: &[i64]) -> Option<Value> {
    let fills = store.trade_log_fills(entry_fill_ids).ok()?;
    let first = fills.iter().min_by(|a, b| a.filled_at.cmp(&b.filled_at))?;
    let at = chrono::DateTime::parse_from_rfc3339(&first.filled_at)
        .ok()?
        .with_timezone(&chrono::Utc);
    store.scanner_hit_at(&first.symbol, at, SCAN_WITHIN).ok()?
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EditBody {
    id: i64,
    #[serde(default)]
    time_frame: Option<String>,
    #[serde(default)]
    candle_pattern: Option<String>,
    #[serde(default)]
    notes: Option<String>,
    #[serde(default)]
    chart_picture: Option<String>,
    #[serde(default)]
    grade: Option<String>,
    #[serde(default)]
    stop_price: Option<f64>,
    #[serde(default)]
    clear_stop: bool,
}

pub async fn edit<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<EditBody>,
) -> Answer {
    app.require(&headers)?;
    let stop_price = if b.clear_stop {
        Some(None)
    } else {
        b.stop_price.map(Some)
    };
    let picks = store::TradePicks {
        time_frame: b.time_frame,
        candle_pattern: b.candle_pattern.map(|s| news::clean_text(&s)),
        notes: b.notes,
        chart_picture: b.chart_picture,
        grade: b.grade,
        stop_price,
    };
    if let Err(e) = store::picks_ok(&picks) {
        return Err(ApiError::bad(e.to_string()));
    }
    if !app.store().trade_log_edit(b.id, &picks)? {
        return Err(ApiError::bad("no such row"));
    }
    app.log("/api/tradelog/edit", peer, &format!("row {}", b.id));
    let r = app
        .store()
        .trade_log_get(b.id)?
        .ok_or_else(|| ApiError::bad("no such row"))?;
    let row = rows_json_with_bounds(app.store(), std::slice::from_ref(&r))?
        .into_iter()
        .next()
        .ok_or_else(|| ApiError::bad("no such row"))?;
    Ok(Json(json!({"saved": true, "row": row})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GradeBody {
    #[serde(default)]
    symbol: Option<String>,
    #[serde(default)]
    fill_id: Option<i64>,
    grade: String,
    #[serde(default)]
    stop_price: Option<f64>,
}

pub async fn set_grade<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<GradeBody>,
) -> Answer {
    app.require(&headers)?;
    let now = app.host.now();
    match (b.symbol.as_deref(), b.fill_id) {
        (None, Some(fill_id)) => {
            let sym = app
                .store()
                .entry_grade_set_fill(fill_id, &b.grade, b.stop_price, now, BY)
                .map_err(|e| ApiError::bad(e.to_string()))?;
            app.log(
                "/api/tradelog/grade",
                peer,
                &format!("fill {fill_id} ({sym}): grade {:?}", b.grade),
            );
            Ok(Json(json!({
                "saved": true,
                "fill_id": fill_id,
                "symbol": sym,
                "grade": b.grade,
                "stop_price": b.stop_price,
                "src": "table scanner_entry_grades",
            })))
        }
        (Some(raw), None) => {
            let sym = raw.trim().to_ascii_uppercase();
            if !symbol_ok(&sym) {
                return Err(ApiError::bad("not a symbol"));
            }
            let id = app
                .store()
                .entry_grade_add_symbol(&sym, &b.grade, b.stop_price, now, BY)
                .map_err(|e| ApiError::bad(e.to_string()))?;
            app.log(
                "/api/tradelog/grade",
                peer,
                &format!("{sym}: grade {} before entry", b.grade),
            );
            Ok(Json(json!({
                "saved": true,
                "id": id,
                "symbol": sym,
                "grade": b.grade,
                "stop_price": b.stop_price,
                "src": format!("table scanner_entry_grades, row id={id}"),
            })))
        }
        _ => Err(ApiError::bad("give symbol or fill_id, not both")),
    }
}
