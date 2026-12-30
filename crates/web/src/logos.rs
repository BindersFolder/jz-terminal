//! The company's picture beside its ticker in the news ticker: Finnhub's, asked for once and kept
//! in data/logos. An empty file there means Finnhub has none.

use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use alerts::Messenger;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use engine::OrderPort;
use serde::Deserialize;

use super::newsfeed::FINNHUB_VENDOR;
use super::{ApiError, App, Inner};

/// Two requests a logo at most: the news rounds need most of the 60 a minute the key allows.
const GAP: Duration = Duration::from_secs(3);
/// After a failed one, none is asked for this long.
const REST: chrono::Duration = chrono::Duration::minutes(10);
/// When Finnhub is asked again for one it did not have.
const NONE_FOR: Duration = Duration::from_secs(30 * 24 * 3600);
const WANTED_MOST: usize = 200;

#[derive(Default)]
struct Line {
    wanted: Vec<String>,
    /// One asks, for all windows.
    asking: bool,
    rest_until: Option<chrono::DateTime<chrono::Utc>>,
}

#[derive(Default)]
pub(crate) struct Logos(std::sync::Mutex<Line>);

impl Logos {
    fn line(&self) -> std::sync::MutexGuard<'_, Line> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// The kind of picture, by its first bytes. No other kind is kept.
pub fn picture_kind(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else {
        None
    }
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    /// `symbol` is letters and a dot, by `news::finnhub::covers`.
    fn logo_file(&self, symbol: &str) -> PathBuf {
        self.root.join("data").join("logos").join(symbol)
    }

    /// None: not known yet. Empty: there is none.
    fn logo_kept(&self, symbol: &str) -> Option<Vec<u8>> {
        let file = self.logo_file(symbol);
        let bytes = std::fs::read(&file).ok()?;
        if bytes.is_empty() {
            let at = std::fs::metadata(&file).and_then(|m| m.modified()).ok()?;
            let old = SystemTime::now().duration_since(at).unwrap_or_default();
            return (old < NONE_FOR).then_some(bytes);
        }
        Some(bytes)
    }

    fn keep_logo(&self, symbol: &str, bytes: &[u8]) -> std::io::Result<()> {
        let file = self.logo_file(symbol);
        std::fs::create_dir_all(file.parent().expect("a folder"))?;
        let half = file.with_file_name(format!("{symbol}.part"));
        std::fs::write(&half, bytes)?;
        std::fs::rename(half, file)
    }

    /// Puts a logo in line. True: nobody is asking yet, so the caller has to.
    pub fn want_logo(&self, symbol: &str) -> bool {
        let mut line = self.news_live.logos.line();
        if line.rest_until.is_some_and(|t| self.host.now() < t) {
            return false;
        }
        if line.wanted.len() < WANTED_MOST && !line.wanted.iter().any(|s| s == symbol) {
            line.wanted.push(symbol.to_string());
        }
        !std::mem::replace(&mut line.asking, true)
    }

    /// Asks for those in line, one by one, until none is left or one fails.
    pub async fn logos_with<A>(&self, ask: A, gap: Duration)
    where
        A: Fn(&str) -> Result<Option<Vec<u8>>, String> + Send + Sync + 'static,
    {
        let ask = std::sync::Arc::new(ask);
        loop {
            let symbol = {
                let mut line = self.news_live.logos.line();
                if line.wanted.is_empty() {
                    line.asking = false;
                    return;
                }
                line.wanted.remove(0)
            };
            let (a, s) = (ask.clone(), symbol.clone());
            let got = tokio::task::spawn_blocking(move || a(&s))
                .await
                .unwrap_or_else(|_| Err("the read did not finish".into()));
            self.count_call(FINNHUB_VENDOR, got.is_ok());
            let kept = got.and_then(|b| {
                let b = b.filter(|b| picture_kind(b).is_some()).unwrap_or_default();
                self.keep_logo(&symbol, &b).map_err(|e| e.to_string())
            });
            if kept.is_err() {
                let mut line = self.news_live.logos.line();
                *line = Line {
                    rest_until: Some(self.host.now() + REST),
                    ..Default::default()
                };
                return;
            }
            tokio::time::sleep(gap).await;
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LogoQ {
    symbol: String,
}

/// The picture, or no content: for a day where Finnhub has none, for now where it is not known yet.
pub async fn logo<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<LogoQ>,
) -> Result<Response, ApiError> {
    app.require(&headers)?;
    let none = |keep: &'static str| {
        (StatusCode::NO_CONTENT, [(header::CACHE_CONTROL, keep)]).into_response()
    };
    const DAY: &str = "private, max-age=86400";
    if !news::finnhub::covers(&q.symbol) {
        return Ok(none(DAY));
    }
    if let Some(bytes) = app.logo_kept(&q.symbol) {
        let Some(kind) = picture_kind(&bytes) else {
            return Ok(none(DAY));
        };
        let said = [
            (header::CONTENT_TYPE, kind),
            (header::CACHE_CONTROL, "private, max-age=604800"),
        ];
        return Ok((said, bytes).into_response());
    }
    let key = || {
        let env = station_core::Env::load(&app.root).ok()?;
        super::vendors::Finnhub::from_env(&env)
    };
    if app.switched_on(news::finnhub::SOURCE)
        && let Some(f) = key()
        && app.want_logo(&q.symbol)
    {
        let app = app.clone();
        tokio::spawn(async move { app.logos_with(move |s| f.logo(s), GAP).await });
    }
    Ok(none("no-store"))
}
