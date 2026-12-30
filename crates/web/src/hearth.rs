use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use engine::OrderPort;

use super::{Answer, App};
use alerts::Messenger;

pub async fn live_positions<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    Ok(Json(app.held_rows().hearth_json(app.host.now())))
}
