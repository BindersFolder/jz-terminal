use std::net::SocketAddr;

use axum::Json;
use axum::extract::{ConnectInfo, Query, State};
use axum::http::HeaderMap;
use chrono::{Duration, NaiveDate};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Answer, ApiError, App, BY, symbol_ok};
use alerts::Messenger;
use engine::{OrderPort, calendar};

pub const REPORT_LIST_MAX: usize = 90;

fn parse_day(s: &str) -> Result<NaiveDate, ApiError> {
    if s.len() != 10 {
        return Err(ApiError::bad("day: YYYY-MM-DD"));
    }
    NaiveDate::parse_from_str(s, "%Y-%m-%d").map_err(|_| ApiError::bad("day: YYYY-MM-DD"))
}

fn card_json(
    store: &store::Store,
    d: NaiveDate,
    saved: Option<store::ReportCardRow>,
) -> Result<Value, ApiError> {
    let from = store::stamp(calendar::ny_time(d, 4, 0));
    let next = d + Duration::days(1);
    let to = store::stamp(calendar::ny_time(next, 4, 0));
    let (trades, sum_usd, ids) = store.day_pnl_readonly(&from, &to)?;
    let day_s = d.to_string();
    let pnl_src = if ids.is_empty() {
        format!("table scanner_trades (read only), no rows on {day_s}")
    } else {
        format!("table scanner_trades (read only), rows {ids:?}")
    };
    let is_saved = saved.is_some();
    let r = saved.unwrap_or(store::ReportCardRow {
        day: day_s.clone(),
        process_goal: String::new(),
        grade_premarket: String::new(),
        grade_open: String::new(),
        grade_midday: String::new(),
        grade_afterhours: String::new(),
        grade_overnight: String::new(),
        notes: String::new(),
        updated_at: String::new(),
    });
    Ok(json!({
        "day": r.day,
        "saved": is_saved,
        "process_goal": r.process_goal,
        "grade_premarket": r.grade_premarket,
        "grade_open": r.grade_open,
        "grade_midday": r.grade_midday,
        "grade_afterhours": r.grade_afterhours,
        "grade_overnight": r.grade_overnight,
        "notes": r.notes,
        "updated_at": r.updated_at,
        "trades": trades,
        "pnl_usd": (trades > 0).then_some(sum_usd),
        "pnl_src": pnl_src,
        "src": if is_saved {
            format!("table scanner_report_cards, row day={day_s}")
        } else {
            format!("no row day={day_s} in table scanner_report_cards")
        },
    }))
}

#[derive(Deserialize)]
pub struct ReportQ {
    #[serde(default)]
    day: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
}

pub async fn get_report_card<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<ReportQ>,
) -> Answer {
    app.require(&headers)?;
    let today = calendar::scanner_day(app.host.now());
    let day = match &q.day {
        Some(s) => parse_day(s)?,
        None => today,
    };
    let store = app.store();
    let cur = store.report_card_get(&day.to_string())?;
    let card = card_json(store, day, cur)?;
    let saved_rows = store.report_card_list(q.limit.unwrap_or(14).clamp(1, REPORT_LIST_MAX))?;
    let mut rows = Vec::with_capacity(saved_rows.len());
    for r in saved_rows {
        if let Ok(d) = NaiveDate::parse_from_str(&r.day, "%Y-%m-%d") {
            rows.push(card_json(store, d, Some(r))?);
        }
    }
    Ok(Json(json!({
        "today": today.to_string(),
        "day": day.to_string(),
        "card": card,
        "rows": rows,
        "src": "table scanner_report_cards, table scanner_trades (read only)",
    })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveReportBody {
    day: String,
    #[serde(default)]
    process_goal: Option<String>,
    #[serde(default)]
    grade_premarket: Option<String>,
    #[serde(default)]
    grade_open: Option<String>,
    #[serde(default)]
    grade_midday: Option<String>,
    #[serde(default)]
    grade_afterhours: Option<String>,
    #[serde(default)]
    grade_overnight: Option<String>,
    #[serde(default)]
    notes: Option<String>,
}

pub async fn save_report_card<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<SaveReportBody>,
) -> Answer {
    app.require(&headers)?;
    let day = parse_day(&b.day)?;
    let inp = store::ReportCardInput {
        process_goal: b.process_goal.map(|s| news::clean_text(&s)),
        grade_premarket: b.grade_premarket,
        grade_open: b.grade_open,
        grade_midday: b.grade_midday,
        grade_afterhours: b.grade_afterhours,
        grade_overnight: b.grade_overnight,
        notes: b.notes,
    };
    let saved = app
        .store()
        .report_card_save(&day.to_string(), &inp, BY)
        .map_err(|e| ApiError::bad(e.to_string()))?;
    app.log("/api/report-card", peer, &format!("day {day}"));
    let card = card_json(app.store(), day, Some(saved))?;
    Ok(Json(json!({"saved": true, "card": card})))
}

fn clean_symbol(raw: &str) -> Result<String, ApiError> {
    let s = raw.trim().to_ascii_uppercase();
    if symbol_ok(&s) {
        Ok(s)
    } else {
        Err(ApiError::bad("not a symbol"))
    }
}

fn checklist_json(
    store: &store::Store,
    day: NaiveDate,
    sym: Option<&str>,
) -> Result<Value, ApiError> {
    let (items, custom) = store.checklist_items()?;
    let day_s = day.to_string();
    let checked = match sym {
        Some(s) => store.checklist_ticks_get(&day_s, s)?,
        None => Vec::new(),
    };
    let rows: Vec<Value> = items
        .iter()
        .map(|label| {
            json!({
                "label": label,
                "checked": checked.contains(label),
            })
        })
        .collect();
    let checked_count = rows.iter().filter(|r| r["checked"] == true).count();
    Ok(json!({
        "day": day_s,
        "symbol": sym,
        "custom": custom,
        "raw_items": items,
        "items": rows,
        "checked_count": checked_count,
        "total_count": rows.len(),
        "src": match sym {
            Some(s) => format!(
                "table scanner_checklist_ticks (day={day_s}, symbol={s}) and table scanner_checklist_items"
            ),
            None => "table scanner_checklist_items".into(),
        },
    }))
}

#[derive(Deserialize)]
pub struct ChecklistQ {
    #[serde(default)]
    symbol: Option<String>,
    #[serde(default)]
    day: Option<String>,
}

pub async fn get_checklist<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<ChecklistQ>,
) -> Answer {
    app.require(&headers)?;
    let day = match &q.day {
        Some(d) => parse_day(d)?,
        None => calendar::scanner_day(app.host.now()),
    };
    let sym = match &q.symbol {
        Some(s) if !s.trim().is_empty() => Some(clean_symbol(s)?),
        _ => None,
    };
    Ok(Json(checklist_json(app.store(), day, sym.as_deref())?))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveChecklistTicksBody {
    symbol: String,
    #[serde(default)]
    day: Option<String>,
    checked: Vec<String>,
}

pub async fn save_checklist_ticks<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<SaveChecklistTicksBody>,
) -> Answer {
    app.require(&headers)?;
    let sym = clean_symbol(&b.symbol)?;
    let day = match &b.day {
        Some(d) => parse_day(d)?,
        None => calendar::scanner_day(app.host.now()),
    };
    let cleaned: Vec<String> = b.checked.iter().map(|s| news::clean_text(s)).collect();
    app.store()
        .checklist_ticks_set(&day.to_string(), &sym, &cleaned, BY)
        .map_err(|e| ApiError::bad(e.to_string()))?;
    app.log(
        "/api/scanner/checklist",
        peer,
        &format!("{sym} on {day}: {} checked", cleaned.len()),
    );
    let out = checklist_json(app.store(), day, Some(&sym))?;
    Ok(Json(json!({"saved": true, "checklist": out})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveChecklistItemsBody {
    #[serde(default)]
    items: Option<Vec<String>>,
    #[serde(default)]
    reset: bool,
}

pub async fn save_checklist_items<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<SaveChecklistItemsBody>,
) -> Answer {
    app.require(&headers)?;
    let items = if b.reset {
        let out = app.store().checklist_items_reset()?;
        app.log("/api/scanner/checklist/items", peer, "reset to defaults");
        out
    } else {
        let Some(raw) = b.items else {
            return Err(ApiError::bad("give items or reset"));
        };
        let cleaned: Vec<String> = raw.iter().map(|s| news::clean_text(s)).collect();
        let out = app
            .store()
            .checklist_items_set(&cleaned, BY)
            .map_err(|e| ApiError::bad(e.to_string()))?;
        app.log(
            "/api/scanner/checklist/items",
            peer,
            &format!("{} items saved", out.len()),
        );
        out
    };
    Ok(Json(json!({
        "saved": true,
        "custom": !b.reset,
        "items": items,
        "src": "table scanner_checklist_items",
    })))
}
