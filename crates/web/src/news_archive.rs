//! What someone looks up at MarketNewsAPI: its archive, back to 2000, and the tickers most written
//! about. The answers go to the screen alone. Kept as news, a story from years ago would set off
//! breaking news, the watches and In play.

use std::sync::Arc;

use alerts::Messenger;
use axum::Json;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use chrono::{DateTime, SecondsFormat, Utc};
use engine::OrderPort;
use news::marketnews::Found;
use serde::Deserialize;
use serde_json::{Value, json};

use super::newsfeed::{add_to_story, site_of};
use super::vendors::{ArchiveAsk, MARKETNEWS_WINDOWS, marketnews_archive_query};
use super::{Answer, ApiError, App, Inner};

/// How long a list of the most written about is shown before it is asked for again.
const TRENDING_KEEP: chrono::Duration = chrono::Duration::minutes(5);

#[derive(Default)]
pub(crate) struct Trending(std::sync::Mutex<Vec<(&'static str, DateTime<Utc>, Value)>>);

fn failed(e: &str) -> ApiError {
    ApiError::bad(if e.starts_with("HTTP 429") {
        "MarketNewsAPI's limit is reached for now".to_string()
    } else {
        format!("MarketNewsAPI did not answer ({e})")
    })
}

/// As the reader opens it: everything a search gives is all there is to show.
fn found_json(f: Found) -> Value {
    let mut extras = f.extras;
    let mut v = json!({
        "id": f.id,
        "headline": f.headline,
        "published_at": f.published_at.to_rfc3339_opts(SecondsFormat::Millis, true),
        "from": extras.publisher.take(),
        "symbols": f.symbols,
        "site": f.link.as_deref().and_then(site_of),
        "link": f.link,
    });
    add_to_story(&mut v, extras);
    v
}

/// What a search found, in fewer words: AskJ reads it, nothing opens from it.
pub fn for_askj(found: &Value, most: usize) -> Value {
    let all = found["items"].as_array().map_or(&[][..], Vec::as_slice);
    let items: Vec<Value> = (all.iter().take(most))
        .map(|i| {
            json!({
                "time": i["published_at"],
                "headline": i["headline"],
                "publisher": i["from"],
                "symbols": i["symbols"],
                "link": i["link"],
                "summary": i["summary"]["text"],
                "tone": i["tone"]["headline"],
            })
        })
        .collect();
    json!({
        "more": all.len() > most || !found["next"].is_null(),
        "items": items,
        "src": "MarketNewsAPI's archive, read now",
    })
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    async fn marketnews_read<A>(&self, ask: A) -> Result<Value, ApiError>
    where
        A: FnOnce() -> Result<Vec<u8>, String> + Send + 'static,
    {
        let read = tokio::task::spawn_blocking(ask)
            .await
            .unwrap_or_else(|_| Err("the read did not finish".into()));
        self.marketnews_called(read.is_err());
        let bytes = read.map_err(|e| failed(&e))?;
        serde_json::from_slice(&bytes).map_err(|_| failed("not JSON"))
    }

    pub async fn archive_with<A>(&self, ask: A) -> Result<Value, ApiError>
    where
        A: FnOnce() -> Result<Vec<u8>, String> + Send + 'static,
    {
        let v = self.marketnews_read(ask).await?;
        let (items, next) =
            news::marketnews::found(&v).ok_or_else(|| failed("not a page of articles"))?;
        let items: Vec<Value> = items.into_iter().map(found_json).collect();
        Ok(json!({ "items": items, "next": next }))
    }

    /// A list read less than five minutes ago is given again: opening the page costs a request.
    pub async fn trending_with<A>(&self, window: &str, ask: A) -> Result<Value, ApiError>
    where
        A: FnOnce(&'static str) -> Result<Vec<u8>, String> + Send + 'static,
    {
        let Some(window) = MARKETNEWS_WINDOWS.into_iter().find(|w| *w == window) else {
            return Err(ApiError::bad("window: 1h, 24h or 7d"));
        };
        let now = self.host.now();
        let kept = || {
            self.news_live
                .trending
                .0
                .lock()
                .unwrap_or_else(|e| e.into_inner())
        };
        let known = kept()
            .iter()
            .find(|k| k.0 == window && now - k.1 < TRENDING_KEEP)
            .cloned();
        if let Some((_, _, v)) = known {
            return Ok(v);
        }
        let v = self.marketnews_read(move || ask(window)).await?;
        let most = news::marketnews::trending(&v).ok_or_else(|| failed("not a list of tickers"))?;
        let items: Vec<Value> = most
            .into_iter()
            .map(|(symbol, articles)| json!({ "symbol": symbol, "articles": articles }))
            .collect();
        let at = now.to_rfc3339_opts(SecondsFormat::Millis, true);
        let v = json!({ "window": window, "at": at, "items": items });
        let mut kept = kept();
        kept.retain(|k| k.0 != window);
        kept.push((window, now, v.clone()));
        Ok(v)
    }
}

pub async fn archive<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<ArchiveAsk>,
) -> Answer {
    app.require(&headers)?;
    marketnews_archive_query(&q).map_err(ApiError::bad)?;
    let m = app.marketnews_asked().map_err(ApiError::bad)?;
    app.archive_with(move || m.archive(&q)).await.map(Json)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrendingQ {
    window: String,
}

pub async fn trending<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<TrendingQ>,
) -> Answer {
    app.require(&headers)?;
    let m = app.marketnews_asked().map_err(ApiError::bad)?;
    let app = Arc::clone(&app);
    app.trending_with(&q.window, move |w| m.trending(w))
        .await
        .map(Json)
}
