use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};

use alerts::FakeMessenger;
use axum::http::StatusCode;
use broker::{
    BrokerContract, BrokerExecution, BrokerPosition, BrokerResult, Change, ContractInfo,
    ExecutionWithContract, OpenOrder, OptionInfo, OptionOrderSpec, OrderSpec, Placed,
    PositionWithContract, Preview, Quote,
};
use chrono::NaiveDate;
use engine::{OrderPort, calendar};
use serde_json::{Value, json};
use store::Store;

#[allow(dead_code)]
#[path = "common/authenticator.rs"]
mod authenticator;
#[path = "common/world.rs"]
#[allow(dead_code)]
mod common;
#[path = "common/router.rs"]
#[allow(dead_code)]
mod router;
use authenticator::Authenticator;
use common::PASSWORD;

const CON: i32 = 756733123;

#[derive(Default)]
struct Port {
    positions: Mutex<Vec<PositionWithContract>>,
    open: Mutex<Vec<OpenOrder>>,
    placed: Mutex<Vec<OptionOrderSpec>>,
    stock_placed: Mutex<Vec<OrderSpec>>,
    previews: AtomicUsize,
    cancels: Mutex<Vec<i32>>,
    next: AtomicUsize,
    place_status: Mutex<Option<String>>,
    margin: Mutex<Option<f64>>,
    infos: Mutex<Option<Vec<OptionInfo>>>,
}

fn contract(under: &str) -> BrokerContract {
    BrokerContract {
        con_id: CON,
        sec_type: "OPT".into(),
        symbol: under.into(),
        currency: "USD".into(),
        expiry: "20261218".into(),
        strike: 600.0,
        right: "C".into(),
        multiplier: "100".into(),
        local_symbol: format!("{under:<6}261218C00600000"),
        trading_class: under.into(),
    }
}

fn stock(symbol: &str, sec_type: &str) -> ContractInfo {
    ContractInfo {
        symbol: symbol.into(),
        sec_type: sec_type.into(),
        stock_type: if sec_type == "STK" {
            "ETF".into()
        } else {
            String::new()
        },
        long_name: format!("{symbol} test fund"),
        primary_exchange: "ARCA".into(),
        currency: "USD".into(),
        category: String::new(),
        order_types: vec![],
    }
}

impl OrderPort for Port {
    async fn account(&self) -> BrokerResult<String> {
        Ok("DU0000001".into())
    }
    async fn details(&self, symbol: &str, _sec_type: &str) -> BrokerResult<Vec<ContractInfo>> {
        Ok(match symbol {
            "SPX" => vec![stock("SPX", "IND")],
            s => vec![stock(s, "STK")],
        })
    }
    async fn preview_order(&self, _spec: &OrderSpec) -> BrokerResult<Preview> {
        Ok(preview())
    }
    async fn place_order(&self, spec: &OrderSpec) -> BrokerResult<Placed> {
        self.stock_placed.lock().unwrap().push(spec.clone());
        Ok(Placed {
            order_id: 500,
            stop_order_id: None,
            status: "working".into(),
            detail: "Submitted".into(),
        })
    }
    async fn cancel_order(&self, order_id: i32) -> BrokerResult<String> {
        self.cancels.lock().unwrap().push(order_id);
        Ok("cancelled".into())
    }
    async fn modify_order(&self, _change: &Change) -> BrokerResult<Placed> {
        Err(broker::BrokerError::Broker("no change here".into()))
    }
    async fn open_orders(&self) -> BrokerResult<Vec<OpenOrder>> {
        Ok(self.open.lock().unwrap().clone())
    }
    async fn completed_orders(&self) -> BrokerResult<Vec<OpenOrder>> {
        Ok(vec![])
    }
    async fn executions(&self) -> BrokerResult<Vec<BrokerExecution>> {
        Ok(vec![])
    }
    async fn positions(&self) -> BrokerResult<Vec<BrokerPosition>> {
        Ok(self
            .positions
            .lock()
            .unwrap()
            .iter()
            .map(|p| p.position.clone())
            .collect())
    }
    async fn daily_bars(&self, _s: &str, _d: u32) -> BrokerResult<Vec<station_core::Bar>> {
        Ok(vec![])
    }
    async fn adjusted_daily_bars(
        &self,
        _s: &str,
        _span: broker::BarSpan,
    ) -> BrokerResult<Vec<station_core::Bar>> {
        Ok(vec![])
    }
    async fn executions_full(&self) -> BrokerResult<Vec<ExecutionWithContract>> {
        Ok(vec![])
    }
    async fn positions_full(&self) -> BrokerResult<Vec<PositionWithContract>> {
        Ok(self.positions.lock().unwrap().clone())
    }
    async fn option_details(
        &self,
        u: &str,
        _e: &str,
        _s: f64,
        _r: &str,
    ) -> BrokerResult<Vec<OptionInfo>> {
        Ok(self.infos.lock().unwrap().clone().unwrap_or_else(|| {
            vec![OptionInfo {
                contract: contract(u),
                min_tick: 0.01,
            }]
        }))
    }
    async fn option_quote(&self, _con_id: i32) -> BrokerResult<Quote> {
        Ok(Quote {
            last: None,
            bid: Some(3.0),
            ask: Some(3.2),
            close: None,
            last_time: None,
            data_type: None,
            notices: vec![],
        })
    }
    async fn preview_option_order(&self, _spec: &OptionOrderSpec) -> BrokerResult<Preview> {
        self.previews.fetch_add(1, SeqCst);
        Ok(Preview {
            initial_margin_change: Some(self.margin.lock().unwrap().unwrap_or(0.0)),
            ..preview()
        })
    }
    async fn place_option_order(&self, spec: &OptionOrderSpec) -> BrokerResult<Placed> {
        self.placed.lock().unwrap().push(spec.clone());
        let id = 900 + self.next.fetch_add(1, SeqCst) as i32;
        self.open.lock().unwrap().push(OpenOrder {
            order_id: id,
            parent_id: 0,
            order_ref: spec.order_ref.clone(),
            symbol: "SPY".into(),
            side: spec.side.as_str().into(),
            shares: spec.contracts as f64,
            order_type: "LMT".into(),
            status: "Submitted".into(),
            aux_price: None,
        });
        Ok(Placed {
            order_id: id,
            stop_order_id: None,
            status: self
                .place_status
                .lock()
                .unwrap()
                .clone()
                .unwrap_or_else(|| "working".into()),
            detail: "Submitted".into(),
        })
    }
    async fn cancel_option_order(&self, order_id: i32) -> BrokerResult<String> {
        self.cancels.lock().unwrap().push(order_id);
        Ok("cancel sent".into())
    }
}

fn preview() -> Preview {
    Preview {
        status: "PreSubmitted".into(),
        commission: Some(1.30),
        initial_margin_change: None,
        warning: String::new(),
        reject_reason: String::new(),
        notices: vec![],
    }
}

type TestApp = common::App<Port>;

struct World {
    _dir: tempfile::TempDir,
    app: TestApp,
    port: Arc<Port>,
    store: Arc<Store>,
    cookie: Mutex<Option<String>>,
}

fn world() -> World {
    let at = calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 2).unwrap(), 10, 0);
    let dir = tempfile::tempdir().unwrap();
    common::project(dir.path());
    std::fs::write(
        dir.path().join("config/exclusions.yaml"),
        "items:\n  - {name: \"Companies I keep out\", tickers: [MSFT], \"on\": true}\n",
    )
    .unwrap();
    let store = Arc::new(Store::open_in_memory().unwrap());
    let msgs = Arc::new(FakeMessenger::new(1));
    let port = Arc::new(Port::default());
    let clock: engine::Clock = Arc::new(move || at);
    let app = common::app_tuned(dir.path(), &store, &port, &msgs, clock, common::at_once);
    World {
        _dir: dir,
        app,
        port,
        store,
        cookie: Mutex::new(None),
    }
}

impl World {
    async fn call(&self, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let c = self.cookie.lock().unwrap().clone();
        let req = common::request(method, path, body, c);
        let got = common::answer(&self.app, req, &self.cookie).await;
        (got.status, got.json_or_words())
    }
    async fn post(&self, path: &str, body: Value) -> (StatusCode, Value) {
        self.call("POST", path, Some(body)).await
    }
    async fn set_up(&self) {
        let (s, v) = self
            .post("/api/setup/password", json!({"password": PASSWORD}))
            .await;
        assert_eq!(s, StatusCode::OK, "{v}");
    }
    async fn preview(&self, body: Value) -> Value {
        let (s, v) = self.post("/api/ticket/option/preview", body).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        v
    }
    fn placed(&self) -> usize {
        self.port.placed.lock().unwrap().len()
    }
    fn hold(&self, under: &str, n: f64) {
        self.port
            .positions
            .lock()
            .unwrap()
            .push(PositionWithContract {
                position: BrokerPosition {
                    symbol: under.into(),
                    shares: n,
                    average_cost: 300.0,
                    sec_type: "OPT".into(),
                    currency: "USD".into(),
                },
                contract: contract(under),
            });
    }
}

fn row(under: &str, side: &str, contracts: u32, limit: f64) -> Value {
    json!({
        "underlying": under, "expiry": "2026-12-18", "strike": 600.0, "right": "C",
        "root": under, "side": side, "contracts": contracts, "limit": limit,
    })
}

fn buy(contracts: u32, limit: f64) -> Value {
    row("SPY", "BUY_TO_OPEN", contracts, limit)
}

const PREVIEW: &str = "/api/ticket/option/preview";
const SEND: &str = "/api/ticket/option/send";
const CANCEL: &str = "/api/ticket/option/cancel";

#[tokio::test]
async fn the_option_endpoints_need_jeszies_session() {
    let w = world();
    for p in [PREVIEW, SEND, CANCEL] {
        assert!(router::is_write(p), "{p}");
        assert!(router::ORDER_ENDPOINTS.contains(&p), "{p}");
    }
    w.set_up().await;
    let pv = w.preview(buy(1, 3.10)).await;
    assert_eq!(pv["passed"], true, "{pv}");
    let id = pv["preview_id"].as_str().unwrap().to_string();
    *w.cookie.lock().unwrap() = None;
    for (p, b) in [
        (PREVIEW, buy(1, 3.10)),
        (SEND, json!({"preview_id": id})),
        (CANCEL, json!({"order_ref": "meopt-20261202-756733123-BUY"})),
    ] {
        let (s, v) = w.post(p, b).await;
        assert_eq!(s, StatusCode::UNAUTHORIZED, "{p}: {v}");
    }
    assert_eq!(w.placed(), 0);
}

#[tokio::test]
async fn the_send_carries_only_a_preview_id() {
    let w = world();
    w.set_up().await;
    let pv = w.preview(buy(1, 3.10)).await;
    let id = pv["preview_id"].as_str().unwrap();
    for extra in [
        json!({"con_id": 1}),
        json!({"contracts": 9}),
        json!({"limit": 0.01}),
        json!({"side": "SELL_TO_CLOSE"}),
        json!({"underlying": "QQQ"}),
        json!({"book": "bot1"}),
        json!({"strategy": "bot1"}),
        json!({"mode": "live"}),
    ] {
        let mut b = json!({"preview_id": id});
        for (k, x) in extra.as_object().unwrap() {
            b[k] = x.clone();
        }
        let (s, v) = w.post(SEND, b).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{extra}: {v}");
    }
    for extra in [
        json!({"book": "bot1"}),
        json!({"strategy": "claude"}),
        json!({"mode": "live"}),
        json!({"con_id": CON}),
    ] {
        let mut b = buy(1, 3.10);
        for (k, x) in extra.as_object().unwrap() {
            b[k] = x.clone();
        }
        let (s, _) = w.post(PREVIEW, b.clone()).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{extra}");
        let (s, _) = w
            .post(
                CANCEL,
                json!({"order_ref": "meopt-x", "strategy": "bot1", "mode": "live"}),
            )
            .await;
        assert_eq!(s, StatusCode::BAD_REQUEST);
    }
    assert_eq!(w.placed(), 0);
    let (s, v) = w.post(SEND, json!({"preview_id": id})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["sent"], true, "{v}");
    assert_eq!(v["mode"], "paper", "{v}");
    assert!(
        v["words"]
            .as_str()
            .unwrap()
            .ends_with("Interactive Brokers · PAPER (your own book)"),
        "{v}"
    );
    let placed = w.port.placed.lock().unwrap().clone();
    assert_eq!(placed.len(), 1);
    assert_eq!(placed[0].contracts, 1);
    assert!((placed[0].limit - 3.10).abs() < 1e-9);
    assert_eq!(placed[0].con_id, CON);
}

#[tokio::test]
async fn a_preview_sends_once_and_an_unknown_id_asks_to_preview_again() {
    let w = world();
    w.set_up().await;
    let pv = w.preview(buy(1, 3.10)).await;
    let id = pv["preview_id"].as_str().unwrap();
    let (_, a) = w.post(SEND, json!({"preview_id": id})).await;
    assert_eq!(a["sent"], true, "{a}");
    let (s, b) = w.post(SEND, json!({"preview_id": id})).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(b["sent"], false, "{b}");
    assert_eq!(b["preview_again"], true, "{b}");
    assert_eq!(b["detail"], web::optionticket::AGAIN);
    let (_, c) = w.post(SEND, json!({"preview_id": "never-made"})).await;
    assert_eq!(c["preview_again"], true, "{c}");
    assert_eq!(w.placed(), 1);
}

#[tokio::test]
async fn a_new_preview_starts_with_no_tick() {
    let w = world();
    w.set_up().await;
    let a = w.preview(buy(2, 3.10)).await;
    assert_eq!(a["need_tick"], true, "{a}");
    assert_eq!(a["need_proof"], false, "{a}");
    assert!(
        a["needs"][0]["plain"]
            .as_str()
            .unwrap()
            .contains("Tick to go on"),
        "{a}"
    );
    let (_, v) = w.post(SEND, json!({"preview_id": a["preview_id"]})).await;
    assert_eq!(v["need_tick"], true, "{v}");
    assert_eq!(w.placed(), 0);
    let b = w.preview(buy(2, 3.10)).await;
    assert_ne!(a["preview_id"], b["preview_id"]);
    let (_, v) = w.post(SEND, json!({"preview_id": b["preview_id"]})).await;
    assert_eq!(v["need_tick"], true, "{v}");
    assert_eq!(w.placed(), 0);
    let (_, v) = w
        .post(SEND, json!({"preview_id": b["preview_id"], "tick": true}))
        .await;
    assert_eq!(v["sent"], true, "{v}");
    assert_eq!(w.placed(), 1);
}

#[tokio::test]
async fn a_margin_tick_for_a_preview_the_server_did_not_show_is_refused() {
    let w = world();
    w.set_up().await;
    for extra in [
        json!({"margin_tick": true}),
        json!({"tick": true}),
        json!({"go_ahead": true}),
        json!({"password": PASSWORD}),
    ] {
        let pv = w.preview(buy(1, 3.10)).await;
        assert_eq!(pv["need_margin_tick"], false, "{pv}");
        let mut b = json!({"preview_id": pv["preview_id"]});
        for (k, x) in extra.as_object().unwrap() {
            b[k] = x.clone();
        }
        let (s, v) = w.post(SEND, b).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        assert_eq!(v["sent"], false, "{extra}: {v}");
        assert_eq!(v["preview_again"], true, "{extra}: {v}");
        let (_, v) = w.post(SEND, json!({"preview_id": pv["preview_id"]})).await;
        assert_eq!(v["preview_again"], true, "{v}");
    }
    assert_eq!(w.placed(), 0);
    let first = w.preview(buy(1, 3.10)).await;
    let (_, v) = w
        .post(SEND, json!({"preview_id": first["preview_id"]}))
        .await;
    assert_eq!(v["sent"], true, "{v}");
    w.store
        .record_option_fill(&store::OptionFill {
            mode: station_core::Mode::Paper,
            order_ref: v["order_ref"].as_str().unwrap().into(),
            exec_id: "0001.01".into(),
            con_id: CON as i64,
            side: station_core::Side::Buy,
            contracts: 1.0,
            price: 3.10,
            commission: 1.30,
            filled_at: "2026-12-02T15:01:00Z".into(),
        })
        .unwrap();
    w.hold("SPY", 1.0);
    *w.port.margin.lock().unwrap() = Some(400.0);
    let sale = w.preview(row("SPY", "SELL_TO_CLOSE", 1, 3.0)).await;
    assert_eq!(sale["passed"], true, "{sale}");
    assert_eq!(sale["need_margin_tick"], true, "{sale}");
    assert_eq!(
        sale["margin_words"],
        web::optionticket::MARGIN_ALLOWANCE_WORDS
    );
    let (_, v) = w
        .post(SEND, json!({"preview_id": sale["preview_id"]}))
        .await;
    assert_eq!(v["need_margin_tick"], true, "{v}");
    let (_, v) = w
        .post(
            SEND,
            json!({"preview_id": sale["preview_id"], "margin_tick": true}),
        )
        .await;
    assert_eq!(v["sent"], true, "{v}");
    assert_eq!(w.placed(), 2);
}

#[tokio::test]
async fn an_order_just_over_a_line_never_reads_as_on_it() {
    let w = world();
    w.set_up().await;
    let pv = w.preview(buy(1, 5.01)).await;
    assert_eq!(pv["lines"]["order_pct"], 10.1, "{pv}");
    assert!(
        pv["lines"]["words"]
            .as_str()
            .unwrap()
            .starts_with("This order is 10.1% "),
        "{pv}"
    );
    assert_eq!(pv["need_tick"], true, "{pv}");
    let pv = w.preview(buy(1, 5.00)).await;
    assert_eq!(pv["lines"]["order_pct"], 10.0, "{pv}");
}

#[tokio::test]
async fn over_the_second_line_the_send_needs_a_proof_for_this_preview() {
    let w = world();
    w.set_up().await;
    let pv = w.preview(buy(5, 3.10)).await;
    assert_eq!(pv["need_proof"], true, "{pv}");
    let id = pv["preview_id"].as_str().unwrap();
    assert_eq!(
        pv["proof_action"],
        format!("reconcile:order:option-{id}"),
        "{pv}"
    );
    let (_, v) = w.post(SEND, json!({"preview_id": id, "tick": true})).await;
    assert_eq!(v["need_proof"], true, "{v}");
    let (s, _) = w
        .post(
            SEND,
            json!({"preview_id": id, "tick": true, "password": "not the password at all"}),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    assert_eq!(w.placed(), 0);
    let (s, v) = w
        .post(
            SEND,
            json!({"preview_id": id, "tick": true, "password": PASSWORD}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["sent"], true, "{v}");
    assert_eq!(w.placed(), 1);
    let pv = w.preview(buy(5, 3.10)).await;
    w.app
        .age_option_previews(std::time::Duration::from_secs(121));
    let (_, v) = w
        .post(
            SEND,
            json!({"preview_id": pv["preview_id"], "tick": true, "password": PASSWORD}),
        )
        .await;
    assert_eq!(v["preview_again"], true, "{v}");
    assert!(
        v["detail"].as_str().unwrap().contains("within two minutes"),
        "{v}"
    );
    assert_eq!(w.placed(), 1);
}

#[tokio::test]
async fn the_door_refuses_an_index_underlying() {
    let w = world();
    w.set_up().await;
    let v = w.preview(row("SPX", "BUY_TO_OPEN", 1, 3.10)).await;
    assert_eq!(v["passed"], false, "{v}");
    assert_eq!(v["reason"], "contract", "{v}");
    assert!(v["detail"].as_str().unwrap().contains("index"), "{v}");
    assert_eq!(w.port.previews.load(SeqCst), 0);
    assert!(v.get("preview_id").is_none());
    let mut adj = buy(1, 3.10);
    adj["root"] = json!("SPY1");
    let v = w.preview(adj).await;
    assert_eq!(v["passed"], false, "{v}");
    let mut odd = contract("SPY");
    odd.multiplier = "10".into();
    *w.port.infos.lock().unwrap() = Some(vec![OptionInfo {
        contract: odd,
        min_tick: 0.01,
    }]);
    let v = w.preview(buy(1, 3.10)).await;
    assert_eq!(v["passed"], false, "{v}");
    assert!(
        v["detail"].as_str().unwrap().contains("multiplier is 10"),
        "{v}"
    );
    *w.port.infos.lock().unwrap() = Some(vec![]);
    let v = w.preview(buy(1, 3.10)).await;
    assert!(v["detail"].as_str().unwrap().contains("0 contracts"), "{v}");
    assert_eq!(w.port.previews.load(SeqCst), 0);
}

#[tokio::test]
async fn the_preview_says_what_where_and_the_premiums_sum() {
    let w = world();
    w.set_up().await;
    let v = w.preview(buy(2, 3.10)).await;
    assert_eq!(
        v["words"],
        "BUY TO OPEN 2 SPY 18 Dec 26 600 CALL · LIMIT 3.10 · day · Interactive Brokers · PAPER (your own book)"
    );
    assert_eq!(v["premium"]["words"], "3.10 x 100 x 2 = $620.00");
    assert!(
        v["what"].as_str().unwrap().contains("100 shares of SPY"),
        "{v}"
    );
    assert!(v["what"].as_str().unwrap().contains("ARCA"), "{v}");
    assert_eq!(v["broker"]["commission"], 1.30);
    let cash = v["book"]["cash"].as_f64().unwrap();
    let after = v["cash_after"].as_f64().unwrap();
    assert!((cash - after - 621.30).abs() < 1e-6, "{v}");
    assert!(
        v["lines"]["words"]
            .as_str()
            .unwrap()
            .contains("Your lines: 10% an order, 35% a day"),
        "{v}"
    );
}

#[tokio::test]
async fn a_buy_answered_filled_still_ties_its_cash_and_its_room() {
    let w = world();
    w.set_up().await;
    *w.port.place_status.lock().unwrap() = Some("filled".into());
    let pv = w.preview(buy(1, 3.10)).await;
    let (_, v) = w.post(SEND, json!({"preview_id": pv["preview_id"]})).await;
    assert_eq!(v["sent"], true, "{v}");
    assert!(
        v["said"].as_str().unwrap().starts_with("Filled at IBKR"),
        "{v}"
    );
    let v = w.preview(buy(16, 3.0)).await;
    assert_eq!(v["passed"], false, "{v}");
    assert!(
        v["detail"]
            .as_str()
            .unwrap()
            .contains("$310.00 in working option buys"),
        "{v}"
    );
}

#[tokio::test]
async fn an_excluded_underlying_needs_go_ahead_on_its_preview() {
    let w = world();
    w.set_up().await;
    let v = w.preview(row("MSFT", "BUY_TO_OPEN", 1, 3.10)).await;
    assert_eq!(v["passed"], true, "{v}");
    assert_eq!(v["excluded"], "Companies I keep out", "{v}");
    let (_, s) = w.post(SEND, json!({"preview_id": v["preview_id"]})).await;
    assert_eq!(s["need_go_ahead"], true, "{s}");
    let (_, s) = w
        .post(
            SEND,
            json!({"preview_id": v["preview_id"], "go_ahead": true}),
        )
        .await;
    assert_eq!(s["sent"], true, "{s}");
    assert_eq!(w.placed(), 1);
}

#[tokio::test]
async fn cancel_takes_only_an_option_reference_and_the_stock_cancel_refuses_one() {
    let w = world();
    w.set_up().await;
    let pv = w.preview(buy(1, 3.10)).await;
    let (_, v) = w.post(SEND, json!({"preview_id": pv["preview_id"]})).await;
    let r = v["order_ref"].as_str().unwrap().to_string();
    assert!(r.starts_with("meopt-"), "{r}");
    let (s, _) = w
        .post(CANCEL, json!({"order_ref": "me-20261202-SPY-BUY"}))
        .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, v) = w
        .post(
            "/api/ticket/cancel",
            json!({"account": "paper", "order_ref": r}),
        )
        .await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert!(w.port.cancels.lock().unwrap().is_empty());
    let (s, v) = w.post(CANCEL, json!({"order_ref": r})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["cancelled"], true, "{v}");
    assert_eq!(w.port.cancels.lock().unwrap().len(), 1);
    assert!(
        w.store
            .option_order_by_ref(station_core::Mode::Paper, &r)
            .unwrap()
            .is_some()
    );
}

#[tokio::test]
async fn the_books_options_are_read_in_words() {
    let w = world();
    w.set_up().await;
    let pv = w.preview(buy(1, 3.10)).await;
    let (_, v) = w.post(SEND, json!({"preview_id": pv["preview_id"]})).await;
    w.store
        .record_option_fill(&store::OptionFill {
            mode: station_core::Mode::Paper,
            order_ref: v["order_ref"].as_str().unwrap().into(),
            exec_id: "0001.01".into(),
            con_id: CON as i64,
            side: station_core::Side::Buy,
            contracts: 1.0,
            price: 3.10,
            commission: 1.30,
            filled_at: "2026-12-02T15:01:00Z".into(),
        })
        .unwrap();
    w.hold("SPY", 1.0);
    let pv = w.preview(buy(1, 2.00)).await;
    let (_, v) = w
        .post(SEND, json!({"preview_id": pv["preview_id"], "tick": true}))
        .await;
    assert_eq!(v["sent"], true, "{v}");
    let (s, b) = w.call("GET", "/api/options/book", None).await;
    assert_eq!(s, StatusCode::OK, "{b}");
    let line = b["positions"][0]["line"].as_str().unwrap();
    assert!(
        line.starts_with("SPY 18 Dec 26 600 CALL: 1 held, cost $310.00 (3.10 x 100 x 1)"),
        "{line}"
    );
    assert!(line.contains("at cost: no price read"), "{line}");
    let o = b["orders"].as_array().unwrap();
    assert_eq!(o.len(), 1, "{b}");
    assert!(
        o[0]["words"]
            .as_str()
            .unwrap()
            .starts_with("BUY TO OPEN 1 SPY 18 Dec 26 600 CALL · LIMIT 2.00 · day · Interactive Brokers · PAPER (your own book)"),
        "{b}"
    );
    *w.cookie.lock().unwrap() = None;
    let (s, _) = w.call("GET", "/api/options/book", None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn the_four_lines_are_changed_on_limits_in_percent_with_todays_dollars() {
    let w = world();
    w.set_up().await;
    let rows = |w: &World| {
        ["host_state", "option_settings", "changes", "notes"].map(|t| {
            w.store
                .query_json(&format!("SELECT COUNT(*) AS n FROM {t}"), &[])
                .unwrap()[0]["n"]
                .clone()
        })
    };
    let before = rows(&w);
    let (s, v) = w.call("GET", "/api/limits/options", None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(rows(&w), before, "{v}");
    assert_eq!(v["value"], Value::Null, "{v}");
    let _ = w.preview(buy(1, 3.10)).await;
    let (s, v) = w.call("GET", "/api/limits/options", None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(
        v["lines"][0]["words"], "10% an order = $500.00 today",
        "{v}"
    );
    assert_eq!(v["lines"][1]["words"], "35% a day = $1,750.00 today", "{v}");
    assert!(
        v["value_words"]
            .as_str()
            .unwrap()
            .starts_with("Your book's value for today: $5,000.00 (set at "),
        "{v}"
    );
    for bad in [
        json!({"order_pct": 30, "day_pct": 35, "order_second_pct": 25, "day_second_pct": 65}),
        json!({"order_pct": 0, "day_pct": 35, "order_second_pct": 25, "day_second_pct": 65}),
        json!({"order_pct": 10.001, "day_pct": 35, "order_second_pct": 25, "day_second_pct": 65}),
        json!({"order_pct": 10, "day_pct": 35, "order_second_pct": 25, "day_second_pct": 65, "strategy": "bot1"}),
    ] {
        let (s, _) = w.post("/api/limits/options", bad.clone()).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{bad}");
    }
    let (s, v) = w
        .post(
            "/api/limits/options",
            json!({"order_pct": 15, "day_pct": 40, "order_second_pct": 30, "day_second_pct": 70}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(
        v["lines"][0]["words"], "15% an order = $750.00 today",
        "{v}"
    );
    let (s2, by, _) = w.store.option_settings().unwrap().unwrap();
    assert_eq!(s2.order_pct_bp, 1500);
    assert_eq!(by, "Jeszie (screen)");
    let ch = w
        .store
        .query_json(
            "SELECT after FROM changes WHERE what = 'option_settings' ORDER BY id DESC LIMIT 1",
            &[],
        )
        .unwrap();
    assert!(
        ch[0]["after"]
            .as_str()
            .unwrap()
            .contains("order_pct_bp = 1500"),
        "{ch:?}"
    );
    let pv = w.preview(buy(2, 3.10)).await;
    assert_eq!(pv["need_tick"], false, "{pv}");
}

#[test]
fn the_limits_writer_is_the_only_caller_of_the_option_setter() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut found = vec![];
    for e in std::fs::read_dir(&src).unwrap() {
        let p = e.unwrap().path();
        if p.extension().is_some_and(|x| x == "rs")
            && code_of(&std::fs::read_to_string(&p).unwrap()).contains("set_option_settings(")
        {
            found.push(p.file_name().unwrap().to_string_lossy().to_string());
        }
    }
    assert_eq!(found, vec!["optionlimits.rs".to_string()]);
}

const GO: &str = concat!("from_", "jeszie");

fn code_of(text: &str) -> String {
    text.lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[tokio::test]
async fn two_sends_at_once_on_one_preview_send_one() {
    let w = world();
    w.set_up().await;
    let pv = w.preview(buy(1, 3.10)).await;
    let body = json!({"preview_id": pv["preview_id"]});
    let (a, b) = tokio::join!(w.post(SEND, body.clone()), w.post(SEND, body.clone()));
    let sent = [&a, &b].iter().filter(|(_, v)| v["sent"] == true).count();
    assert_eq!(sent, 1, "{a:?} {b:?}");
    let other = if a.1["sent"] == true { &b } else { &a };
    assert_eq!(other.1["preview_again"], true, "{other:?}");
    assert_eq!(w.placed(), 1);
}

#[tokio::test]
async fn a_preview_made_in_one_sign_in_is_nothing_to_another() {
    let w = world();
    w.set_up().await;
    let pv = w.preview(buy(1, 3.10)).await;
    let first = w.cookie.lock().unwrap().clone();
    *w.cookie.lock().unwrap() = None;
    let (s, _) = w.post("/api/login", json!({"password": PASSWORD})).await;
    assert_eq!(s, StatusCode::OK);
    assert_ne!(*w.cookie.lock().unwrap(), first);
    let body = json!({"preview_id": pv["preview_id"]});
    let (_, v) = w.post(SEND, body.clone()).await;
    assert_eq!(v["preview_again"], true, "{v}");
    assert!(
        v["detail"].as_str().unwrap().contains("another sign-in"),
        "{v}"
    );
    *w.cookie.lock().unwrap() = first;
    let (_, v) = w.post(SEND, body).await;
    assert_eq!(v["preview_again"], true, "{v}");
    assert_eq!(w.placed(), 0);
}

#[tokio::test]
async fn a_preview_older_than_ten_minutes_sends_nothing() {
    let w = world();
    w.set_up().await;
    let pv = w.preview(buy(1, 3.10)).await;
    w.app
        .age_option_previews(std::time::Duration::from_secs(601));
    let (_, v) = w.post(SEND, json!({"preview_id": pv["preview_id"]})).await;
    assert_eq!(v["preview_again"], true, "{v}");
    assert_eq!(w.placed(), 0);
}

#[tokio::test]
async fn a_tap_for_this_preview_is_its_proof() {
    let w = world();
    w.set_up().await;
    let mut a = Authenticator::new(51);
    let (s, b) = w
        .post(
            "/api/keys/add/begin",
            json!({"name": "Touch ID", "kind": "passkey", "password": PASSWORD}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    let (s, v) = w
        .post(
            "/api/keys/add/finish",
            a.create(b["challenge"].as_str().unwrap()),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let tap = |action: String| {
        let w = &w;
        async move {
            let (s, b) = w.post("/api/keys/tap", json!({"action": action})).await;
            assert_eq!(s, StatusCode::OK, "{b}");
            b["challenge"].as_str().unwrap().to_string()
        }
    };
    let pv = w.preview(buy(5, 3.10)).await;
    assert_eq!(pv["need_proof"], true, "{pv}");
    let other = w.preview(buy(6, 3.10)).await;
    let c = tap(other["proof_action"].as_str().unwrap().to_string()).await;
    let key = a.get(&c);
    let (s, _) = w
        .post(
            SEND,
            json!({"preview_id": pv["preview_id"], "tick": true, "key": key}),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    assert_eq!(w.placed(), 0);
    let c = tap(pv["proof_action"].as_str().unwrap().to_string()).await;
    let key = a.get(&c);
    let (s, v) = w
        .post(
            SEND,
            json!({"preview_id": pv["preview_id"], "tick": true, "key": key}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["sent"], true, "{v}");
    assert_eq!(w.placed(), 1);
}

#[tokio::test]
async fn a_mode_change_spends_the_preview_and_live_lines_need_a_proof() {
    let w = world();
    w.set_up().await;
    let pv = w.preview(buy(1, 3.10)).await;
    assert_eq!(pv["mode"], "paper", "{pv}");
    station_core::live_login::set(w._dir.path(), "someone_x", "a pass word 1").unwrap();
    let (s, v) = w
        .post(
            "/api/strategies/mode",
            json!({"strategy": "me", "mode": "live"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let token = v["confirm"]
        .as_str()
        .unwrap_or_else(|| panic!("a confirm token: {v}"))
        .to_string();
    let (s, v) = w
        .post(
            "/api/strategies/mode",
            json!({"strategy": "me", "mode": "live", "confirm": token}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(
        w.app.host.engine.strategy_mode("me").unwrap(),
        station_core::Mode::Live
    );
    let (_, v) = w.post(SEND, json!({"preview_id": pv["preview_id"]})).await;
    assert_ne!(v["sent"], true, "{v}");
    assert_eq!(w.placed(), 0);
    let lines =
        json!({"order_pct": 15, "day_pct": 40, "order_second_pct": 30, "day_second_pct": 70});
    let (s, v) = w.post("/api/limits/options", lines.clone()).await;
    assert_ne!(s, StatusCode::OK, "{v}");
    assert!(
        w.store
            .option_settings()
            .unwrap()
            .is_none_or(|(s, _, _)| s.order_pct_bp != 1500)
    );
    let mut with = lines;
    with["password"] = json!(PASSWORD);
    let (s, v) = w.post("/api/limits/options", with).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(
        w.store.option_settings().unwrap().unwrap().0.order_pct_bp,
        1500
    );
}

#[test]
fn the_proof_scan_reads_the_whole_of_the_option_files() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for f in ["optionticket.rs", "optionlimits.rs", "optionbook.rs"] {
        let text = std::fs::read_to_string(src.join(f)).unwrap();
        let code = text.split("#[cfg(test)]\nmod tests").next().unwrap();
        let rest = &text[code.len()..];
        assert!(
            !rest.contains("pub(crate) async fn") && !rest.contains("password:"),
            "{f}: code after the test module"
        );
        if f != "optionbook.rs" {
            assert!(code.contains("password: Option<String>"), "{f}");
            assert!(code.contains("key: Option<crate::keys::Tap>"), "{f}");
            assert!(code.contains("prove("), "{f}");
        }
    }
}

#[test]
fn only_the_send_handler_makes_an_option_go() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut found = vec![];
    for e in std::fs::read_dir(&src).unwrap() {
        let p = e.unwrap().path();
        if p.extension().is_some_and(|x| x == "rs") {
            let code = code_of(&std::fs::read_to_string(&p).unwrap());
            if code.contains("OptionGo") || code.contains(GO) {
                found.push(p.file_name().unwrap().to_string_lossy().to_string());
            }
        }
    }
    assert_eq!(found, vec!["optionticket.rs".to_string()]);
    let code = code_of(include_str!("../src/optionticket.rs"));
    assert_eq!(code.matches(GO).count(), 1);
    assert_eq!(code.matches("OptionGo::").count(), 1);
    let send = &code[code.find("pub(crate) async fn send<").unwrap()..];
    let send = &send[..send.find("\n}\n").unwrap()];
    assert!(send.contains(&format!("OptionGo::{GO}_with_margin(")));
}

#[test]
fn askj_cannot_tick() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for f in [
        "claude_tools.rs",
        "askj_market.rs",
        "chat.rs",
        "scan.rs",
        "newsfeed.rs",
        "workspace.rs",
        "watches.rs",
        "vendors.rs",
        "pack.rs",
        "screener.rs",
        "drawings.rs",
        "schwab_market.rs",
        "schwab_tools.rs",
        "kept.rs",
    ] {
        let code = code_of(&std::fs::read_to_string(src.join(f)).unwrap());
        for bad in [
            "preview_option",
            "submit_option",
            "cancel_option",
            "set_option_settings",
            "OptionGo",
            GO,
            "optionticket",
            "/api/ticket/option",
            "option_checked",
            "my_trade_option",
            "undo_option_adjustment",
            "book_missed_option_fill",
            "take_back_missed_option_fill",
            "swap_hand_fill",
            "book_beside_hand_fill",
            "option_did_not_fill",
            "take_out_hand_fill",
            "option_checked_keep_hand",
            "margin_tick",
            "optionhand",
            "/api/options/hand",
        ] {
            assert!(!code.contains(bad), "{f} names {bad}");
        }
    }
}

fn sha256(s: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(s.as_bytes())
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

const STOCK_TICKET_SHA256: &str =
    "c25eb326d372dc9644442cb8720f6b1fc847678252566b1246f5eeb9a9547715";
const OWN_ORDERS_SHA256: &str = "95c5cb35ffe9a29b00d75e6785a60c7dd164bf1192ae907a8c1ccb567062714f";
const STOCK_FORM_SHA256: &str = "81b075a777f9c14f10683132ed390925e00190901e07127b2d6881a13e5c531d";

struct Pins {
    ids: Vec<String>,
    masks: Vec<(String, String)>,
    got: Vec<(String, u16, String, String)>,
}

impl Pins {
    fn id(&mut self, v: &Value) {
        if let Some(id) = v["preview_id"].as_str() {
            self.ids.push(id.to_string());
        }
    }
    fn take(&mut self, step: &str, s: StatusCode, v: &Value) {
        let mut text = v.to_string();
        for (n, id) in self.ids.iter().enumerate() {
            text = text.replace(id.as_str(), &format!("<preview {}>", n + 1));
        }
        for (from, to) in &self.masks {
            text = text.replace(from.as_str(), to);
        }
        let words = ["passed", "sent", "reason", "detail", "said", "need_tick"]
            .iter()
            .filter(|k| !v[**k].is_null())
            .map(|k| format!("{k}={}", v[*k]))
            .collect::<Vec<_>>()
            .join("; ");
        self.got
            .push((step.into(), s.as_u16(), sha256(&text), words));
    }
    fn check(&self, want: &str) {
        let want: Vec<&str> = want.lines().filter(|l| !l.trim().is_empty()).collect();
        let mut bad = vec![];
        for (i, (step, s, sha, words)) in self.got.iter().enumerate() {
            let line = format!("{step}|{s}|{sha}");
            if want.get(i).map(|l| l.trim()) != Some(line.as_str()) {
                bad.push(format!("{line}    ({words})"));
            }
        }
        assert!(
            bad.is_empty() && want.len() == self.got.len(),
            "the option ticket's answers differ from the recorded ones:\n{}",
            bad.join("\n")
        );
    }
}

#[tokio::test]
async fn the_option_tickets_answers_are_as_recorded() {
    let w = world();
    w.set_up().await;
    let mut p = Pins {
        ids: vec![],
        masks: vec![],
        got: vec![],
    };
    let (s, a) = w.post(PREVIEW, buy(1, 3.10)).await;
    p.id(&a);
    p.take("preview, no need", s, &a);
    let (s, v) = w.post(SEND, json!({"preview_id": a["preview_id"]})).await;
    p.take("send", s, &v);
    let first_ref = v["order_ref"].as_str().unwrap_or_default().to_string();
    let (s, b) = w.post(PREVIEW, buy(1, 3.10)).await;
    p.id(&b);
    p.take("preview, a tick", s, &b);
    let (s, v) = w.post(SEND, json!({"preview_id": b["preview_id"]})).await;
    p.take("send without the tick", s, &v);
    let (s, v) = w
        .post(
            SEND,
            json!({"preview_id": b["preview_id"], "margin_tick": true}),
        )
        .await;
    p.take("send, a margin tick not asked", s, &v);
    let (s, v) = w.post(SEND, json!({"preview_id": b["preview_id"]})).await;
    p.take("send, spent", s, &v);
    let (s, v) = w.post(SEND, json!({"preview_id": "never-made"})).await;
    p.take("send, unknown", s, &v);
    let (s, c) = w.post(PREVIEW, buy(5, 3.10)).await;
    p.id(&c);
    p.take("preview, a tick and a proof", s, &c);
    let (s, v) = w
        .post(
            SEND,
            json!({"preview_id": c["preview_id"], "tick": true, "password": "not the password at all"}),
        )
        .await;
    p.take("send, a wrong password", s, &v);
    let (s, v) = w
        .post(
            SEND,
            json!({"preview_id": c["preview_id"], "tick": true, "password": PASSWORD}),
        )
        .await;
    p.take("send, the proof", s, &v);
    let big_ref = v["order_ref"].as_str().unwrap_or_default().to_string();
    let (s, v) = w.post(PREVIEW, row("SPX", "BUY_TO_OPEN", 1, 3.10)).await;
    p.take("preview, an index", s, &v);
    let mut forged = buy(1, 3.10);
    forged["con_id"] = json!(CON);
    let (s, v) = w.post(PREVIEW, forged).await;
    p.take("preview, a con id", s, &v);
    let (s, v) = w
        .post(SEND, json!({"preview_id": "x", "contracts": 3}))
        .await;
    p.take("send, contracts", s, &v);
    w.store
        .record_option_fill(&store::OptionFill {
            mode: station_core::Mode::Paper,
            order_ref: big_ref.clone(),
            exec_id: "0002.01".into(),
            con_id: CON as i64,
            side: station_core::Side::Buy,
            contracts: 5.0,
            price: 3.10,
            commission: 1.30,
            filled_at: "2026-12-02T15:01:00Z".into(),
        })
        .unwrap();
    w.hold("SPY", 5.0);
    *w.port.margin.lock().unwrap() = Some(400.0);
    let (s, d) = w.post(PREVIEW, row("SPY", "SELL_TO_CLOSE", 1, 3.0)).await;
    p.id(&d);
    p.take("preview, a margin tick", s, &d);
    let (s, v) = w
        .post(
            SEND,
            json!({"preview_id": d["preview_id"], "margin_tick": true}),
        )
        .await;
    p.take("send, the margin tick", s, &v);
    *w.port.margin.lock().unwrap() = None;
    let (s, v) = w.post(CANCEL, json!({"order_ref": first_ref})).await;
    p.take("cancel", s, &v);
    let (s, v) = w
        .post(CANCEL, json!({"order_ref": "me-20261202-SPY-BUY"}))
        .await;
    p.take("cancel, a stock reference", s, &v);
    let (s, v) = w
        .post(CANCEL, json!({"order_ref": "meopt-20261202-1-BUY-1"}))
        .await;
    p.take("cancel, unknown", s, &v);
    w.store
        .set_option_halt(
            "me",
            station_core::Mode::Paper,
            Some(CON as i64),
            "option_bad_price",
            "a pinned halt",
        )
        .unwrap();
    for h in w
        .store
        .option_halts(Some("me"), station_core::Mode::Paper)
        .unwrap()
    {
        p.masks.push((h.since, "<the halt's time>".into()));
    }
    let (s, v) = w.post(PREVIEW, buy(1, 3.10)).await;
    p.take("preview, halted", s, &v);
    let (s, v) = w.post(PREVIEW, row("SPY", "SELL_TO_CLOSE", 1, 3.0)).await;
    p.id(&v);
    p.take("preview, halted sale", s, &v);
    w.store
        .clear_option_halt(
            "me",
            station_core::Mode::Paper,
            Some(CON as i64),
            "option_bad_price",
            "test",
        )
        .unwrap();
    let (s, e) = w.post(PREVIEW, row("SPY", "SELL_TO_CLOSE", 1, 3.0)).await;
    p.id(&e);
    p.take("preview, a sale", s, &e);
    *w.cookie.lock().unwrap() = None;
    let (s, _) = w.post("/api/login", json!({"password": PASSWORD})).await;
    assert_eq!(s, StatusCode::OK);
    let (s, v) = w.post(SEND, json!({"preview_id": e["preview_id"]})).await;
    p.take("send, another sign-in", s, &v);
    let placed: Vec<String> = w
        .port
        .placed
        .lock()
        .unwrap()
        .iter()
        .map(|o| {
            format!(
                "{} {} {} {} {}",
                o.order_ref,
                o.con_id,
                o.side.as_str(),
                o.contracts,
                o.limit
            )
        })
        .collect();
    p.take(
        "placed and cancelled at IBKR",
        StatusCode::OK,
        &json!({
            "placed": placed,
            "cancels": w.port.cancels.lock().unwrap().clone(),
            "asked": w.port.previews.load(SeqCst),
        }),
    );
    let w = world();
    w.set_up().await;
    let (_, pv) = w.post(PREVIEW, buy(1, 3.10)).await;
    station_core::live_login::set(w._dir.path(), "someone_x", "a pass word 1").unwrap();
    let (_, v) = w
        .post(
            "/api/strategies/mode",
            json!({"strategy": "me", "mode": "live"}),
        )
        .await;
    let token = v["confirm"].as_str().unwrap_or_default().to_string();
    let (s, _) = w
        .post(
            "/api/strategies/mode",
            json!({"strategy": "me", "mode": "live", "confirm": token}),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    let today = |v: &Value| {
        json!({
            "passed": v["passed"], "sent": v["sent"],
            "reason": v["reason"], "detail": v["detail"],
        })
    };
    let (s, v) = w.post(PREVIEW, buy(1, 3.10)).await;
    p.take("preview, live starting", s, &today(&v));
    let (s, v) = w.post(SEND, json!({"preview_id": pv["preview_id"]})).await;
    p.take("send, live starting", s, &today(&v));
    let (s, v) = w
        .post(CANCEL, json!({"order_ref": "meopt-20261202-1-BUY-1"}))
        .await;
    p.take("cancel, live starting", s, &today(&v));
    assert_eq!(w.placed(), 0);
    p.check(RECORDED);
}

const RECORDED: &str = "
preview, no need|200|5af90946be753f4bf294f91740e8887703121ce807c091a6ac9fab249048ec4b
send|200|4136da675bf81a843473fa2a1064169be1b545536023788aa4c5804a3b7f36c6
preview, a tick|200|14e9defe48109469aaec69400d7cdfe32aa78162668793e6d65e9b2a38785895
send without the tick|200|d4a077dfff2ab838cc591f08d21ba16f77ff41296dac0afcfb470c1892c79bb8
send, a margin tick not asked|200|c5a4709191ed4f1b8e6c92e5c44086b299c22d2b04680fafbb3dd87e879d8372
send, spent|200|837742cb322e33090ab122d1d63542b8475bad51eba932a20e375393259db4ed
send, unknown|200|837742cb322e33090ab122d1d63542b8475bad51eba932a20e375393259db4ed
preview, a tick and a proof|200|74623308ca1a6a655247f28c827e8149ba68d95d292fd1b935eb54379117039e
send, a wrong password|403|8c78bfc676c970e45c65a61ed55187b80f31745e37adb6432afcaa82a8ef4614
send, the proof|200|2a1bc899abb1cc7207bbcf94f0e9042e17fb7d846acdd82f6bbdb028cc6da3fd
preview, an index|200|f41584b716cdf87f0aadf4dbb79169acb9fee4308079511507f55088d7ce64d5
preview, a con id|400|c26f78ebdb62a9609a0c9faa7d2b662ffb79e940b8739d53335cabbd79d8ed81
send, contracts|400|c678d79b64c2a4c6d4ff40bdabdeba1aeec843b4580ec976d70101906e56b8ac
preview, a margin tick|200|6a61660d7da2cb4e1278675b8019d25a5599b1637e16f1cc6e74ec96610ceff0
send, the margin tick|200|21af1df8578d381ed104dc83e6784864ad80ffc184fe532e677ababb3cf7a6bd
cancel|200|ce02cd6288b0b156cd2ca8848e9bc02459f299730cb633c1a87d67c1bda778b4
cancel, a stock reference|400|e73c32f63e2fb2051f699e0255c921b7595e20570f07db9888567ca3a3eaaaba
cancel, unknown|200|95c983391c34fe09e748fbad733914e6e0f28338da7402b1d905b2aed076750e
preview, halted|200|e0acfd1f5002d7b74924e895491d725d53d6841403f244e18904193797dede94
preview, halted sale|200|5885b23f6d07abc75205e3d5dd254f9acf267144fe5031038df088e40cb171e1
preview, a sale|200|213b44dffe3e716e42a5c5ec264450ee8811898acf9b06d9c239a3d2fde7beb6
send, another sign-in|200|4e0cb75e9c7734469c630afca0ddc52c8e8af46dcfb140f8d10b30e65cc90caa
placed and cancelled at IBKR|200|a59aac3d2cbb255a9b07f4979375f64ef6a9b99d9fca198bce48d847ded65f25
preview, live starting|200|fd301682f230d212f6a7f7d04992b6a8aaa521853433a4b5d3909f96bfd9df8a
send, live starting|200|9059cf4bda56644ba542a0d22563817703078cc310ea2f5d36ed01c2e1c722bb
cancel, live starting|200|fd301682f230d212f6a7f7d04992b6a8aaa521853433a4b5d3909f96bfd9df8a
";

#[test]
fn the_stock_tickets_requests_and_handlers_are_unchanged() {
    let lib = include_str!("../src/lib.rs");
    let a = lib
        .find("// ---------------------------------------------------------------- ticket\n")
        .expect("the ticket's mark");
    let b = lib
        .find("// ---------------------------------------------------------------- strategies\n")
        .expect("the next mark");
    let slice = &lib[a..b];
    assert!(slice.contains("async fn ticket_send<") && slice.contains("fn preview_key("));
    assert_eq!(sha256(slice), STOCK_TICKET_SHA256, "lib.rs's stock ticket");
    assert_eq!(
        sha256(include_str!("../src/ownorders.rs")),
        OWN_ORDERS_SHA256,
        "ownorders.rs"
    );
    assert_eq!(
        sha256(include_str!("../../../screen/src/ibkrticket.ts")),
        STOCK_FORM_SHA256,
        "screen/src/ibkrticket.ts"
    );
}
