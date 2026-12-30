use alerts::Messenger;
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use engine::OrderPort;
use serde::Deserialize;
use serde_json::{Value, json};
use store::NewDevPin;

use crate::{Answer, ApiError, App};

const MAX_NOTE_CHARS: usize = 2_000;
const MAX_FIELD_CHARS: usize = 512;
const MAX_CONTEXT_BYTES: usize = 32_768;

#[derive(Deserialize)]
pub struct ListParams {
    pub all: Option<bool>,
    pub limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreatePin {
    pub kind: Option<String>,
    pub note: String,
    pub page: String,
    pub symbol: Option<String>,
    pub element_label: String,
    pub selector: String,
    pub rect: Option<Value>,
    pub context: Option<Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResolvePin {
    pub resolved: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EmptyBody {}

fn parse_body<T: for<'de> Deserialize<'de>>(raw: Value) -> Result<T, ApiError> {
    serde_json::from_value(raw)
        .map_err(|e| ApiError::new(StatusCode::BAD_REQUEST, format!("invalid request: {e}")))
}

fn trim_chars(s: &str, max: usize) -> String {
    s.trim().chars().take(max).collect()
}

pub async fn list<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<ListParams>,
) -> Answer {
    app.require(&headers)?;
    let include_resolved = q.all.unwrap_or(false);
    let limit = q.limit.unwrap_or(50).clamp(1, 200);
    let pins = app
        .store()
        .dev_pins_list(include_resolved, limit)
        .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(json!({ "pins": pins })))
}

pub async fn create<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Json(raw): Json<Value>,
) -> Answer {
    app.require(&headers)?;
    let body: CreatePin = parse_body(raw)?;
    let note = trim_chars(&body.note, MAX_NOTE_CHARS);
    if note.is_empty() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "Write a short note before saving the pin.",
        ));
    }
    let context = body.context.unwrap_or_else(|| json!({}));
    if serde_json::to_string(&context).is_ok_and(|s| s.len() > MAX_CONTEXT_BYTES) {
        return Err(ApiError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "Captured pin details are too large.",
        ));
    }
    let symbol = body
        .symbol
        .as_deref()
        .map(|s| s.trim().to_ascii_uppercase())
        .filter(|s| !s.is_empty() && s.len() <= 16);
    let pin = app
        .store()
        .dev_pin_add(&NewDevPin {
            kind: body.kind.unwrap_or_else(|| "bug".into()),
            note,
            page: trim_chars(&body.page, MAX_FIELD_CHARS),
            symbol,
            element_label: trim_chars(&body.element_label, MAX_FIELD_CHARS),
            selector: trim_chars(&body.selector, MAX_FIELD_CHARS),
            rect: body.rect.unwrap_or_else(|| json!({})),
            context,
        })
        .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(json!({ "pin": pin })))
}

pub async fn resolve<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(raw): Json<Value>,
) -> Answer {
    app.require(&headers)?;
    let body: ResolvePin = parse_body(raw)?;
    let resolved = body.resolved.unwrap_or(true);
    let ok = app
        .store()
        .dev_pin_resolve(id, resolved)
        .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    if !ok {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "Pin not found."));
    }
    Ok(Json(json!({ "ok": true, "id": id, "resolved": resolved })))
}

pub async fn remove<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(raw): Json<Value>,
) -> Answer {
    app.require(&headers)?;
    let _: EmptyBody = parse_body(raw)?;
    let ok = app
        .store()
        .dev_pin_delete(id)
        .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    if !ok {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "Pin not found."));
    }
    Ok(Json(json!({ "ok": true, "id": id })))
}
