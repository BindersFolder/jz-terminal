use std::net::SocketAddr;

use axum::Json;
use axum::extract::{ConnectInfo, Path, Query, State};
use axum::http::HeaderMap;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Answer, ApiError, App, chart_symbol_ok};
use alerts::Messenger;
use engine::OrderPort;

pub const CAP: usize = 100;
pub const TEXT_MAX: usize = 200;
pub const TIMEFRAMES: &[&str] = &["1D", "INTRA"];
pub const AUTHORS: &[&str] = &["jeszie", "claude", "scan", "bot"];
const SCREEN_AUTHOR: &str = "jeszie";

#[derive(Debug, Clone, Deserialize, serde::Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Point {
    pub time: String,
    pub price: f64,
}

pub fn points_for(kind: &str) -> Option<usize> {
    match kind {
        "level" | "note" => Some(1),
        "trendline" | "box" => Some(2),
        _ => None,
    }
}

pub fn problems(kind: &str, points: &[Point], text: &str) -> Vec<String> {
    problems_for("1D", kind, points, text)
}

pub fn problems_for(timeframe: &str, kind: &str, points: &[Point], text: &str) -> Vec<String> {
    let mut out = vec![];
    match points_for(kind) {
        None => out.push(format!(
            "\"{}\" is not a drawing: level, trendline, box or note",
            kind.chars().take(20).collect::<String>()
        )),
        Some(n) if points.len() != n => {
            out.push(format!("a {kind} has {n} point(s), not {}", points.len()))
        }
        _ => {}
    }
    let valid_dates = chrono::NaiveDate::from_ymd_opt(1990, 1, 1).expect("date")
        ..=chrono::Utc::now().date_naive() + chrono::Duration::days(366);
    for (i, p) in points.iter().enumerate() {
        if timeframe == "INTRA" {
            const FORMAT: &str = "%Y-%m-%dT%H:%M";
            if p.time.len() != 16
                || !chrono::NaiveDateTime::parse_from_str(&p.time, FORMAT).is_ok_and(|dt| {
                    dt.format(FORMAT).to_string() == p.time && valid_dates.contains(&dt.date())
                })
            {
                out.push(format!(
                    "point {}: a time YYYY-MM-DDTHH:MM from 1990 to a year ahead",
                    i + 1
                ));
            }
        } else if p.time.len() != 10
            || !chrono::NaiveDate::parse_from_str(&p.time, "%Y-%m-%d").is_ok_and(|d| {
                d.format("%Y-%m-%d").to_string() == p.time && valid_dates.contains(&d)
            })
        {
            out.push(format!(
                "point {}: a date YYYY-MM-DD from 1990 to a year ahead",
                i + 1
            ));
        }
        if !(p.price.is_finite() && p.price > 0.0 && p.price < 10_000_000.0) {
            out.push(format!(
                "point {}: a price above $0 and under $10,000,000",
                i + 1
            ));
        }
    }
    if text.chars().count() > TEXT_MAX {
        out.push(format!("the text is at most {TEXT_MAX} characters"));
    }
    let invisible =
        |c: char| matches!(c as u32, 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x2069 | 0xFEFF);
    if text.chars().any(|c| c.is_control() || invisible(c)) {
        out.push("the text is one line, with no control characters".into());
    }
    if kind == "note" && text.trim().is_empty() {
        out.push("a note needs its text".into());
    }
    out
}

pub fn to_json(d: &store::DrawingRow) -> Value {
    let points: Value = serde_json::from_str(&d.points).unwrap_or(Value::Array(vec![]));
    json!({
        "id": d.id, "symbol": d.symbol, "timeframe": d.timeframe, "kind": d.kind,
        "points": points, "text": d.text, "author": d.author,
        "hidden": d.hidden,
        "created_at": d.created_at, "updated_at": d.updated_at,
        "watch_id": d.watch_id,
        "watch": "coming",
        "src": format!("table drawings, row id={}", d.id),
    })
}

fn symbol_of(s: &str) -> Result<String, ApiError> {
    let s = s.trim().to_ascii_uppercase();
    if chart_symbol_ok(&s) {
        Ok(s)
    } else {
        Err(ApiError::bad("not a symbol"))
    }
}

fn timeframe_of(t: &str) -> Result<&'static str, ApiError> {
    TIMEFRAMES
        .iter()
        .find(|x| **x == t)
        .copied()
        .ok_or_else(|| ApiError::bad("the timeframe is 1D (daily) or INTRA (intraday)"))
}

#[derive(Deserialize)]
pub struct ListQ {
    symbol: String,
    #[serde(default)]
    timeframe: Option<String>,
}

pub async fn list<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<ListQ>,
) -> Answer {
    app.require(&headers)?;
    let sym = symbol_of(&q.symbol)?;
    let tf = timeframe_of(q.timeframe.as_deref().unwrap_or("1D"))?;
    let all = app.store().drawings(&sym, None)?;
    let total = all.len();
    let rows = all.iter().filter(|d| {
        d.timeframe == tf || (tf == "INTRA" && d.timeframe == "1D" && d.kind == "level")
    });
    Ok(Json(json!({
        "symbol": sym, "timeframe": tf, "cap": CAP, "total": total,
        "drawings": rows.map(to_json).collect::<Vec<_>>(),
        "overlays": app.overlays(&sym)?,
        "src": format!("table drawings, rows symbol={sym} timeframe={tf}"),
    })))
}

#[derive(Deserialize)]
pub struct PlainQ {
    symbol: String,
}

pub async fn plain<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<PlainQ>,
) -> Answer {
    app.require(&headers)?;
    let sym = symbol_of(&q.symbol)?;
    let rows = app.store().drawings(&sym, None)?;
    Ok(Json(json!({
        "symbol": sym,
        "drawings": rows.iter().map(|d| {
            let points: Vec<Point> = serde_json::from_str(&d.points).unwrap_or_default();
            json!({
                "id": d.id, "timeframe": d.timeframe, "kind": d.kind, "author": d.author,
                "prices": points.iter().map(|p| p.price).collect::<Vec<_>>(),
                "points": points, "text": d.text, "watch_id": d.watch_id,
                "created_at": d.created_at, "updated_at": d.updated_at,
            })
        }).collect::<Vec<_>>(),
        "src": format!("table drawings, rows symbol={sym} (not deleted)"),
    })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewBody {
    symbol: String,
    timeframe: String,
    kind: String,
    points: Vec<Point>,
    #[serde(default)]
    text: String,
}

pub async fn create<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Result<Json<NewBody>, axum::extract::rejection::JsonRejection>,
) -> Answer {
    app.require(&headers)?;
    let Json(b) = body.map_err(|e| ApiError::bad(format!("not a drawing: {}", e.body_text())))?;
    let sym = symbol_of(&b.symbol)?;
    let tf = timeframe_of(&b.timeframe)?;
    let text = b.text.trim().to_string();
    let p = problems_for(tf, &b.kind, &b.points, &text);
    if !p.is_empty() {
        return Err(ApiError::bad(p.join("; ")));
    }
    let points = serde_json::to_string(&b.points).map_err(anyhow::Error::from)?;
    let row = app
        .store()
        .add_drawing(&sym, tf, &b.kind, &points, &text, SCREEN_AUTHOR, CAP)
        .map_err(|e| {
            eprintln!("screen: refused: {e:#}");
            ApiError::bad(e.to_string())
        })?;
    app.log(
        "/api/drawings",
        peer,
        &format!("drew {} {} on {sym}", row.kind, row.id),
    );
    Ok(Json(json!({"drawing": to_json(&row)})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EditBody {
    points: Vec<Point>,
    #[serde(default)]
    text: String,
}

pub async fn edit<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    body: Result<Json<EditBody>, axum::extract::rejection::JsonRejection>,
) -> Answer {
    app.require(&headers)?;
    let Json(b) =
        body.map_err(|e| ApiError::bad(format!("not a drawing change: {}", e.body_text())))?;
    let Some(d) = app.store().drawing(id)? else {
        return Err(ApiError::bad(format!("no drawing {id}")));
    };
    let text = b.text.trim().to_string();
    let p = problems_for(&d.timeframe, &d.kind, &b.points, &text);
    if !p.is_empty() {
        return Err(ApiError::bad(p.join("; ")));
    }
    let points = serde_json::to_string(&b.points).map_err(anyhow::Error::from)?;
    let row = app
        .store()
        .edit_drawing(id, &points, &text, SCREEN_AUTHOR)
        .map_err(|e| {
            eprintln!("screen: refused: {e:#}");
            ApiError::bad(e.to_string())
        })?;
    app.log(
        "/api/drawings/{id}",
        peer,
        &format!("moved or edited drawing {id}"),
    );
    Ok(Json(json!({"drawing": to_json(&row)})))
}

pub async fn delete<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Answer {
    app.require(&headers)?;
    app.store().delete_drawing(id, SCREEN_AUTHOR).map_err(|e| {
        eprintln!("screen: refused: {e:#}");
        ApiError::bad(e.to_string())
    })?;
    app.log(
        "/api/drawings/{id}/delete",
        peer,
        &format!("deleted drawing {id}"),
    );
    Ok(Json(json!({"deleted": true, "id": id})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HideBody {
    hidden: bool,
}

pub async fn hide<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(b): Json<HideBody>,
) -> Answer {
    app.require(&headers)?;
    let row = app
        .store()
        .set_drawing_hidden(id, b.hidden, SCREEN_AUTHOR)
        .map_err(|e| {
            eprintln!("screen: refused: {e:#}");
            ApiError::bad(e.to_string())
        })?;
    app.log(
        "/api/drawings/{id}/hide",
        peer,
        &format!("{} drawing {id}", if b.hidden { "hid" } else { "showed" }),
    );
    Ok(Json(json!({"drawing": to_json(&row)})))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pt(t: &str, p: f64) -> Point {
        Point {
            time: t.into(),
            price: p,
        }
    }

    #[test]
    fn invisible_formatting_characters_are_refused() {
        let p = [pt("2026-11-27", 72.0)];
        assert!(problems("note", &p, "support").is_empty());
        for bad in ["sell\u{202E}yub", "a\u{200B}b", "x\u{2066}y", "\u{FEFF}z"] {
            assert!(!problems("note", &p, bad).is_empty(), "{bad:?}");
        }
    }

    #[test]
    fn each_kind_has_its_points_and_text_is_bounded() {
        assert!(problems("level", &[pt("2026-11-27", 72.16)], "").is_empty());
        assert!(
            problems(
                "trendline",
                &[pt("2026-11-02", 70.0), pt("2026-11-27", 72.0)],
                ""
            )
            .is_empty()
        );
        assert!(!problems("trendline", &[pt("2026-11-02", 70.0)], "").is_empty());
        assert!(!problems("note", &[pt("2026-11-27", 70.0)], " ").is_empty());
        assert!(!problems("arrow", &[pt("2026-11-27", 70.0)], "").is_empty());
        assert!(!problems("level", &[pt("2026-13-27", 70.0)], "").is_empty());
        assert!(!problems("level", &[pt("27/11/2026", 70.0)], "").is_empty());
        assert!(!problems("level", &[pt("2026-11-27", -1.0)], "").is_empty());
        assert!(!problems("level", &[pt("2026-11-27", f64::NAN)], "").is_empty());
        assert!(!problems("level", &[pt("2026-11-27", 1.0)], &"x".repeat(201)).is_empty());
        assert!(problems("level", &[pt("2026-11-27", 1.0)], &"é".repeat(200)).is_empty());
        assert!(!problems("level", &[pt("2026-11-27", 1.0)], "a\nb").is_empty());
    }
}
