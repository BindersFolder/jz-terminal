use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use alerts::FakeMessenger;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode};
use chrono::NaiveDate;
use engine::calendar;
use serde_json::{Value, json};
use store::Store;
use tower::ServiceExt;

#[path = "common/world.rs"]
#[allow(dead_code)]
mod common;
use common::{PASSWORD, Port, local, project};

type TestApp = common::App;

struct World {
    _dir: tempfile::TempDir,
    app: TestApp,
    port: Arc<Port>,
    store: Arc<Store>,

    cookie: Mutex<Option<String>>,
}

fn day(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

fn app_on(dir: &Path, store: Arc<Store>, port: Arc<Port>, msgs: Arc<FakeMessenger>) -> TestApp {
    let at = calendar::ny_time(day(2026, 11, 30), 10, 0);
    let clock: engine::Clock = Arc::new(move || at);
    common::app(dir, &store, &port, &msgs, clock)
}

fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    project(dir.path());
    let store = Arc::new(Store::open_in_memory().unwrap());
    let port = Arc::new(Port::default());
    let msgs = Arc::new(FakeMessenger::new(1));
    let app = app_on(dir.path(), store.clone(), port.clone(), msgs.clone());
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

    async fn get(&self, path: &str) -> (StatusCode, Value) {
        self.call("GET", path, None).await
    }

    async fn set_up(&self) {
        let (s, v) = self
            .post("/api/setup/password", json!({"password": PASSWORD}))
            .await;
        assert_eq!(s, StatusCode::OK, "{v}");
    }
}
fn sample() -> Value {
    json!({"symbol":"spy","capture_mode":"snapshot","tags":["Breakout"],"started_at":"2026-12-04T15:00:00Z","ended_at":"2026-12-04T15:01:00Z",
"bars":[{"time":"2026-12-04T10:00:00-05:00","open":10,"high":15,"low":9,"close":12}]})
}
#[tokio::test]
async fn authenticated_history_notes_and_metadata() {
    let w = world();
    for path in [
        "/api/replays",
        "/api/replays/1",
        "/api/replays/executions?symbol=SPY&from=a&to=b",
    ] {
        assert!(w.get(path).await.0.is_client_error());
    }
    assert!(w.post("/api/replays", sample()).await.0.is_client_error());
    w.set_up().await;
    let (s, v) = w.post("/api/replays", sample()).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let path = format!("/api/replays/{}", v["id"]);
    assert_eq!(
        w.post(
            &path,
            json!({"grade":"B","title":"Test","stream_safe":true})
        )
        .await
        .0,
        StatusCode::OK
    );
    let notes = format!("{path}/notes");
    let (s, n) = w
        .post(
            &notes,
            json!({"text":"Entry","at_ms":1796396400000_i64,"price":10,"kind":"level"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{n}");
    let note = format!("{notes}/{}", n["id"]);
    assert_eq!(
        w.post(&note, json!({"text":"Test","tag":"idea","price":12}))
            .await
            .1["text"],
        "Test"
    );
    let summary = w
        .get("/api/replays?symbol=spy&grade=B&tag=breakout")
        .await
        .1;
    assert_eq!(summary["replays"][0]["note_count"], 1);
    assert!(summary["replays"][0].get("bars").is_none());
    let detail = w.get(&path).await.1;
    assert_eq!(detail["bars"][0]["time"], "2026-12-04T15:00:00.000Z");
    assert_eq!(detail["notes"][0]["tag"], "idea");
    assert_eq!(detail["stream_safe"], true);
    assert_eq!(
        w.post(&format!("{note}/delete"), json!({})).await.0,
        StatusCode::OK
    );
    assert_eq!(w.get(&path).await.1["notes"], json!([]));
    assert_eq!(
        w.post(&format!("{path}/delete"), json!({})).await.0,
        StatusCode::OK
    );
    assert_eq!(w.get(&path).await.0, StatusCode::NOT_FOUND);
    assert_eq!(w.port.order_calls.load(Ordering::SeqCst), 0);
}
#[tokio::test]
async fn invalid_samples_and_client_supplied_history_are_rejected() {
    let w = world();
    w.set_up().await;
    for (k, v) in [
        ("title", json!("bad\u{202e}")),
        ("grade", json!("F")),
        ("source", json!("bad\n")),
        ("tags", json!(vec!["tag"; 11])),
        ("started_at", json!("invalid")),
        ("ended_at", json!("2020-01-01T00:00:00Z")),
        ("executions", json!([])),
        ("bars", json!(vec![sample()["bars"][0].clone(); 5001])),
    ] {
        let mut r = sample();
        r[k] = v;
        assert!(w.post("/api/replays", r).await.0.is_client_error(), "{k}");
    }
    let mut r = sample();
    r["bars"][0]["low"] = json!(0);
    assert!(w.post("/api/replays", r).await.0.is_client_error());
    assert_eq!(w.get("/api/replays").await.1["replays"], json!([]));
}
#[tokio::test]
async fn stored_broker_rows_are_masked_sorted_and_frozen() {
    use store::{alpaca as a, webull as b};
    let w = world();
    w.set_up().await;
    let at = "2026-12-04T14:59:00.000Z";
    let id = w
        .store
        .wpaper_hold(
            b::Book::Paper,
            &b::NewWebullOrder {
                preview_ref: "hidden-preview",
                client_order_id: "hidden-client",
                account_id: "hidden-account-1234",
                symbol: "SPY",
                side: "buy",
                order_type: "limit",
                qty: "2",
                limit_price: Some("11"),
                ref_price: None,
                created_at: at,
                expires_at: at,
                session: "regular",
            },
        )
        .unwrap();
    w.store
        .wpaper_answer(
            b::Book::Paper,
            id,
            &b::WebullAnswer {
                status: "sent",
                state: Some("FILLED"),
                webull_id: Some("hidden-broker"),
                filled_qty: Some("2"),
                filled_avg_price: Some("10"),
                answer: "hidden-answer",
            },
            at,
        )
        .unwrap();
    let id = w
        .store
        .apaper_hold(
            a::Book::Live,
            &a::NewAlpacaOrder {
                preview_ref: "hidden-preview",
                client_order_id: "hidden-client",
                symbol: "SPY",
                side: "sell",
                order_type: "market",
                qty: Some("1"),
                notional: None,
                limit_price: None,
                created_at: at,
                expires_at: at,
                session: "regular",
            },
        )
        .unwrap();
    let query =
        "/api/replays/executions?symbol=SPY&from=2026-12-04T14:59:00Z&to=2026-12-04T15:10:00Z";
    assert_eq!(
        w.get(&format!("{query}&include_live=true")).await.1["executions"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    w.store
        .apaper_answer(
            a::Book::Live,
            id,
            &a::AlpacaAnswer {
                status: "sent",
                state: Some("filled"),
                alpaca_id: None,
                filled_qty: Some("1"),
                filled_avg_price: Some("12"),
                answer: "hidden-response",
            },
            "2026-12-04T15:00:30.000Z",
        )
        .unwrap();
    assert_eq!(
        w.get(query).await.1["executions"].as_array().unwrap().len(),
        1
    );
    let fixture_now = chrono::DateTime::parse_from_rfc3339("2026-12-04T15:10:00Z")
        .unwrap()
        .with_timezone(&chrono::Utc);
    w.store
        .add_news(
            &[store::NewNews {
                key: "sample",
                source: "test",
                headline: "Event",
                published_at: at,
                link: Some("javascript:bad"),
                symbols: &["SPY".into()],
                topics: &[],
            }],
            fixture_now,
        )
        .unwrap();
    let saved = w.post("/api/replays", sample()).await.1;
    let path = format!("/api/replays/{}", saved["id"]);
    let d = w.get(&path).await.1;
    assert_eq!(d["executions"][0]["account"], "…1234", "{d}");
    assert_eq!(d["executions"][1]["mode"], "LIVE");
    assert_eq!(d["executions"][1]["side"], "SELL");
    assert_eq!(d["news"][0]["headline"], "Event");
    assert!(d["news"][0]["link"].is_null());
    assert!(!d.to_string().contains("hidden-"));
    let body = json!({"orderType":"LIMIT","price":"12","session":"NORMAL","orderLegCollection":[{"instrument":{"symbol":"SPY"},"quantity":3,"instruction":"BUY"}]});
    let id = w
        .store
        .schwab_step(
            "place",
            "…321",
            "hidden-key",
            "test",
            &body.to_string(),
            None,
        )
        .unwrap();
    w.store
        .schwab_answer(
            id,
            "ok",
            Some(201),
            Some("hidden-number"),
            Some("WORKING"),
            "hidden-answer",
        )
        .unwrap();
    let exec_from = store::stamp(chrono::Utc::now() - chrono::Duration::days(1));
    let exec_to = store::stamp(chrono::Utc::now() + chrono::Duration::days(1));
    let all = w
        .get(&format!(
            "/api/replays/executions?symbol=SPY&from={exec_from}&to={exec_to}&include_live=true"
        ))
        .await
        .1;
    assert_eq!(
        w.get("/api/replays/executions?symbol=SPY&from=2000-01-01T00:00:00Z&to=2099-01-01T00:00:00Z&include_live=true")
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    assert!(
        all["executions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["broker"] == "Schwab" && e["limit_price"] == 12.0)
    );
    assert!(!all.to_string().contains("hidden-"));
    assert_eq!(w.get(&path).await.1, d);
    assert_eq!(w.port.order_calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn ibkr_fill_details_and_drawings_are_snapshotted() {
    use station_core::{Mode, Side};
    let w = world();
    w.set_up().await;
    w.store
        .insert_order(&store::NewOrder {
            strategy: "bot1".into(),
            mode: Mode::Paper,
            version: "v".into(),
            order_ref: "test".into(),
            parent_ref: None,
            session_day: "2026-12-04".into(),
            symbol: "SPY".into(),
            side: Side::Buy,
            shares: 3.,
            order_type: "LMT".into(),
            limit_price: Some(12.),
            stop_price: None,
            est_price: 10.,
        })
        .unwrap();
    let fill = store::Fill {
        mode: Mode::Paper,
        order_ref: "test".into(),
        exec_id: "test-fill".into(),
        symbol: "SPY".into(),
        side: Side::Buy,
        shares: 2.,
        price: 10.,
        commission: 1.,
        filled_at: "2026-12-04T15:00:00.000Z".into(),
    };
    assert_eq!(
        w.store.record_fill(&fill).unwrap(),
        store::FillOutcome::Booked
    );
    assert_eq!(w.store.fills_for_symbol("spy", false).unwrap(), vec![fill]);
    assert_eq!(w.post("/api/drawings",json!({"symbol":"SPY","timeframe":"1D","kind":"level","points":[{"time":"2026-12-04","price":11.}]})).await.0,StatusCode::OK);
    let saved = w.post("/api/replays", sample()).await.1;
    let detail = w.get(&format!("/api/replays/{}", saved["id"])).await.1;
    let e = &detail["executions"][0];
    assert_eq!(e["broker"], "IBKR", "{detail}");
    assert_eq!(e["strategy"], "bot1");
    assert_eq!(e["qty"], 3.);
    assert_eq!(e["filled_qty"], 2.);
    assert!(e["limit_price"].is_null(), "{detail}");
    assert_eq!(e["latest_limit_price"], 12.);
    assert_eq!(e["state"], "PARTIAL FILL");
    assert_eq!(e["commission"], 1.);
    assert_eq!(detail["drawings"][0]["points"][0]["price"], 11.);
    assert_eq!(w.port.order_calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn live_ticks_have_a_hard_cap_and_notes_stay_in_the_window() {
    let w = world();
    w.set_up().await;
    let mut body = sample();
    body["capture_mode"] = json!("live");
    let tick = json!({"at":"2026-12-04T15:00:30Z","price":11.});
    body["ticks"] = json!(vec![tick.clone(); 20_001]);
    assert_eq!(
        w.post("/api/replays", body.clone()).await.0,
        StatusCode::BAD_REQUEST
    );
    body["ticks"] = json!([tick]);
    let (s, saved) = w.post("/api/replays", body).await;
    assert_eq!(s, StatusCode::OK, "{saved}");
    let path = format!("/api/replays/{}", saved["id"]);
    assert_eq!(w.get(&path).await.1["ticks"][0]["price"], 11.);
    for extra in [
        json!({"at_ms":1}),
        json!({"price":-1}),
        json!({"kind":"level"}),
        json!({"text":"bad\u{2066}"}),
        json!({"text":"x".repeat(501)}),
        json!({"author":"ai"}),
        json!({"tag":"other"}),
    ] {
        let mut note = json!({"text":"test","at_ms":1796396400000_i64});
        note.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(
            w.post(&format!("{path}/notes"), note)
                .await
                .0
                .is_client_error()
        );
    }
    assert_eq!(w.get(&path).await.1["notes"], json!([]));
}

#[tokio::test]
async fn execution_time_formats_warnings_and_take_back_rebook() {
    use station_core::{Mode, Side};
    let w = world();
    w.set_up().await;
    for (idx, filled_at) in [
        "2026-12-02T15:00:00+00:00",
        "20261202 10:31:00 US/Eastern",
        "2026-12-02T17:30:00+02:00",
        "2026-12-02T16:00:00Z",
        "not-a-timestamp",
    ]
    .into_iter()
    .enumerate()
    {
        let order_ref = format!("r{idx}");
        w.store
            .insert_order(&store::NewOrder {
                strategy: "bot1".into(),
                mode: Mode::Paper,
                version: "v".into(),
                order_ref: order_ref.clone(),
                parent_ref: None,
                session_day: "2026-12-02".into(),
                symbol: "SPY".into(),
                side: Side::Buy,
                shares: 1.,
                order_type: "MKT".into(),
                limit_price: None,
                stop_price: None,
                est_price: 100.,
            })
            .unwrap();
        assert_eq!(
            w.store
                .record_fill(&store::Fill {
                    mode: Mode::Paper,
                    order_ref,
                    exec_id: format!("ex-{idx}"),
                    symbol: "SPY".into(),
                    side: Side::Buy,
                    shares: 1.,
                    price: 100. + idx as f64,
                    commission: 0.5,
                    filled_at: filled_at.into(),
                })
                .unwrap(),
            store::FillOutcome::Booked
        );
    }
    let res = w
        .get("/api/replays/executions?symbol=SPY&from=2026-12-02T15:00:00.000Z&to=2026-12-02T16:00:00.000Z")
        .await
        .1;
    let execs = res["executions"].as_array().unwrap();
    assert_eq!(execs.len(), 4, "{res}");
    assert_eq!(execs[0]["at"], "2026-12-02T15:00:00.000Z");
    assert_eq!(execs[1]["at"], "2026-12-02T15:30:00.000Z");
    assert_eq!(execs[2]["at"], "2026-12-02T15:31:00.000Z");
    assert_eq!(execs[3]["at"], "2026-12-02T16:00:00.000Z");
    assert!(
        res["warnings"].as_array().unwrap().iter().any(|m| m
            .as_str()
            .unwrap_or_default()
            .contains("unrecognized timestamp")),
        "{res}"
    );
    w.store
        .insert_order(&store::NewOrder {
            strategy: "bot1".into(),
            mode: Mode::Paper,
            version: "v".into(),
            order_ref: "manual-ref".into(),
            parent_ref: None,
            session_day: "2026-12-02".into(),
            symbol: "SPY".into(),
            side: Side::Sell,
            shares: 2.,
            order_type: "MKT".into(),
            limit_price: None,
            stop_price: None,
            est_price: 101.,
        })
        .unwrap();
    assert_eq!(
        w.store
            .record_manual_fill(
                &store::Fill {
                    mode: Mode::Paper,
                    order_ref: "manual-ref".into(),
                    exec_id: "manual-rebook".into(),
                    symbol: "SPY".into(),
                    side: Side::Sell,
                    shares: 2.,
                    price: 101.,
                    commission: 0.5,
                    filled_at: "2026-12-02T15:40:00.000Z".into(),
                },
                "bot1",
                "typo",
                ("manual_fill", "", "typo", "t"),
            )
            .unwrap(),
        store::FillOutcome::Booked
    );
    w.store
        .take_back_manual_fill(Mode::Paper, "manual-rebook", "typo", "jeszie", true)
        .unwrap();
    assert_eq!(
        w.store
            .record_manual_fill(
                &store::Fill {
                    mode: Mode::Paper,
                    order_ref: "manual-ref".into(),
                    exec_id: "manual-rebook".into(),
                    symbol: "SPY".into(),
                    side: Side::Sell,
                    shares: 2.,
                    price: 102.,
                    commission: 0.5,
                    filled_at: "2026-12-02T15:45:00.000Z".into(),
                },
                "bot1",
                "rebook",
                ("manual_fill", "", "rebook", "t"),
            )
            .unwrap(),
        store::FillOutcome::Booked
    );
    let after = w
        .get("/api/replays/executions?symbol=SPY&from=2026-12-02T15:00:00.000Z&to=2026-12-02T16:00:00.000Z")
        .await
        .1;
    assert!(
        after["executions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["price"] == 102.0),
        "{after}"
    );
}

#[tokio::test]
async fn schwab_future_state_and_non_equity_filtering() {
    let w = world();
    w.set_up().await;
    let equity = json!({"orderType":"LIMIT","price":"15","session":"NORMAL","orderLegCollection":[{"instrument":{"symbol":"SPY","assetType":"EQUITY"},"quantity":4,"instruction":"BUY"}]});
    let eq_id = w
        .store
        .schwab_step("place", "…999", "k", "test", &equity.to_string(), None)
        .unwrap();
    w.store
        .schwab_answer(
            eq_id,
            "ok",
            Some(201),
            Some("ord-eq"),
            Some("WORKING"),
            "placed",
        )
        .unwrap();
    w.store.schwab_set_state(eq_id, "ord-eq", "FILLED").unwrap();
    for bad_body in [
        json!({"orderType":"LIMIT","price":"2","orderLegCollection":[{"instrument":{"symbol":"SPY","assetType":"OPTION"},"quantity":1,"instruction":"BUY"}]}),
        json!({"orderType":"NET_DEBIT","price":"1","orderLegCollection":[{"instrument":{"symbol":"SPY","assetType":"EQUITY"},"quantity":1,"instruction":"BUY"},{"instrument":{"symbol":"SPY","assetType":"EQUITY"},"quantity":1,"instruction":"SELL"}]}),
    ] {
        let bid = w
            .store
            .schwab_step("place", "…999", "k", "test", &bad_body.to_string(), None)
            .unwrap();
        w.store
            .schwab_answer(
                bid,
                "ok",
                Some(201),
                Some("ord-bad"),
                Some("WORKING"),
                "placed",
            )
            .unwrap();
    }
    let q_from = store::stamp(chrono::Utc::now() - chrono::Duration::days(1));
    let q_to = store::stamp(chrono::Utc::now() + chrono::Duration::days(1));
    let res = w
        .get(&format!(
            "/api/replays/executions?symbol=SPY&from={q_from}&to={q_to}&include_live=true"
        ))
        .await
        .1;
    let schwab: Vec<_> = res["executions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["broker"] == "Schwab")
        .collect();
    assert_eq!(schwab.len(), 1, "{res}");
    assert_eq!(schwab[0]["state"], "PLACED");
    assert_eq!(schwab[0]["latest_state"], "FILLED");
}

#[tokio::test]
async fn replay_news_resolves_live_and_respects_switches_and_deletions() {
    let w = world();
    w.set_up().await;
    let at = "2026-12-04T15:00:00Z";
    let fixture_now = chrono::DateTime::parse_from_rfc3339("2026-12-04T15:10:00Z")
        .unwrap()
        .with_timezone(&chrono::Utc);
    w.store
        .add_news(
            &[
                store::NewNews {
                    key: "n1",
                    source: "IBKR:BRFG",
                    headline: "Briefing Item",
                    published_at: at,
                    link: Some("https://example.com/1"),
                    symbols: &["SPY".into()],
                    topics: &[],
                },
                store::NewNews {
                    key: "ALPACA|n2",
                    source: "ALPACA",
                    headline: "Alpaca Item",
                    published_at: at,
                    link: Some("https://example.com/2"),
                    symbols: &["SPY".into()],
                    topics: &[],
                },
                store::NewNews {
                    key: "n3",
                    source: "test",
                    headline: "Kept Item",
                    published_at: at,
                    link: Some("https://example.com/3"),
                    symbols: &["SPY".into()],
                    topics: &[],
                },
            ],
            fixture_now,
        )
        .unwrap();
    let id = w.post("/api/replays", sample()).await.1["id"]
        .as_i64()
        .unwrap();
    let (raw, _) = w.store.replay_get(id).unwrap().unwrap();
    let refs: Vec<Value> = serde_json::from_str(&raw.news_json).unwrap();
    assert_eq!(
        refs.len(),
        3,
        "expected NewsRef objects in news_json: {}",
        raw.news_json
    );
    for entry in &refs {
        assert!(entry["id"].as_i64().is_some(), "missing id in {entry}");
        let k = entry["k"].as_str().expect("missing digest k");
        assert_eq!(k.len(), 16, "expected 16-char hex digest: {entry}");
        assert!(
            k.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
            "non-hex digest in {entry}"
        );
    }
    assert!(
        !raw.news_json.contains("ALPACA|n2") && !raw.news_json.contains("\"n1\""),
        "raw news key leaked into news_json: {}",
        raw.news_json
    );

    let d1 = w.get(&format!("/api/replays/{id}")).await.1;
    assert_eq!(d1["news"].as_array().unwrap().len(), 3, "{d1}");

    w.store.set_news_switch("BRFG", false, "jeszie").unwrap();
    let d2 = w.get(&format!("/api/replays/{id}")).await.1;
    let h2: Vec<_> = d2["news"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["headline"].as_str().unwrap())
        .collect();
    assert!(!h2.contains(&"Briefing Item"), "{d2}");
    assert_eq!(h2.len(), 2);

    w.store.delete_news_of("ALPACA").unwrap();
    let d3 = w.get(&format!("/api/replays/{id}")).await.1;
    let h3: Vec<_> = d3["news"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["headline"].as_str().unwrap())
        .collect();
    assert_eq!(h3, vec!["Kept Item"]);
}

#[tokio::test]
async fn validation_covers_tag_filter_note_bar_time_level_400_and_baselines() {
    let w = world();
    w.set_up().await;
    for bad_trade in [0, -1] {
        let mut s = sample();
        s["trade_id"] = json!(bad_trade);
        assert_eq!(w.post("/api/replays", s).await.0, StatusCode::BAD_REQUEST);
    }
    let mut bad_snap = sample();
    bad_snap["bars"][0]["baseline"] =
        json!({"at":"2026-12-04T15:00:30Z","open":10,"high":12,"low":10,"close":11});
    assert_eq!(
        w.post("/api/replays", bad_snap).await.0,
        StatusCode::BAD_REQUEST
    );

    let mut overlap = sample();
    overlap["bar_size"] = json!("5m");
    overlap["ended_at"] = json!("2026-12-04T15:10:00Z");
    overlap["bars"] = json!([
        {"time":"2026-12-04T15:00:00Z","open":10,"high":12,"low":9,"close":11},
        {"time":"2026-12-04T15:01:00Z","open":11,"high":12,"low":10,"close":11}
    ]);
    assert_eq!(
        w.post("/api/replays", overlap).await.0,
        StatusCode::BAD_REQUEST
    );

    let mut early_tick = sample();
    early_tick["capture_mode"] = json!("live");
    early_tick["started_at"] = json!("2026-12-04T14:58:00Z");
    early_tick["ticks"] = json!([{"at":"2026-12-04T14:59:00Z","price":10}]);
    assert_eq!(
        w.post("/api/replays", early_tick).await.0,
        StatusCode::BAD_REQUEST
    );

    let mut live_with_base = sample();
    live_with_base["capture_mode"] = json!("live");
    live_with_base["bars"][0]["baseline"] =
        json!({"at":"2026-12-04T15:00:20Z","open":10,"high":13,"low":10,"close":11,"volume":0});
    live_with_base["ticks"] = json!([{"at":"2026-12-04T15:00:30Z","price":12}]);
    let (st, created) = w.post("/api/replays", live_with_base).await;
    assert_eq!(st, StatusCode::OK, "{created}");
    let id = created["id"].as_i64().unwrap();

    let empty_tag = w.get("/api/replays?tag=").await.1;
    assert_eq!(
        empty_tag["replays"].as_array().unwrap().len(),
        1,
        "{empty_tag}"
    );
    assert_eq!(empty_tag["replays"][0]["bar_count"], 1);
    assert_eq!(empty_tag["replays"][0]["tick_count"], 1);
    assert_eq!(empty_tag["replays"][0]["brokers"], json!([]));

    let notes_url = format!("/api/replays/{id}/notes");
    assert_eq!(
        w.post(
            &notes_url,
            json!({"text":"bad bar time","at_ms":1796396400000_i64,"bar_time":"2026-12-04T16:00:00Z"})
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let (_, note) = w
        .post(
            &notes_url,
            json!({"text":"Lvl","at_ms":1796396400000_i64,"kind":"level","price":10}),
        )
        .await;
    let nid = note["id"].as_i64().unwrap();
    assert_eq!(
        w.post(
            &format!("{notes_url}/{nid}"),
            json!({"text":"Lvl","price":null})
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn calendar_bucket_spacing_effective_end_and_subsecond_validation() {
    let w = world();
    w.set_up().await;

    // 1M: cross-month (Dec 16 -> Jan 2, < 25 days) accepted; same-month rejected.
    let mut cross_month = sample();
    cross_month["bar_size"] = json!("1M");
    cross_month["started_at"] = json!("2026-12-16T05:00:00Z");
    cross_month["ended_at"] = json!("2027-01-03T05:00:00Z");
    cross_month["bars"] = json!([
        {"time":"2026-12-16T05:00:00Z","open":10,"high":12,"low":9,"close":11},
        {"time":"2027-01-02T05:00:00Z","open":11,"high":13,"low":10,"close":12}
    ]);
    assert_eq!(w.post("/api/replays", cross_month).await.0, StatusCode::OK);

    let mut same_month = sample();
    same_month["bar_size"] = json!("1M");
    same_month["started_at"] = json!("2026-12-16T05:00:00Z");
    same_month["ended_at"] = json!("2026-12-21T05:00:00Z");
    same_month["bars"] = json!([
        {"time":"2026-12-16T05:00:00Z","open":10,"high":12,"low":9,"close":11},
        {"time":"2026-12-20T05:00:00Z","open":11,"high":13,"low":10,"close":12}
    ]);
    assert_eq!(
        w.post("/api/replays", same_month).await.0,
        StatusCode::BAD_REQUEST
    );

    // 1W: Friday -> Tuesday (< 5 days, Mon-anchored cross-week) accepted; Monday -> Thursday rejected.
    let mut cross_week = sample();
    cross_week["bar_size"] = json!("1W");
    cross_week["started_at"] = json!("2026-12-04T05:00:00Z");
    cross_week["ended_at"] = json!("2026-12-09T05:00:00Z");
    cross_week["bars"] = json!([
        {"time":"2026-12-04T05:00:00Z","open":10,"high":12,"low":9,"close":11},
        {"time":"2026-12-08T05:00:00Z","open":11,"high":13,"low":10,"close":12}
    ]);
    assert_eq!(w.post("/api/replays", cross_week).await.0, StatusCode::OK);

    let mut same_week = sample();
    same_week["bar_size"] = json!("1W");
    same_week["started_at"] = json!("2026-12-07T05:00:00Z");
    same_week["ended_at"] = json!("2026-12-11T05:00:00Z");
    same_week["bars"] = json!([
        {"time":"2026-12-07T05:00:00Z","open":10,"high":12,"low":9,"close":11},
        {"time":"2026-12-10T05:00:00Z","open":11,"high":13,"low":10,"close":12}
    ]);
    assert_eq!(
        w.post("/api/replays", same_week).await.0,
        StatusCode::BAD_REQUEST
    );

    // 1h: 09:00 -> 09:30 NY partial session step (30m) accepted; 15m step rejected.
    let mut half_hour = sample();
    half_hour["bar_size"] = json!("1h");
    half_hour["started_at"] = json!("2026-12-04T14:00:00Z");
    half_hour["ended_at"] = json!("2026-12-04T15:30:00Z");
    half_hour["bars"] = json!([
        {"time":"2026-12-04T14:00:00Z","open":10,"high":12,"low":9,"close":11},
        {"time":"2026-12-04T14:30:00Z","open":11,"high":13,"low":10,"close":12}
    ]);
    assert_eq!(w.post("/api/replays", half_hour).await.0, StatusCode::OK);

    let mut quarter_hour = sample();
    quarter_hour["bar_size"] = json!("1h");
    quarter_hour["started_at"] = json!("2026-12-04T14:00:00Z");
    quarter_hour["ended_at"] = json!("2026-12-04T15:00:00Z");
    quarter_hour["bars"] = json!([
        {"time":"2026-12-04T14:00:00Z","open":10,"high":12,"low":9,"close":11},
        {"time":"2026-12-04T14:15:00Z","open":11,"high":13,"low":10,"close":12}
    ]);
    assert_eq!(
        w.post("/api/replays", quarter_hour).await.0,
        StatusCode::BAD_REQUEST
    );

    // Sub-second (900ms) spacing on 1m bars is rejected (< 60_000ms).
    let mut subsec = sample();
    subsec["ended_at"] = json!("2026-12-04T15:02:00Z");
    subsec["bars"] = json!([
        {"time":"2026-12-04T15:00:00.000Z","open":10,"high":12,"low":9,"close":11},
        {"time":"2026-12-04T15:00:00.900Z","open":11,"high":13,"low":10,"close":12}
    ]);
    assert_eq!(
        w.post("/api/replays", subsec).await.0,
        StatusCode::BAD_REQUEST
    );

    // baseline.at >= effective_end (14:30 next bar start on 1h partial bar) rejected.
    let mut bad_base = sample();
    bad_base["capture_mode"] = json!("live");
    bad_base["bar_size"] = json!("1h");
    bad_base["started_at"] = json!("2026-12-04T14:00:00Z");
    bad_base["ended_at"] = json!("2026-12-04T15:30:00Z");
    bad_base["bars"] = json!([
        {
            "time":"2026-12-04T14:00:00Z","open":10,"high":12,"low":9,"close":11,"volume":100,
            "baseline":{"at":"2026-12-04T14:30:00Z","open":10,"high":12,"low":9,"close":11,"volume":50}
        },
        {"time":"2026-12-04T14:30:00Z","open":11,"high":13,"low":10,"close":12,"volume":100}
    ]);
    assert_eq!(
        w.post("/api/replays", bad_base).await.0,
        StatusCode::BAD_REQUEST
    );

    // Live tick in inter-bar gap (between 15:01 and 15:05 on 1m bars) rejected.
    let mut gap_tick = sample();
    gap_tick["capture_mode"] = json!("live");
    gap_tick["started_at"] = json!("2026-12-04T15:00:00Z");
    gap_tick["ended_at"] = json!("2026-12-04T15:06:00Z");
    gap_tick["bars"] = json!([
        {"time":"2026-12-04T15:00:00Z","open":10,"high":12,"low":9,"close":11,"volume":10},
        {"time":"2026-12-04T15:05:00Z","open":11,"high":13,"low":10,"close":12,"volume":10}
    ]);
    gap_tick["ticks"] = json!([{"at":"2026-12-04T15:02:00Z","price":11.5}]);
    assert_eq!(
        w.post("/api/replays", gap_tick).await.0,
        StatusCode::BAD_REQUEST
    );

    // Millisecond-equal ticks formatted in different timezone representations dedup cleanly.
    let mut dup_ticks = sample();
    dup_ticks["capture_mode"] = json!("live");
    dup_ticks["ticks"] = json!([
        {"at":"2026-12-04T15:00:10+00:00","price":11.25,"volume":0},
        {"at":"2026-12-04T15:00:10.000Z","price":11.25,"volume":0}
    ]);
    let (st, created) = w.post("/api/replays", dup_ticks).await;
    assert_eq!(st, StatusCode::OK, "{created}");
    let loaded = w.get(&format!("/api/replays/{}", created["id"])).await.1;
    assert_eq!(loaded["ticks"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn tradelog_emits_normalized_replay_bounds_and_null_for_unparseable() {
    let w = world();
    w.set_up().await;
    for (ord_ref, exec_id, side, shares, price, filled_at) in [
        (
            "tl-ord-buy",
            "tl-e1",
            station_core::Side::Buy,
            1.,
            10.,
            "20261204 09:30:05 US/Eastern",
        ),
        (
            "tl-ord-buy",
            "tl-e2",
            station_core::Side::Buy,
            1.,
            11.,
            "2026-12-04T09:29:00-05:00",
        ),
        (
            "tl-ord-sell",
            "tl-x1",
            station_core::Side::Sell,
            2.,
            12.,
            "2026-12-04T15:00:00Z",
        ),
        (
            "tl-bad-buy",
            "tl-bad-e",
            station_core::Side::Buy,
            1.,
            10.,
            "not-a-timestamp",
        ),
        (
            "tl-bad-sell",
            "tl-bad-x",
            station_core::Side::Sell,
            1.,
            12.,
            "2026-12-04T15:00:00Z",
        ),
    ] {
        if exec_id != "tl-e2" {
            w.store
                .insert_order(&store::NewOrder {
                    strategy: "bot1".into(),
                    mode: station_core::Mode::Paper,
                    version: "v".into(),
                    order_ref: ord_ref.into(),
                    parent_ref: None,
                    session_day: "2026-12-04".into(),
                    symbol: "SPY".into(),
                    side,
                    shares: if ord_ref.starts_with("tl-ord") {
                        2.
                    } else {
                        1.
                    },
                    order_type: "MKT".into(),
                    limit_price: None,
                    stop_price: None,
                    est_price: price,
                })
                .unwrap();
        }
        assert_eq!(
            w.store
                .record_manual_fill(
                    &store::Fill {
                        mode: station_core::Mode::Paper,
                        order_ref: ord_ref.into(),
                        exec_id: exec_id.into(),
                        symbol: "SPY".into(),
                        side,
                        shares,
                        price,
                        commission: 0.5,
                        filled_at: filled_at.into(),
                    },
                    "bot1",
                    "test",
                    ("manual_fill", "", "test", "t"),
                )
                .unwrap(),
            store::FillOutcome::Booked
        );
    }
    let id_of = |eid: &str| {
        w.store
            .query_json("SELECT id FROM fills WHERE exec_id = ?1", &[&eid])
            .unwrap()[0]["id"]
            .as_i64()
            .unwrap()
    };
    let good_id = w
        .store
        .trade_log_add(
            &[id_of("tl-e1"), id_of("tl-e2")],
            &[id_of("tl-x1")],
            None,
            "jeszie",
        )
        .unwrap();
    let bad_id = w
        .store
        .trade_log_add(&[id_of("tl-bad-e")], &[id_of("tl-bad-x")], None, "jeszie")
        .unwrap();

    let (st, res) = w.get("/api/tradelog").await;
    assert_eq!(st, StatusCode::OK, "{res}");
    let rows = res["rows"].as_array().unwrap();
    let good = rows.iter().find(|r| r["id"] == good_id).expect("good row");
    assert_eq!(good["replay_from"], "2026-12-04T14:29:00.000Z");
    assert_eq!(good["replay_to"], "2026-12-04T15:00:00.000Z");
    let bad = rows.iter().find(|r| r["id"] == bad_id).expect("bad row");
    assert_eq!(bad["entry_at"], "not-a-timestamp");
    assert_eq!(bad["replay_from"], Value::Null);
    assert_eq!(bad["replay_to"], Value::Null);
}

#[tokio::test]
async fn persists_execution_warnings_and_truncation_and_rejects_reused_news_rowid() {
    let w = world();
    w.set_up().await;

    let now = chrono::Utc::now();
    let start_t = store::stamp(now - chrono::Duration::seconds(60));
    let fill_t = store::stamp(now);
    let end_t = store::stamp(now + chrono::Duration::seconds(60));

    // Insert 2,001 valid paper fills in the replay window + 1 malformed Schwab order body.
    w.store
        .insert_order(&store::NewOrder {
            strategy: "bot1".into(),
            mode: station_core::Mode::Paper,
            version: "v".into(),
            order_ref: "bulk-ord".into(),
            parent_ref: None,
            session_day: now.format("%Y-%m-%d").to_string(),
            symbol: "SPY".into(),
            side: station_core::Side::Buy,
            shares: 2001.,
            order_type: "MKT".into(),
            limit_price: None,
            stop_price: None,
            est_price: 10.,
        })
        .unwrap();
    for i in 0..2001usize {
        assert_eq!(
            w.store
                .record_manual_fill(
                    &store::Fill {
                        mode: station_core::Mode::Paper,
                        order_ref: "bulk-ord".into(),
                        exec_id: format!("bulk-{i}"),
                        symbol: "SPY".into(),
                        side: station_core::Side::Buy,
                        shares: 1.,
                        price: 10.,
                        commission: 0.,
                        filled_at: fill_t.clone(),
                    },
                    "bot1",
                    "test",
                    ("manual_fill", "", "test", "t"),
                )
                .unwrap(),
            store::FillOutcome::Booked
        );
    }
    let bad_schwab = w
        .store
        .schwab_step("place", "…999", "k", "test", "not-json", None)
        .unwrap();
    w.store
        .schwab_answer(
            bad_schwab,
            "ok",
            Some(201),
            Some("ord-broken"),
            Some("WORKING"),
            "placed",
        )
        .unwrap();

    // Seed two news items within the replay window; delete the second (ALPACA, highest id) so SQLite reuses its rowid.
    w.store
        .add_news(
            &[
                store::NewNews {
                    key: "orig-keep",
                    source: "test",
                    headline: "Original Keep",
                    published_at: &fill_t,
                    link: None,
                    symbols: &["SPY".into()],
                    topics: &[],
                },
                store::NewNews {
                    key: "ALPACA|orig-del",
                    source: "ALPACA",
                    headline: "Deleted Item",
                    published_at: &fill_t,
                    link: None,
                    symbols: &["SPY".into()],
                    topics: &[],
                },
            ],
            now,
        )
        .unwrap();
    let del_id = w
        .store
        .query_json(
            "SELECT id FROM news_items WHERE key = 'ALPACA|orig-del'",
            &[],
        )
        .unwrap()[0]["id"]
        .as_i64()
        .unwrap();

    let req = json!({
        "symbol":"SPY",
        "capture_mode":"snapshot",
        "started_at":start_t,
        "ended_at":end_t,
        "bars":[{"time":start_t,"open":10,"high":12,"low":9,"close":11}]
    });
    let (st, created) = w.post("/api/replays", req).await;
    assert_eq!(st, StatusCode::OK, "{created}");
    assert_eq!(created["executions_truncated"], true);
    let warn_post = created["warnings"].as_array().unwrap();
    assert!(
        warn_post
            .iter()
            .any(|w| w.as_str().unwrap_or_default().contains("truncated")),
        "{created}"
    );
    assert!(
        warn_post
            .iter()
            .any(|w| w.as_str().unwrap_or_default().contains("Schwab")),
        "{created}"
    );

    // Delete highest row and add a new item so SQLite reuses del_id with a different key.
    w.store.delete_news_of("ALPACA").unwrap();
    w.store
        .add_news(
            &[store::NewNews {
                key: "reused-different-key",
                source: "test",
                headline: "Impostor News",
                published_at: &fill_t,
                link: None,
                symbols: &["SPY".into()],
                topics: &[],
            }],
            now,
        )
        .unwrap();
    let reused_id = w
        .store
        .query_json(
            "SELECT id FROM news_items WHERE key = 'reused-different-key'",
            &[],
        )
        .unwrap()[0]["id"]
        .as_i64()
        .unwrap();
    assert_eq!(reused_id, del_id, "expected SQLite rowid reuse");

    let id = created["id"].as_i64().unwrap();
    let (gst, detail) = w.get(&format!("/api/replays/{id}")).await;
    assert_eq!(gst, StatusCode::OK, "{detail}");
    assert_eq!(detail["executions_truncated"], true);
    assert_eq!(detail["warnings"], created["warnings"]);
    assert_eq!(detail["executions"].as_array().unwrap().len(), 2000);
    let headlines: Vec<_> = detail["news"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["headline"].as_str().unwrap())
        .collect();
    assert_eq!(headlines, vec!["Original Keep"], "{detail}");
}

#[tokio::test]
async fn live_quiet_tail_past_bar_end_retains_events_without_gap_bars() {
    use station_core::{Mode, Side};
    let w = world();
    w.set_up().await;
    let now = chrono::DateTime::parse_from_rfc3339("2026-12-04T15:10:00Z")
        .unwrap()
        .with_timezone(&chrono::Utc);
    w.store
        .insert_order(&store::NewOrder {
            strategy: "bot1".into(),
            mode: Mode::Paper,
            version: "v".into(),
            order_ref: "tail-ord".into(),
            parent_ref: None,
            session_day: "2026-12-04".into(),
            symbol: "SPY".into(),
            side: Side::Buy,
            shares: 1.,
            order_type: "MKT".into(),
            limit_price: None,
            stop_price: None,
            est_price: 10.,
        })
        .unwrap();
    let tail_at = "2026-12-04T15:03:15.000Z";
    assert_eq!(
        w.store
            .record_fill(&store::Fill {
                mode: Mode::Paper,
                order_ref: "tail-ord".into(),
                exec_id: "tail-f1".into(),
                symbol: "SPY".into(),
                side: Side::Buy,
                shares: 1.,
                price: 10.5,
                commission: 0.5,
                filled_at: tail_at.into(),
            })
            .unwrap(),
        store::FillOutcome::Booked
    );
    w.store
        .add_news(
            &[store::NewNews {
                key: "tail-news",
                source: "test",
                headline: "Quiet Tail Alert",
                published_at: "2026-12-04T15:04:00.000Z",
                link: None,
                symbols: &["SPY".into()],
                topics: &[],
            }],
            now,
        )
        .unwrap();
    let req = json!({
        "symbol": "SPY",
        "capture_mode": "live",
        "bar_size": "1m",
        "started_at": "2026-12-04T15:00:00.000Z",
        "ended_at": "2026-12-04T15:05:30.000Z",
        "bars": [{"time": "2026-12-04T15:00:00.000Z", "open": 10, "high": 12, "low": 9, "close": 11, "volume": 100}],
        "ticks": []
    });
    let (st, created) = w.post("/api/replays", req).await;
    assert_eq!(st, StatusCode::OK, "{created}");
    let id = created["id"].as_i64().unwrap();
    let (gst, detail) = w.get(&format!("/api/replays/{id}")).await;
    assert_eq!(gst, StatusCode::OK, "{detail}");
    assert_eq!(detail["ended_at"], "2026-12-04T15:05:30.000Z");
    assert_eq!(detail["bars"].as_array().unwrap().len(), 1);
    assert_eq!(detail["executions"].as_array().unwrap().len(), 1);
    assert_eq!(detail["news"][0]["headline"], "Quiet Tail Alert");
    let tail_ms = chrono::DateTime::parse_from_rfc3339("2026-12-04T15:04:30.000Z")
        .unwrap()
        .timestamp_millis();
    let (nst, _) = w
        .post(
            &format!("/api/replays/{id}/notes"),
            json!({"at_ms": tail_ms, "bar_time": "2026-12-04T15:00:00.000Z", "text": "Wait in tail"}),
        )
        .await;
    assert_eq!(nst, StatusCode::OK);
}

#[tokio::test]
async fn ibkr_partial_fills_and_limit_modifications_do_not_leak_pre_reveal() {
    use station_core::{Mode, Side};
    let w = world();
    w.set_up().await;
    w.store
        .insert_order(&store::NewOrder {
            strategy: "bot1".into(),
            mode: Mode::Paper,
            version: "v".into(),
            order_ref: "lmt-mod".into(),
            parent_ref: None,
            session_day: "2026-12-04".into(),
            symbol: "SPY".into(),
            side: Side::Buy,
            shares: 10.,
            order_type: "LMT".into(),
            limit_price: Some(100.),
            stop_price: None,
            est_price: 100.,
        })
        .unwrap();
    for (eid, sh, at) in [
        ("f-part1", 2., "2026-12-04T15:00:05.000Z"),
        ("f-part2", 8., "2026-12-04T15:00:45.000Z"),
    ] {
        assert_eq!(
            w.store
                .record_fill(&store::Fill {
                    mode: Mode::Paper,
                    order_ref: "lmt-mod".into(),
                    exec_id: eid.into(),
                    symbol: "SPY".into(),
                    side: Side::Buy,
                    shares: sh,
                    price: 99.5,
                    commission: 1.,
                    filled_at: at.into(),
                })
                .unwrap(),
            store::FillOutcome::Booked
        );
    }
    w.store
        .set_limit_price(Mode::Paper, "lmt-mod", 101., "raised limit")
        .unwrap();
    let (_, created) = w.post("/api/replays", sample()).await;
    let id = created["id"].as_i64().unwrap();
    let detail = w.get(&format!("/api/replays/{id}")).await.1;
    let execs = detail["executions"].as_array().unwrap();
    assert_eq!(execs.len(), 2, "{detail}");
    assert_eq!(execs[0]["state"], "PARTIAL FILL");
    assert_eq!(execs[1]["state"], "FILLED");
    for row in execs {
        assert!(row["limit_price"].is_null(), "{row}");
        assert_eq!(row["latest_limit_price"], 101.);
    }
}

#[tokio::test]
async fn news_content_digest_rejects_same_key_headline_revisions() {
    let w = world();
    w.set_up().await;
    let now = chrono::DateTime::parse_from_rfc3339("2026-12-04T15:10:00Z")
        .unwrap()
        .with_timezone(&chrono::Utc);
    w.store
        .add_news(
            &[
                store::NewNews {
                    key: "sec-rev",
                    source: "SEC",
                    headline: "Initial 8-K",
                    published_at: "2026-12-04T15:00:00.000Z",
                    link: Some("https://example.com/1"),
                    symbols: &["SPY".into()],
                    topics: &[],
                },
                store::NewNews {
                    key: "keep-same",
                    source: "test",
                    headline: "Unchanged Headline",
                    published_at: "2026-12-04T15:00:10.000Z",
                    link: None,
                    symbols: &["SPY".into()],
                    topics: &[],
                },
            ],
            now,
        )
        .unwrap();
    let (st, created) = w.post("/api/replays", sample()).await;
    assert_eq!(st, StatusCode::OK, "{created}");
    assert!(
        w.store
            .set_news_headline("sec-rev", "Revised Later Headline")
            .unwrap()
    );
    let detail = w.get(&format!("/api/replays/{}", created["id"])).await.1;
    let headlines: Vec<_> = detail["news"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["headline"].as_str().unwrap())
        .collect();
    assert_eq!(headlines, vec!["Unchanged Headline"], "{detail}");
}

#[tokio::test]
async fn tradelog_bounds_reject_replaced_rowid_and_accept_identical_rebook() {
    use station_core::{Mode, Side};
    let w = world();
    w.set_up().await;
    for (ord, sym, px, t) in [
        ("ord-e1", "SPY", 10., "2026-12-04T14:30:00Z"),
        ("ord-x1", "SPY", 11., "2026-12-04T14:40:00Z"),
        ("ord-other", "QQQ", 50., "2026-12-04T16:00:00Z"),
    ] {
        w.store
            .insert_order(&store::NewOrder {
                strategy: "bot1".into(),
                mode: Mode::Paper,
                version: "v".into(),
                order_ref: ord.into(),
                parent_ref: None,
                session_day: "2026-12-04".into(),
                symbol: sym.into(),
                side: if ord == "ord-x1" {
                    Side::Sell
                } else {
                    Side::Buy
                },
                shares: 2.,
                order_type: "MKT".into(),
                limit_price: None,
                stop_price: None,
                est_price: px,
            })
            .unwrap();
        let eid = if ord == "ord-e1" {
            "manual-e1"
        } else if ord == "ord-x1" {
            "manual-x1"
        } else {
            continue;
        };
        assert_eq!(
            w.store
                .record_manual_fill(
                    &store::Fill {
                        mode: Mode::Paper,
                        order_ref: ord.into(),
                        exec_id: eid.into(),
                        symbol: sym.into(),
                        side: if ord == "ord-x1" {
                            Side::Sell
                        } else {
                            Side::Buy
                        },
                        shares: 2.,
                        price: px,
                        commission: 0.,
                        filled_at: t.into(),
                    },
                    "bot1",
                    "entry",
                    ("manual_fill", "", "entry", "t"),
                )
                .unwrap(),
            store::FillOutcome::Booked
        );
    }
    let fill_id = |eid: &str| {
        w.store
            .query_json("SELECT id FROM fills WHERE exec_id = ?1", &[&eid])
            .unwrap()[0]["id"]
            .as_i64()
            .unwrap()
    };
    let e_id = fill_id("manual-e1");
    let x_id = fill_id("manual-x1");
    let tid = w
        .store
        .trade_log_add(&[e_id], &[x_id], None, "jeszie")
        .unwrap();

    // Take back highest fill (manual-x1) and book an unrelated QQQ fill that reuses x_id.
    w.store
        .take_back_manual_fill(Mode::Paper, "manual-x1", "mistake", "jeszie", true)
        .unwrap();
    assert_eq!(
        w.store
            .record_manual_fill(
                &store::Fill {
                    mode: Mode::Paper,
                    order_ref: "ord-other".into(),
                    exec_id: "manual-qqq".into(),
                    symbol: "QQQ".into(),
                    side: Side::Buy,
                    shares: 2.,
                    price: 50.,
                    commission: 0.,
                    filled_at: "2026-12-04T16:00:00Z".into(),
                },
                "bot1",
                "other",
                ("manual_fill", "", "other", "t"),
            )
            .unwrap(),
        store::FillOutcome::Booked
    );
    assert_eq!(fill_id("manual-qqq"), x_id, "expected fills.id rowid reuse");
    let (_, list1) = w.get("/api/tradelog").await;
    let row1 = list1["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == tid)
        .unwrap();
    assert!(row1["replay_from"].is_null(), "{row1}");
    assert!(row1["replay_to"].is_null(), "{row1}");

    // Take back impostor QQQ fill and rebook matching SPY exit reusing x_id.
    w.store
        .take_back_manual_fill(Mode::Paper, "manual-qqq", "undo", "jeszie", true)
        .unwrap();
    assert_eq!(
        w.store
            .record_manual_fill(
                &store::Fill {
                    mode: Mode::Paper,
                    order_ref: "ord-x1".into(),
                    exec_id: "manual-x1-rebook".into(),
                    symbol: "SPY".into(),
                    side: Side::Sell,
                    shares: 2.,
                    price: 11.,
                    commission: 0.,
                    filled_at: "2026-12-04T14:40:00Z".into(),
                },
                "bot1",
                "rebook",
                ("manual_fill", "", "rebook", "t"),
            )
            .unwrap(),
        store::FillOutcome::Booked
    );
    assert_eq!(fill_id("manual-x1-rebook"), x_id);
    let (_, list2) = w.get("/api/tradelog").await;
    let row2 = list2["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == tid)
        .unwrap();
    assert_eq!(row2["replay_from"], "2026-12-04T14:30:00.000Z");
    assert_eq!(row2["replay_to"], "2026-12-04T14:40:00.000Z");
}

#[tokio::test]
async fn create_rejects_ticks_at_or_before_baseline_and_excess_cumulative_tick_volume() {
    let w = world();
    w.set_up().await;

    let mut at_base = sample();
    at_base["capture_mode"] = json!("live");
    at_base["bars"] = json!([{
        "time": "2026-12-04T15:00:00Z",
        "open": 10, "high": 12, "low": 9, "close": 11, "volume": 10,
        "baseline": {"at": "2026-12-04T15:00:10Z", "open": 10, "high": 11, "low": 9.5, "close": 10.5, "volume": 4}
    }]);
    at_base["ticks"] = json!([{"at": "2026-12-04T15:00:10Z", "price": 10.8, "volume": 1}]);
    assert_eq!(
        w.post("/api/replays", at_base.clone()).await.0,
        StatusCode::BAD_REQUEST
    );

    at_base["ticks"] = json!([{"at": "2026-12-04T15:00:09Z", "price": 10.8, "volume": 1}]);
    assert_eq!(
        w.post("/api/replays", at_base.clone()).await.0,
        StatusCode::BAD_REQUEST
    );

    // Two identical non-zero ticks summing + baseline past bar.volume = 10 -> 4 + 4 + 4 = 12 > 10.
    at_base["ticks"] = json!([
        {"at": "2026-12-04T15:00:11Z", "price": 11.0, "volume": 4},
        {"at": "2026-12-04T15:00:11Z", "price": 11.0, "volume": 4}
    ]);
    assert_eq!(
        w.post("/api/replays", at_base.clone()).await.0,
        StatusCode::BAD_REQUEST
    );

    at_base["ticks"] = json!([
        {"at": "2026-12-04T15:00:11Z", "price": 11.0, "volume": 3},
        {"at": "2026-12-04T15:00:12Z", "price": 11.2, "volume": 3}
    ]);
    assert_eq!(w.post("/api/replays", at_base).await.0, StatusCode::OK);
}

#[tokio::test]
async fn api_responses_carry_fresh_station_now_header_and_reverse_ibkr_fills_sort_chronologically()
{
    use station_core::{Mode, Side};
    let w = world();
    w.set_up().await;

    let cookie = w.cookie.lock().unwrap().clone();
    let req = common::request("GET", "/api/replays", None, cookie);
    let res = web::router(w.app.clone()).oneshot(req).await.unwrap();
    let now_hdr = res
        .headers()
        .get("x-station-now-ms")
        .expect("x-station-now-ms header on /api/*")
        .to_str()
        .unwrap()
        .parse::<i64>()
        .unwrap();
    assert!(now_hdr > 1_700_000_000_000);

    // Record later timestamp fill BEFORE earlier timestamp fill and raise limit in between.
    w.store
        .insert_order(&store::NewOrder {
            strategy: "bot1".into(),
            mode: Mode::Paper,
            version: "v".into(),
            order_ref: "rev-ord".into(),
            parent_ref: None,
            session_day: "2026-12-04".into(),
            symbol: "SPY".into(),
            side: Side::Buy,
            shares: 10.,
            order_type: "LMT".into(),
            limit_price: Some(100.),
            stop_price: None,
            est_price: 100.,
        })
        .unwrap();
    w.store
        .record_fill(&store::Fill {
            mode: Mode::Paper,
            order_ref: "rev-ord".into(),
            exec_id: "rev-late".into(),
            symbol: "SPY".into(),
            side: Side::Buy,
            shares: 8.,
            price: 99.5,
            commission: 1.,
            filled_at: "2026-12-04T15:00:45.000Z".into(),
        })
        .unwrap();
    w.store
        .set_limit_price(Mode::Paper, "rev-ord", 101., "raised mid-order")
        .unwrap();
    w.store
        .record_fill(&store::Fill {
            mode: Mode::Paper,
            order_ref: "rev-ord".into(),
            exec_id: "rev-early".into(),
            symbol: "SPY".into(),
            side: Side::Buy,
            shares: 2.,
            price: 99.5,
            commission: 1.,
            filled_at: "2026-12-04T15:00:05.000Z".into(),
        })
        .unwrap();

    let (_, created) = w.post("/api/replays", sample()).await;
    let detail = w.get(&format!("/api/replays/{}", created["id"])).await.1;
    let execs = detail["executions"].as_array().unwrap();
    assert_eq!(execs.len(), 2, "{detail}");
    assert_eq!(execs[0]["at"], "2026-12-04T15:00:05.000Z");
    assert_eq!(execs[0]["state"], "PARTIAL FILL");
    assert_eq!(execs[1]["at"], "2026-12-04T15:00:45.000Z");
    assert_eq!(execs[1]["state"], "FILLED");
    for row in execs {
        assert!(row["limit_price"].is_null(), "{row}");
        assert_eq!(row["latest_limit_price"], 101.);
    }
}

#[tokio::test]
async fn tradelog_bounds_reject_multi_exit_constituent_time_change_with_mixed_formats() {
    use station_core::{Mode, Side};
    let w = world();
    w.set_up().await;
    for (ord, side, sh, px) in [
        ("me-e1", Side::Buy, 2., 10.),
        ("me-x1", Side::Sell, 1., 11.),
        ("me-x2", Side::Sell, 2., 11.),
    ] {
        w.store
            .insert_order(&store::NewOrder {
                strategy: "bot1".into(),
                mode: Mode::Paper,
                version: "v".into(),
                order_ref: ord.into(),
                parent_ref: None,
                session_day: "2026-12-04".into(),
                symbol: "SPY".into(),
                side,
                shares: sh,
                order_type: "MKT".into(),
                limit_price: None,
                stop_price: None,
                est_price: px,
            })
            .unwrap();
    }
    w.store
        .record_fill(&store::Fill {
            mode: Mode::Paper,
            order_ref: "me-e1".into(),
            exec_id: "me-e1-f".into(),
            symbol: "SPY".into(),
            side: Side::Buy,
            shares: 2.,
            price: 10.,
            commission: 0.,
            filled_at: "2026-12-04T14:30:00Z".into(),
        })
        .unwrap();
    w.store
        .record_fill(&store::Fill {
            mode: Mode::Paper,
            order_ref: "me-x1".into(),
            exec_id: "me-x1-f".into(),
            symbol: "SPY".into(),
            side: Side::Sell,
            shares: 1.,
            price: 11.,
            commission: 0.,
            filled_at: "20261204 10:00:00 US/Eastern".into(),
        })
        .unwrap();
    w.store
        .record_manual_fill(
            &store::Fill {
                mode: Mode::Paper,
                order_ref: "me-x2".into(),
                exec_id: "manual-me-x2".into(),
                symbol: "SPY".into(),
                side: Side::Sell,
                shares: 1.,
                price: 11.,
                commission: 0.,
                filled_at: "2026-12-04T15:10:00+00:00".into(),
            },
            "bot1",
            "exit2",
            ("manual_fill", "", "exit2", "t"),
        )
        .unwrap();
    let fid = |eid: &str| {
        w.store
            .query_json("SELECT id FROM fills WHERE exec_id = ?1", &[&eid])
            .unwrap()[0]["id"]
            .as_i64()
            .unwrap()
    };
    let e_id = fid("me-e1-f");
    let x1_id = fid("me-x1-f");
    let x2_id = fid("manual-me-x2");
    let tid = w
        .store
        .trade_log_add(&[e_id], &[x1_id, x2_id], None, "jeszie")
        .unwrap();

    let (_, res1) = w.get("/api/tradelog").await;
    let r1 = res1["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == tid)
        .unwrap();
    assert_eq!(r1["replay_to"], "2026-12-04T15:10:00.000Z");

    // Take back manual-me-x2 and rebook at 15:30+00:00 (same price/shares/fee, compact x1 still wins string max exit_at!).
    w.store
        .take_back_manual_fill(Mode::Paper, "manual-me-x2", "edit time", "jeszie", true)
        .unwrap();
    w.store
        .record_manual_fill(
            &store::Fill {
                mode: Mode::Paper,
                order_ref: "me-x2".into(),
                exec_id: "manual-me-x2-later".into(),
                symbol: "SPY".into(),
                side: Side::Sell,
                shares: 1.,
                price: 11.,
                commission: 0.,
                filled_at: "2026-12-04T15:30:00+00:00".into(),
            },
            "bot1",
            "later",
            ("manual_fill", "", "later", "t"),
        )
        .unwrap();
    assert_eq!(fid("manual-me-x2-later"), x2_id);
    let (_, res2) = w.get("/api/tradelog").await;
    let r2 = res2["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == tid)
        .unwrap();
    assert!(r2["replay_from"].is_null(), "{r2}");
    assert!(r2["replay_to"].is_null(), "{r2}");
}

const HISTORY: &str = "/api/replays/history";

/// 18:00 New York the evening before a summer session date.
fn session_open(date: u32) -> i64 {
    (jzhistory::days_from_date(date) - 1) * 86_400 + 22 * 3600
}

/// Every minute of each session, one tick up a minute; the price steps up 100 ticks at 9:30.
fn minutes(dates: &[u32], tick: f64, base: f64, contract: &str) -> Vec<jzhistory::SourceBar> {
    dates
        .iter()
        .flat_map(|date| {
            let open_utc = session_open(*date);
            (0..1380).map(move |m| {
                let p = base + tick * f64::from(m % 7 + if m >= 930 { 100 } else { 0 });
                jzhistory::SourceBar {
                    date: *date,
                    open_utc,
                    time: open_utc + i64::from(m) * 60,
                    ohlc: [p, p + 2.0 * tick, p - tick, p + tick],
                    volume: 5,
                    contract: contract.into(),
                }
            })
        })
        .collect()
}

fn write_market(
    dir: &Path,
    market: &str,
    tick: f64,
    decimals: usize,
    bars: &[jzhistory::SourceBar],
) {
    let info = jzhistory::Info {
        market: market.into(),
        name: format!("{market} futures"),
        tick,
        decimals,
        point_value: 20.0,
        base: 60,
    };
    std::fs::write(
        dir.join(format!("{market}-1m.jzh")),
        jzhistory::write_pack(&info, bars).unwrap(),
    )
    .unwrap();
}

/// A signed-in world whose price history holds June 13, 14 and 15, 2022 for NQ, ES and ZN.
async fn history_world() -> World {
    let w = world();
    let dir = w._dir.path().join("price-history");
    std::fs::create_dir_all(&dir).unwrap();
    let days = [20220613, 20220614, 20220615];
    let mut nq = minutes(&days, 0.25, 11_000.0, "NQU2");
    for b in nq.iter_mut().filter(|b| b.date == 20220613) {
        b.contract = "NQM2".into();
    }
    // The contract changes two hours into the June 14 session.
    for b in nq.iter_mut().filter(|b| b.date == 20220614).take(120) {
        b.contract = "NQM2".into();
    }
    write_market(&dir, "NQ", 0.25, 2, &nq);
    // And with the June 14 open.
    let mut es = minutes(&days, 0.25, 3_700.0, "ESU2");
    for b in es.iter_mut().filter(|b| b.date == 20220613) {
        b.contract = "ESM2".into();
    }
    write_market(&dir, "ES", 0.25, 2, &es);
    let zn = minutes(&days, 1.0 / 64.0, 118.0, "ZNU2");
    write_market(&dir, "ZN", 1.0 / 64.0, 6, &zn);
    w.app.price_history.use_dir(dir);
    w.set_up().await;
    w
}

#[tokio::test]
async fn price_history_gives_the_seconds_and_minutes_inside_a_candle() {
    let w = history_world().await;
    let open = session_open(20220614);
    // Seconds for June 14 only, every other second.
    let seconds: Vec<_> = (0..3600)
        .step_by(2)
        .map(|s| {
            let p = 11_000.0 + 0.25 * f64::from(s % 5);
            jzhistory::SourceBar {
                date: 20220614,
                open_utc: open,
                time: open + i64::from(s),
                ohlc: [p, p + 0.25, p, p],
                volume: 3,
                contract: "NQU2".into(),
            }
        })
        .collect();
    let info = jzhistory::Info {
        market: "NQ".into(),
        name: "NQ futures".into(),
        tick: 0.25,
        decimals: 2,
        point_value: 20.0,
        base: 1,
    };
    std::fs::write(
        w._dir.path().join("price-history/NQ-1s.jzh"),
        jzhistory::write_pack(&info, &seconds).unwrap(),
    )
    .unwrap();
    let url = |market: &str, step: u32, from: i64, to: i64| {
        format!("{HISTORY}?market={market}&step={step}&from={from}&to={to}")
    };
    let (s, v) = w.get(&url("NQ", 1, open + 60, open + 66)).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(
        v,
        json!({"step": 1, "recorded": true, "bars": [
            [open + 60, 11000.0, 11000.25, 11000.0, 11000.0, 3.0],
            [open + 62, 11000.5, 11000.75, 11000.5, 11000.5, 3.0],
            [open + 64, 11001.0, 11001.25, 11001.0, 11001.0, 3.0],
        ]})
    );
    // A day or a market without seconds says so.
    let none = json!({"step": 1, "recorded": false, "bars": []});
    let next = session_open(20220615);
    assert_eq!(w.get(&url("NQ", 1, next, next + 60)).await.1, none);
    assert_eq!(w.get(&url("ES", 1, open, open + 60)).await.1, none);
    let (_, v) = w.get(&url("ES", 60, open + 120, open + 300)).await;
    let times: Vec<_> = v["bars"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b[0].as_i64().unwrap() - open)
        .collect();
    assert_eq!(times, [120, 180, 240]);
    assert_eq!(v["recorded"], true);
    // Nothing after the last session that may be shown.
    let sealed = session_open(20240801);
    let (_, v) = w.get(&url("NQ", 60, sealed, sealed + 86_400)).await;
    assert_eq!(v, json!({"step": 60, "recorded": false, "bars": []}));
    for bad in [
        url("NQ", 1, open, open + 1_801),
        url("NQ", 60, open, open + 86_401),
        url("NQ", 60, open, open),
        url("NQ", 60, i64::MIN, i64::MAX),
        url("NQ", 5, open, open + 60),
        url("XX", 60, open, open + 60),
    ] {
        assert_eq!(w.get(&bad).await.0, StatusCode::BAD_REQUEST, "{bad}");
    }
}

fn ask(market: &str, session: &str, start: &str, bar_size: &str) -> Value {
    json!({"market": market, "session": session, "start": start, "bar_size": bar_size})
}

/// The bars that carry the start, by number.
fn starts(detail: &Value) -> Vec<usize> {
    let bars = detail["bars"].as_array().unwrap();
    (0..bars.len())
        .filter(|i| !bars[*i]["start_at"].is_null())
        .collect()
}

#[tokio::test]
async fn price_history_is_listed_and_saved_as_a_replay_that_knows_its_start() {
    let w = history_world().await;
    let (s, v) = w.get(HISTORY).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["refused"], json!([]));
    assert_eq!(
        v["bar_sizes"],
        json!([
            "1m", "2m", "3m", "5m", "10m", "15m", "30m", "1h", "2h", "3h", "4h", "1D", "1W", "1M"
        ])
    );
    let m = v["markets"].as_array().unwrap();
    assert_eq!(
        m.iter().map(|m| &m["id"]).collect::<Vec<_>>(),
        ["NQ", "ES", "ZN"]
    );
    assert_eq!(m[0]["name"], "NQ futures");
    assert_eq!(m[0]["tick"], 0.25);
    assert_eq!(m[2]["decimals"], 6);
    assert_eq!(m[0]["point_value"], 20.0);
    assert_eq!(m[0]["first"], "2022-06-13");
    assert_eq!(m[0]["last"], "2022-06-15");
    assert_eq!(
        m[0]["sessions"],
        json!(["2022-06-13", "2022-06-14", "2022-06-15"])
    );
    assert_eq!(
        m[0]["rolls"],
        json!([{"session": "2022-06-14", "from": "NQM2", "to": "NQU2"}])
    );
    assert_eq!(
        m[1]["rolls"],
        json!([{"session": "2022-06-14", "from": "ESM2", "to": "ESU2"}])
    );
    assert_eq!(m[2]["rolls"], json!([]));

    let (s, v) = w
        .post(HISTORY, ask("NQ", "2022-06-14", "09:30", "1m"))
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["warnings"], json!([]));
    let path = format!("/api/replays/{}", v["id"]);
    let d = w.get(&path).await.1;
    assert_eq!(d["symbol"], "NQ-FUT");
    assert_eq!(d["title"], "NQ June 14, 2022, 9:30 am");
    assert_eq!(d["source"], "Price history");
    assert_eq!(d["capture_mode"], "snapshot");
    assert_eq!(d["bar_size"], "1m");
    assert_eq!(d["stream_safe"], false);
    let bars = d["bars"].as_array().unwrap();
    // 1,000 minutes before 9:30, then the 450 left that day and the whole next session.
    assert_eq!(bars.len(), 1_000 + 450 + 1_380);
    assert_eq!(starts(&d), [1_000]);
    assert_eq!(bars[1_000]["start_at"], "2022-06-14T13:30:00.000Z");
    assert_eq!(bars[1_000]["time"], "2022-06-14T13:30:00.000Z");
    assert_eq!(
        bars[1_000]["open"],
        11_000.0 + 0.25 * f64::from(930 % 7 + 100)
    );
    assert_eq!(bars[1_000]["volume"], 5.0);
    assert_eq!(d["started_at"], bars[0]["time"]);
    assert_eq!(d["ended_at"], "2022-06-15T21:00:00.000Z");
    let (s, n) = w
        .post(
            &format!("{path}/notes"),
            json!({"at_ms": 1_655_213_400_000_i64, "text": "The open"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{n}");

    // The list says nothing of prices.
    let list = w.get("/api/replays").await.1;
    let row = &list["replays"][0];
    assert_eq!(row["symbol"], "NQ-FUT");
    for k in ["bars", "bars_json", "open", "high", "low", "close"] {
        assert!(row[k].is_null(), "{k}: {row}");
    }

    let mut named = ask("ZN", "2022-06-14", "09:30", "5m");
    named["title"] = json!("My day");
    named["stream_safe"] = json!(true);
    let v = w.post(HISTORY, named).await.1;
    let d = w.get(&format!("/api/replays/{}", v["id"])).await.1;
    assert_eq!(d["title"], "My day");
    assert_eq!(d["stream_safe"], true);
    let first = &d["bars"][starts(&d)[0]];
    assert_eq!(first["open"], 118.0 + (930 % 7 + 100) as f64 / 64.0);
    assert_eq!(w.port.order_calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_candle_that_holds_the_start_waits_for_its_own_end() {
    let w = history_world().await;
    let at = "2022-06-14T13:30:00.000Z";
    // Candle size, the start of the first unfinished candle, and the end of the replay.
    for (size, unfinished, ended) in [
        (
            "15m",
            "2022-06-14T13:30:00.000Z",
            "2022-06-15T21:00:00.000Z",
        ),
        ("1h", "2022-06-14T13:00:00.000Z", "2022-06-15T21:00:00.000Z"),
        ("4h", "2022-06-14T10:00:00.000Z", "2022-06-15T22:00:00.000Z"),
        ("1D", "2022-06-14T04:00:00.000Z", "2022-06-16T04:00:00.000Z"),
        ("1W", "2022-06-13T04:00:00.000Z", "2022-06-20T04:00:00.000Z"),
        ("1M", "2022-06-01T04:00:00.000Z", "2022-07-01T04:00:00.000Z"),
    ] {
        let (s, v) = w
            .post(HISTORY, ask("NQ", "2022-06-14", "09:30", size))
            .await;
        assert_eq!(s, StatusCode::OK, "{size}: {v}");
        let d = w.get(&format!("/api/replays/{}", v["id"])).await.1;
        let marked = starts(&d);
        assert_eq!(marked.len(), 1, "{size}");
        let b = &d["bars"][marked[0]];
        assert_eq!(b["start_at"], at, "{size}");
        assert_eq!(b["time"], unfinished, "{size}");
        assert_eq!(d["ended_at"], ended, "{size}");
    }

    // The very first and very last minutes: nothing before, and one candle after.
    let v = w
        .post(HISTORY, ask("NQ", "2022-06-13", "18:00", "1m"))
        .await
        .1;
    let d = w.get(&format!("/api/replays/{}", v["id"])).await.1;
    assert_eq!(starts(&d), [0]);
    assert_eq!(d["title"], "NQ June 12, 2022, 6:00 pm");
    let v = w
        .post(HISTORY, ask("NQ", "2022-06-15", "16:59", "1m"))
        .await
        .1;
    let d = w.get(&format!("/api/replays/{}", v["id"])).await.1;
    assert_eq!(starts(&d), [d["bars"].as_array().unwrap().len() - 1]);
}

#[tokio::test]
async fn price_history_refuses_sealed_days_and_odd_answers() {
    let w = history_world().await;
    let mut cases = vec![];
    for session in [
        "2024-08-01",
        "2021-09-30",
        "2010-06-07",
        "2026-11-24",
        "2022-06-11",
        "2022-06-16",
        "2022-02-30",
        "2022-6-14",
        "20220614",
        " 2022-06-14",
        "",
    ] {
        cases.push(ask("NQ", session, "09:30", "1m"));
    }
    for start in [
        "17:00", "17:59", "24:00", "9:30", "0930", "09:30:00", "09:60", " 09:30", "",
    ] {
        cases.push(ask("NQ", "2022-06-14", start, "1m"));
    }
    for size in ["1s", "5s", "7m", "60m", "1d", "2D", "1Y", "m", "", "é"] {
        cases.push(ask("NQ", "2022-06-14", "09:30", size));
    }
    for market in ["YM", "nq", "NQ-FUT", "../NQ", ""] {
        cases.push(ask(market, "2022-06-14", "09:30", "1m"));
    }
    let mut long = ask("NQ", "2022-06-14", "09:30", "1m");
    long["title"] = json!("x".repeat(121));
    cases.push(long);
    for body in cases {
        let (s, v) = w.post(HISTORY, body.clone()).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{body}: {v}");
    }
    for (k, x) in [
        ("bars", json!([])),
        ("symbol", json!("ES")),
        ("start_at", json!("2022-06-14T13:30:00Z")),
        ("source", json!("chart")),
    ] {
        let mut body = ask("NQ", "2022-06-14", "09:30", "1m");
        body[k] = x;
        assert!(w.post(HISTORY, body).await.0.is_client_error(), "{k}");
    }
    assert_eq!(w.get("/api/replays").await.1["replays"], json!([]));

    // A chart's own save still takes no start from its sender.
    let mut chart = sample();
    chart["bars"][0]["start_at"] = json!("2026-12-04T15:00:00Z");
    assert!(w.post("/api/replays", chart).await.0.is_client_error());
    let (s, v) = w.post("/api/replays", sample()).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let d = w.get(&format!("/api/replays/{}", v["id"])).await.1;
    assert_eq!(starts(&d), Vec::<usize>::new());
}

#[tokio::test]
async fn price_history_needs_a_sign_in_and_the_screen() {
    let w = history_world().await;
    let good = ask("NQ", "2022-06-14", "09:30", "1m");
    let cookie = w.cookie.lock().unwrap().take();
    assert_eq!(w.get(HISTORY).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(
        w.post(HISTORY, good.clone()).await.0,
        StatusCode::UNAUTHORIZED
    );
    *w.cookie.lock().unwrap() = cookie.clone();
    for (mark, origin) in [(None, None), (Some("1"), Some("https://evil.example"))] {
        let mut b = Request::builder()
            .method("POST")
            .uri(HISTORY)
            .header("cookie", cookie.clone().unwrap())
            .header("content-type", "application/json");
        if let Some(m) = mark {
            b = b.header("x-station", m);
        }
        if let Some(o) = origin {
            b = b.header("origin", o);
        }
        let mut req = b.body(Body::from(good.to_string())).unwrap();
        req.extensions_mut().insert(ConnectInfo(local()));
        let res = web::router(w.app.clone()).oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN, "{mark:?} {origin:?}");
    }
    assert_eq!(w.get("/api/replays").await.1["replays"], json!([]));
}

#[tokio::test]
async fn no_price_history_is_said_and_a_bad_file_is_named() {
    let w = world();
    w.set_up().await;
    let dir = w._dir.path().join("price-history");
    w.app.price_history.use_dir(dir.clone());
    let good = ask("NQ", "2022-06-14", "09:30", "1m");
    for made in [false, true] {
        if made {
            std::fs::create_dir_all(&dir).unwrap();
        }
        let (s, v) = w.get(HISTORY).await;
        assert_eq!((s, &v["markets"]), (StatusCode::OK, &json!([])), "{v}");
        let (s, v) = w.post(HISTORY, good.clone()).await;
        assert_eq!(s, StatusCode::NOT_FOUND);
        assert_eq!(v["error"], "No price history found on this machine");
    }
    std::fs::write(dir.join("NQ-1m.jzh"), "not a pack at all").unwrap();
    let v = w.get(HISTORY).await.1;
    assert_eq!(v["markets"], json!([]));
    assert!(v["refused"][0].as_str().unwrap().starts_with("NQ-1m.jzh:"));

    // A half day: nothing is recorded after its last minute.
    let mut half = minutes(&[20220614], 0.25, 11_000.0, "NQU2");
    half.truncate(1_140);
    write_market(&dir, "NQ", 0.25, 2, &half);
    let (s, v) = w
        .post(HISTORY, ask("NQ", "2022-06-14", "14:00", "1m"))
        .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert_eq!(v["error"], "No recorded prices after that time");
    assert_eq!(w.get("/api/replays").await.1["replays"], json!([]));
}

#[tokio::test]
async fn the_settings_can_name_the_price_history_folder() {
    let dir = tempfile::tempdir().unwrap();
    project(dir.path());
    let packs = dir.path().join("packs");
    std::fs::create_dir_all(&packs).unwrap();
    write_market(
        &packs,
        "NQ",
        0.25,
        2,
        &minutes(&[20220614], 0.25, 11_000.0, "NQU2"),
    );
    let system = dir.path().join("config/system.yaml");
    let mut text = std::fs::read_to_string(&system).unwrap();
    text.push_str(&format!(
        "\nprice_history: {{dir: \"{}\"}}\n",
        packs.display()
    ));
    std::fs::write(&system, text).unwrap();
    let store = Arc::new(Store::open_in_memory().unwrap());
    let port = Arc::new(Port::default());
    let msgs = Arc::new(FakeMessenger::new(1));
    let app = app_on(dir.path(), store.clone(), port.clone(), msgs);
    let w = World {
        _dir: dir,
        app,
        port,
        store,
        cookie: Mutex::new(None),
    };
    w.set_up().await;
    let v = w.get(HISTORY).await.1;
    assert_eq!(v["markets"][0]["sessions"], json!(["2022-06-14"]), "{v}");
}

#[tokio::test]
async fn a_history_replay_never_takes_in_the_stock_of_the_same_name() {
    use station_core::{Mode, Side};
    use store::{alpaca as a, webull as b};
    let w = history_world().await;
    let at = "2022-06-14T14:00:00.000Z";
    w.store
        .insert_order(&store::NewOrder {
            strategy: "bot1".into(),
            mode: Mode::Paper,
            version: "v".into(),
            order_ref: "es".into(),
            parent_ref: None,
            session_day: "2022-06-14".into(),
            symbol: "ES".into(),
            side: Side::Buy,
            shares: 2.,
            order_type: "LMT".into(),
            limit_price: Some(80.),
            stop_price: None,
            est_price: 80.,
        })
        .unwrap();
    let fill = store::Fill {
        mode: Mode::Paper,
        order_ref: "es".into(),
        exec_id: "es-fill".into(),
        symbol: "ES".into(),
        side: Side::Buy,
        shares: 2.,
        price: 80.,
        commission: 1.,
        filled_at: at.into(),
    };
    assert_eq!(
        w.store.record_fill(&fill).unwrap(),
        store::FillOutcome::Booked
    );
    let id = w
        .store
        .wpaper_hold(
            b::Book::Paper,
            &b::NewWebullOrder {
                preview_ref: "w",
                client_order_id: "w",
                account_id: "made-up-1234",
                symbol: "ES",
                side: "buy",
                order_type: "limit",
                qty: "2",
                limit_price: Some("80"),
                ref_price: None,
                created_at: at,
                expires_at: at,
                session: "regular",
            },
        )
        .unwrap();
    let sent = b::WebullAnswer {
        status: "sent",
        state: Some("FILLED"),
        webull_id: Some("w"),
        filled_qty: Some("2"),
        filled_avg_price: Some("80"),
        answer: "",
    };
    w.store
        .wpaper_answer(b::Book::Paper, id, &sent, at)
        .unwrap();
    let id = w
        .store
        .apaper_hold(
            a::Book::Live,
            &a::NewAlpacaOrder {
                preview_ref: "a",
                client_order_id: "a",
                symbol: "ES",
                side: "sell",
                order_type: "market",
                qty: Some("1"),
                notional: None,
                limit_price: None,
                created_at: at,
                expires_at: at,
                session: "regular",
            },
        )
        .unwrap();
    let sent = a::AlpacaAnswer {
        status: "sent",
        state: Some("filled"),
        alpaca_id: None,
        filled_qty: Some("1"),
        filled_avg_price: Some("81"),
        answer: "",
    };
    w.store.apaper_answer(a::Book::Live, id, &sent, at).unwrap();
    let body = json!({"orderType":"LIMIT","price":"80","session":"NORMAL","orderLegCollection":[{"instrument":{"symbol":"ES"},"quantity":3,"instruction":"BUY"}]});
    let id = w
        .store
        .schwab_step("place", "…321", "k", "test", &body.to_string(), None)
        .unwrap();
    w.store
        .schwab_answer(id, "ok", Some(201), Some("n"), Some("WORKING"), "")
        .unwrap();
    let (s, v) = w
        .post(
            "/api/drawings",
            json!({"symbol":"ES","timeframe":"1D","kind":"level","points":[{"time":"2022-06-13","price":79.}]}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let then = chrono::DateTime::parse_from_rfc3339("2022-06-14T20:00:00Z")
        .unwrap()
        .with_timezone(&chrono::Utc);
    w.store
        .add_news(
            &[store::NewNews {
                key: "es",
                source: "test",
                headline: "Eversource",
                published_at: at,
                link: None,
                symbols: &["ES".into()],
                topics: &[],
            }],
            then,
        )
        .unwrap();

    let v = w
        .post(HISTORY, ask("ES", "2022-06-14", "09:30", "1m"))
        .await
        .1;
    let d = w.get(&format!("/api/replays/{}", v["id"])).await.1;
    assert_eq!(d["symbol"], "ES-FUT", "{v}");
    for k in ["executions", "drawings", "news", "brokers", "warnings"] {
        assert_eq!(d[k], json!([]), "{k}");
    }
    assert!(d["trade_id"].is_null());
    assert_eq!(d["execution_count"], 0);

    // The same window of the stock itself does get them all.
    let stock = json!({"symbol":"ES","capture_mode":"snapshot","started_at":d["started_at"],"ended_at":d["ended_at"],
        "bars":[{"time":d["started_at"],"open":80,"high":81,"low":79,"close":80}]});
    let (s, v) = w.post("/api/replays", stock).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let stock = w.get(&format!("/api/replays/{}", v["id"])).await.1;
    assert_eq!(stock["brokers"], json!(["Alpaca", "IBKR", "Webull"]));
    assert_eq!(stock["drawings"].as_array().unwrap().len(), 1);
    assert_eq!(stock["news"][0]["headline"], "Eversource");
    let from = store::stamp(chrono::Utc::now() - chrono::Duration::days(1));
    let to = store::stamp(chrono::Utc::now() + chrono::Duration::days(1));
    for (symbol, n) in [("ES", 1), ("ES-FUT", 0)] {
        let q = format!(
            "/api/replays/executions?symbol={symbol}&from={from}&to={to}&include_live=true"
        );
        let v = w.get(&q).await.1;
        assert_eq!(v["executions"].as_array().unwrap().len(), n, "{v}");
    }

    // Each list holds its own only.
    for (symbol, n) in [("ES", 1), ("ES-FUT", 1)] {
        let v = w.get(&format!("/api/replays?symbol={symbol}")).await.1;
        assert_eq!(v["replays"].as_array().unwrap().len(), n, "{symbol}");
        assert_eq!(v["replays"][0]["symbol"], symbol);
    }
}

#[tokio::test]
async fn askj_is_told_a_history_replay_only_as_far_as_it_was_played() {
    let w = history_world().await;
    let dir = w._dir.path().join("spoilers");
    std::fs::create_dir_all(&dir).unwrap();
    let mut nq = minutes(&[20220613, 20220614, 20220615], 0.25, 11_000.0, "NQU2");
    // Far above from 9:30 on June 14, far below from 11:00 on.
    let at = session_open(20220614) + 930 * 60;
    for b in nq.iter_mut().filter(|b| b.time >= at) {
        let by = if b.time < at + 90 * 60 {
            1_000.0
        } else {
            -1_000.0
        };
        b.ohlc.iter_mut().for_each(|p| *p += by);
    }
    write_market(&dir, "NQ", 0.25, 2, &nq);
    w.app.price_history.use_dir(dir);
    let digest =
        |id: &Value| web::askj_studio::replay_digest(&w.store, id.as_i64().unwrap()).unwrap();
    let make = async |session: &str, start: &str, size: &str| {
        let (s, v) = w.post(HISTORY, ask("NQ", session, start, size)).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        v["id"].clone()
    };

    let id = make("2022-06-14", "09:30", "1m").await;
    let bars = w.get(&format!("/api/replays/{id}")).await.1["bars"].clone();
    let told = digest(&id);
    // The high is from the afternoon of June 13, the low from that night.
    let mut want = json!({"open": bars[0]["open"], "high": 11_027.0, "low": 10_999.75, "close": bars[999]["close"], "volume": 5_000.0});
    assert_eq!(told["ohlcv"], want);
    assert_eq!(told["opens_at"], "2022-06-14T13:30:00.000Z");
    assert_eq!(told["later_bars_hidden"], true);

    // A note from before the start takes nothing away; one at 9:32 adds the two candles done then.
    let notes = format!("/api/replays/{id}/notes");
    let note = async |minutes: i64| {
        let body = json!({"at_ms": (at + minutes * 60) * 1000, "text": "x"});
        let (s, v) = w.post(&notes, body).await;
        assert_eq!(s, StatusCode::OK, "{v}");
    };
    note(-30).await;
    assert_eq!(digest(&id)["ohlcv"], want);
    note(2).await;
    note(1).await;
    let high = |i: usize| bars[i]["high"].as_f64().unwrap();
    want["high"] = json!(high(1_000).max(high(1_001)));
    want["close"] = bars[1_001]["close"].clone();
    want["volume"] = json!(5_010.0);
    assert!(want["high"].as_f64().unwrap() > 12_000.0);
    assert_eq!(digest(&id)["ohlcv"], want);

    // The candle that holds the start is not told, whatever its size.
    for (size, high) in [
        ("4h", json!(11_027.0)),
        ("1D", json!(11_027.0)),
        ("1W", json!(null)),
        ("1M", json!(null)),
    ] {
        let id = make("2022-06-14", "09:30", size).await;
        assert_eq!(digest(&id)["ohlcv"]["high"], high, "{size}");
    }
    // Nothing before the start.
    let id = make("2022-06-13", "18:00", "1m").await;
    let told = digest(&id);
    assert_eq!(
        told["ohlcv"],
        json!({"open": null, "high": null, "low": null, "close": null, "volume": 0.0})
    );
    assert_eq!(told["later_bars_hidden"], true);

    // A chart's own replay is told whole, with nothing new in it.
    let mut chart = sample();
    chart["ended_at"] = json!("2026-12-04T15:02:00Z");
    chart["bars"].as_array_mut().unwrap().push(
        json!({"time": "2026-12-04T15:01:00Z", "open": 12, "high": 30, "low": 5, "close": 20, "volume": 7}),
    );
    let (s, v) = w.post("/api/replays", chart).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let told = digest(&v["id"]);
    assert_eq!(
        told["ohlcv"],
        json!({"open": 10.0, "high": 30.0, "low": 5.0, "close": 20.0, "volume": 7.0})
    );
    let mut keys: Vec<&str> = told
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys.join(" "),
        "bar_count bar_size ended_at execution_count executions grade id notes ohlcv source started_at symbol tags tape_summary tick_count title"
    );
}
