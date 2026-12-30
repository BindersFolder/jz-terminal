//! What the web tests share: a broker port that takes no orders, a made-up project folder, the
//! server over the two, and a request to it as the screen sends one.

use std::net::SocketAddr;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use alerts::FakeMessenger;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, Request, StatusCode};
use broker::{
    BrokerError, BrokerExecution, BrokerPosition, BrokerResult, Change, OpenOrder, OrderSpec,
    Placed, Preview, Quote, ScanAsk, ScanRow,
};
use engine::{Clock, Engine, OrderPort};
use serde_json::Value;
use station_core::{Bar, Settings};
use store::Store;
use tower::ServiceExt;

pub const PASSWORD: &str = "a long secret phrase 7";

/// A port that takes no orders: each try is counted and refused. Its quote is the one a test
/// gives it, else an error.
#[derive(Default)]
pub struct Port {
    pub order_calls: AtomicUsize,
    pub quote: Mutex<Option<Quote>>,
}

impl Port {
    fn refuse<T>(&self) -> BrokerResult<T> {
        self.order_calls.fetch_add(1, Ordering::SeqCst);
        Err(BrokerError::Broker("no orders here".into()))
    }
}

impl OrderPort for Port {
    async fn account(&self) -> BrokerResult<String> {
        Ok("DU1234520".into())
    }
    async fn preview_order(&self, _s: &OrderSpec) -> BrokerResult<Preview> {
        self.refuse()
    }
    async fn place_order(&self, _s: &OrderSpec) -> BrokerResult<Placed> {
        self.refuse()
    }
    async fn cancel_order(&self, _id: i32) -> BrokerResult<String> {
        self.refuse()
    }
    async fn modify_order(&self, _c: &Change) -> BrokerResult<Placed> {
        self.refuse()
    }
    async fn open_orders(&self) -> BrokerResult<Vec<OpenOrder>> {
        Ok(vec![])
    }
    async fn completed_orders(&self) -> BrokerResult<Vec<OpenOrder>> {
        Ok(vec![])
    }
    async fn executions(&self) -> BrokerResult<Vec<BrokerExecution>> {
        Ok(vec![])
    }
    async fn positions(&self) -> BrokerResult<Vec<BrokerPosition>> {
        Ok(vec![])
    }
    async fn daily_bars(&self, _s: &str, _d: u32) -> BrokerResult<Vec<Bar>> {
        Ok(vec![])
    }
    async fn adjusted_daily_bars(
        &self,
        _s: &str,
        _span: broker::BarSpan,
    ) -> BrokerResult<Vec<Bar>> {
        Ok(vec![])
    }
    async fn scan(&self, _a: ScanAsk) -> BrokerResult<Vec<ScanRow>> {
        let row = |rank: i32, symbol: &str| ScanRow {
            rank,
            symbol: symbol.into(),
            sec_type: "STK".into(),
            exchange: "NASDAQ".into(),
            name: format!("{symbol} INC"),
        };
        Ok(vec![row(0, "GLDM"), row(1, "NVDA")])
    }
    async fn quote(&self, _symbol: &str) -> BrokerResult<Quote> {
        let quote = self.quote.lock().unwrap().clone();
        quote.ok_or_else(|| BrokerError::Broker("no quote".into()))
    }
}

/// The server over a port of type `P`, and its engine.
pub type App<P = Port> = web::App<Arc<P>, Arc<FakeMessenger>>;
pub type PortEngine<P = Port> = Engine<Arc<P>, Arc<FakeMessenger>>;

/// The repo's own settings in `dir`, nothing kept out of trading.
pub fn project(dir: &Path) {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    std::fs::create_dir_all(dir.join("config")).unwrap();
    for f in ["system.yaml", "research.yaml", "tested.yaml"] {
        std::fs::copy(repo.join("config").join(f), dir.join("config").join(f)).unwrap();
    }
    std::fs::write(dir.join("config/exclusions.yaml"), "items: []\n").unwrap();
}

/// The server over the project folder `dir`.
pub fn app<P: OrderPort + 'static>(
    dir: &Path,
    store: &Arc<Store>,
    port: &Arc<P>,
    msgs: &Arc<FakeMessenger>,
    clock: Clock,
) -> App<P> {
    app_tuned(dir, store, port, msgs, clock, |_| {})
}

/// The same, its engine as `tune` leaves it.
pub fn app_tuned<P: OrderPort + 'static>(
    dir: &Path,
    store: &Arc<Store>,
    port: &Arc<P>,
    msgs: &Arc<FakeMessenger>,
    clock: Clock,
    tune: impl FnOnce(&mut PortEngine<P>),
) -> App<P> {
    let settings = Settings::load(dir).unwrap();
    let mut engine = Engine::new(
        &settings,
        &settings.live_switch(),
        store.clone(),
        port.clone(),
        msgs.clone(),
        clock.clone(),
    )
    .unwrap();
    tune(&mut engine);
    let strategies = host::bot1_strategies(&settings).unwrap();
    let h = host::Host::new(settings, Arc::new(engine), strategies, msgs.clone(), clock).unwrap();
    let me = h.engine.claim("me").unwrap();
    web::app(Arc::new(h), me, "https://terminal.example.ts.net").unwrap()
}

/// An engine that waits for nothing: an order is confirmed, or counted as gone, at once.
pub fn at_once<P: OrderPort>(engine: &mut PortEngine<P>) {
    engine.confirm_after = std::time::Duration::ZERO;
    engine.gone_after = chrono::Duration::zero();
}

pub fn local() -> SocketAddr {
    "127.0.0.1:50000".parse().unwrap()
}

/// A request from this machine as the screen sends it.
pub fn request(
    method: &str,
    path: &str,
    body: Option<Value>,
    cookie: Option<String>,
) -> Request<Body> {
    let mut b = Request::builder().method(method).uri(path);
    if let Some(c) = cookie {
        b = b.header("cookie", c);
    }
    if method == "POST" {
        b = b
            .header("x-station", "1")
            .header("content-type", "application/json");
    }
    let text = body.map(|v| v.to_string()).unwrap_or_default();
    let mut req = b.body(Body::from(text)).unwrap();
    req.extensions_mut().insert(ConnectInfo(local()));
    req
}

pub struct Got {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub text: String,
}

impl Got {
    /// The answer's JSON; null when it is none.
    pub fn json(&self) -> Value {
        serde_json::from_str(&self.text).unwrap_or(Value::Null)
    }

    /// The answer's JSON; its words when it is none.
    pub fn json_or_words(&self) -> Value {
        serde_json::from_str(&self.text).unwrap_or(Value::String(self.text.clone()))
    }
}

/// What the server answers. A login's cookie is kept in `cookie`.
pub async fn answer<P: OrderPort + 'static>(
    app: &App<P>,
    req: Request<Body>,
    cookie: &Mutex<Option<String>>,
) -> Got {
    let res = web::router(app.clone()).oneshot(req).await.unwrap();
    let (status, headers) = (res.status(), res.headers().clone());
    if let Some(sc) = headers.get("set-cookie") {
        let c = sc.to_str().unwrap().split(';').next().unwrap().to_string();
        *cookie.lock().unwrap() = Some(c);
    }
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 24)
        .await
        .unwrap();
    Got {
        status,
        headers,
        text: String::from_utf8_lossy(&bytes).into(),
    }
}
