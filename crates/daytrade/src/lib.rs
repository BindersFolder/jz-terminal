//! The day-trade screen's server side: its Setup switch and the gate its page reads.
//! Orders never pass here: the page's tiles use each broker ticket's own routes.

use std::net::SocketAddr;
use std::sync::Arc;

use axum::extract::rejection::JsonRejection;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};

/// The switch's row: key `daytrade.on` in the store's `scanner_settings`.
pub const KEY: &str = "daytrade.on";
pub const SWITCH: &str = "/api/setup/daytrade";
pub const GATE: &str = "/api/daytrade";
pub const ROUTES: &[&str] = &[SWITCH, GATE];
const SRC: &str = "table scanner_settings, row key=daytrade.on (no row is off)";

pub trait Host: Send + Sync + 'static {
    fn signed_in(&self, headers: &HeaderMap) -> bool;
    fn store(&self) -> &store::Store;
    fn said(&self, path: &str, peer: SocketAddr, words: &str);
}

pub type Shared = Arc<dyn Host>;

pub fn on(store: &store::Store) -> bool {
    matches!(store.scanner_setting(KEY), Ok(Some(v)) if v == "true")
}

pub fn routes<S: Clone + Send + Sync + 'static>(host: Shared) -> Router<S> {
    Router::new()
        .route(SWITCH, get(get_switch).post(set_switch))
        .route(GATE, get(gate))
        .with_state(host)
}

fn said(code: StatusCode, words: &str) -> Response {
    (code, Json(json!({ "error": words }))).into_response()
}

fn not_signed_in(host: &Shared, headers: &HeaderMap) -> Option<Response> {
    (!host.signed_in(headers)).then(|| said(StatusCode::UNAUTHORIZED, "log in first"))
}

fn state(on: bool) -> Json<Value> {
    Json(json!({ "on": on, "src": SRC }))
}

async fn get_switch(State(host): State<Shared>, headers: HeaderMap) -> Response {
    if let Some(r) = not_signed_in(&host, &headers) {
        return r;
    }
    state(on(host.store())).into_response()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SwitchBody {
    on: bool,
}

async fn set_switch(
    State(host): State<Shared>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Result<Json<SwitchBody>, JsonRejection>,
) -> Response {
    if let Some(r) = not_signed_in(&host, &headers) {
        return r;
    }
    let Ok(Json(b)) = b else {
        return said(
            StatusCode::UNPROCESSABLE_ENTITY,
            "send {\"on\": true} or {\"on\": false}",
        );
    };
    let value = if b.on { "true" } else { "false" };
    if let Err(e) = host
        .store()
        .set_scanner_setting(KEY, value, "Jeszie (screen)")
    {
        return said(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("the switch could not be saved: {e}"),
        );
    }
    host.said(
        SWITCH,
        peer,
        if b.on {
            "day-trade screen on"
        } else {
            "day-trade screen off"
        },
    );
    state(on(host.store())).into_response()
}

async fn gate(State(host): State<Shared>, headers: HeaderMap) -> Response {
    if !on(host.store()) {
        return said(StatusCode::NOT_FOUND, "no such endpoint");
    }
    if let Some(r) = not_signed_in(&host, &headers) {
        return r;
    }
    state(true).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::extract::connect_info::MockConnectInfo;
    use axum::http::{Method, Request};
    use std::sync::Mutex;
    use tower::ServiceExt;

    struct Fake {
        store: store::Store,
        signed: bool,
        lines: Mutex<Vec<String>>,
    }

    impl Host for Fake {
        fn signed_in(&self, _: &HeaderMap) -> bool {
            self.signed
        }
        fn store(&self) -> &store::Store {
            &self.store
        }
        fn said(&self, path: &str, _: SocketAddr, words: &str) {
            self.lines.lock().unwrap().push(format!("{path}: {words}"));
        }
    }

    fn app(signed: bool) -> (Arc<Fake>, Router) {
        let fake = Arc::new(Fake {
            store: store::Store::open_in_memory().unwrap(),
            signed,
            lines: Mutex::default(),
        });
        let r = routes::<()>(fake.clone())
            .layer(MockConnectInfo(SocketAddr::from(([127, 0, 0, 1], 9))));
        (fake, r)
    }

    async fn ask(
        r: &Router,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut q = Request::builder().method(method).uri(path);
        if body.is_some() {
            q = q.header("content-type", "application/json");
        }
        let q = q
            .body(body.map_or_else(Body::empty, |b| Body::from(b.to_string())))
            .unwrap();
        let res = r.clone().oneshot(q).await.unwrap();
        let code = res.status();
        let bytes = axum::body::to_bytes(res.into_body(), 1 << 16)
            .await
            .unwrap();
        (code, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    #[tokio::test]
    async fn off_after_install_its_gate_is_404_and_one_tap_turns_it_on_and_off() {
        let (fake, r) = app(true);
        let (code, v) = ask(&r, Method::GET, GATE, None).await;
        assert_eq!(code, StatusCode::NOT_FOUND);
        assert_eq!(v["error"], "no such endpoint");
        let (code, v) = ask(&r, Method::GET, SWITCH, None).await;
        assert_eq!(code, StatusCode::OK);
        assert_eq!(v["on"], false);

        let (code, v) = ask(&r, Method::POST, SWITCH, Some(json!({"on": true}))).await;
        assert_eq!(code, StatusCode::OK);
        assert_eq!(v["on"], true);
        assert_eq!(ask(&r, Method::GET, GATE, None).await.0, StatusCode::OK);

        let (code, v) = ask(&r, Method::POST, SWITCH, Some(json!({"on": false}))).await;
        assert_eq!(code, StatusCode::OK);
        assert_eq!(v["on"], false);
        assert_eq!(
            ask(&r, Method::GET, GATE, None).await.0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            fake.lines.lock().unwrap().as_slice(),
            [
                "/api/setup/daytrade: day-trade screen on",
                "/api/setup/daytrade: day-trade screen off"
            ]
        );
    }

    #[tokio::test]
    async fn the_switch_needs_the_signed_in_screen_and_a_plain_body() {
        let (fake, r) = app(false);
        assert_eq!(
            ask(&r, Method::GET, SWITCH, None).await.0,
            StatusCode::UNAUTHORIZED
        );
        let (code, _) = ask(&r, Method::POST, SWITCH, Some(json!({"on": true}))).await;
        assert_eq!(code, StatusCode::UNAUTHORIZED);
        assert!(!on(&fake.store));

        let (_, r) = app(true);
        let (code, _) = ask(
            &r,
            Method::POST,
            SWITCH,
            Some(json!({"on": true, "live": true})),
        )
        .await;
        assert_eq!(code, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(
            ask(&r, Method::GET, GATE, None).await.0,
            StatusCode::NOT_FOUND
        );
    }

    #[tokio::test]
    async fn on_the_gate_still_needs_the_signed_in_screen() {
        let (fake, r) = app(false);
        fake.store.set_scanner_setting(KEY, "true", "test").unwrap();
        assert_eq!(
            ask(&r, Method::GET, GATE, None).await.0,
            StatusCode::UNAUTHORIZED
        );
    }

    #[test]
    fn the_routes_are_these_and_no_other() {
        let text = include_str!("lib.rs").split("#[cfg(test)]").next().unwrap();
        let named: Vec<&str> = text
            .split(".route(")
            .skip(1)
            .map(|p| p.split([',', ')']).next().unwrap().trim())
            .collect();
        assert_eq!(named, ["SWITCH", "GATE"]);
        assert_eq!(ROUTES, ["/api/setup/daytrade", "/api/daytrade"]);
    }

    #[test]
    fn nothing_here_reaches_a_broker() {
        let text = include_str!("lib.rs").split("#[cfg(test)]").next().unwrap();
        let manifest = include_str!("../Cargo.toml");
        let deps: Vec<&str> = manifest
            .split("[dependencies]")
            .nth(1)
            .unwrap()
            .split("[dev-dependencies]")
            .next()
            .unwrap()
            .lines()
            .filter_map(|l| l.split('=').next().map(str::trim))
            .filter(|n| !n.is_empty())
            .collect();
        assert_eq!(deps, ["axum", "serde", "serde_json", "store"]);
        for word in ["preview(", "send(", "place(", "cancel("] {
            assert!(!text.contains(&format!("fn {word}")), "{word}");
        }
    }
}
