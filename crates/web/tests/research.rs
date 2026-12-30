use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use alerts::FakeMessenger;
use axum::http::StatusCode;
use chrono::NaiveDate;
use engine::calendar;
use serde_json::{Value, json};
use store::Store;

#[path = "common/world.rs"]
#[allow(dead_code)]
mod common;
use common::{PASSWORD, Port};

#[derive(Default)]
struct Askj {
    bodies: Mutex<Vec<Value>>,
    slow: Mutex<Duration>,
}

const MALFORMED: &[(&str, &str)] = &[
    (
        "said-array",
        r#"{"fits":true,"family":"DIP-BUY","ticker":"SPY","said":[{"stop":0.2}]}"#,
    ),
    ("fits-string", r#"{"fits":"false","why":"no"}"#),
    (
        "fits-missing",
        r#"{"family":"DIP-BUY","ticker":"SPY","said":{}}"#,
    ),
    (
        "said-string",
        r#"{"fits":true,"family":"DIP-BUY","ticker":"SPY","said":{"rsi_below":"10"}}"#,
    ),
    (
        "said-missing",
        r#"{"fits":true,"family":"DIP-BUY","ticker":"SPY"}"#,
    ),
    ("no-json", "I would buy SPY on dips."),
];

fn rule_text(words: &str) -> String {
    if let Some((_, t)) = MALFORMED.iter().find(|(k, _)| words.contains(k)) {
        return t.to_string();
    }
    if words.contains("longname") {
        return json!({"fits": true, "family": "Z".repeat(5000), "ticker": "SPY", "said": {}})
            .to_string();
    }
    rule_answer(words).to_string()
}

fn rule_answer(words: &str) -> Value {
    if words.contains("poetry") {
        return json!({"fits": false, "why": "not a trading rule"});
    }
    let (family, ticker, said) = if words.contains("ARKK") {
        ("DIP-BUY", "ARKK", json!({}))
    } else if words.contains("zigzag") {
        ("ZIGZAG", "SPY", json!({}))
    } else if words.contains("volume") {
        ("DIP-BUY", "SPY", json!({"volume_above": 2}))
    } else if words.contains("three") {
        ("THREE-DOWN", "SPY", json!({"down_days": 3}))
    } else if words.contains("ibs") {
        ("IBS", "SPY", json!({}))
    } else if words.contains("XLK") {
        ("DIP-BUY", "XLK", json!({"rsi_below": 10}))
    } else {
        ("DIP-BUY", "SPY", json!({"rsi_below": 10}))
    };
    json!({"fits": true, "family": family, "ticker": ticker, "said": said, "why": "a dip in an uptrend"})
}

impl web::chat::ChatModel for Askj {
    fn model(&self) -> String {
        "claude-opus-5-5".into()
    }
    fn call(
        &self,
        body: &Value,
        _betas: &[&str],
        _on_text: &mut dyn FnMut(&str),
    ) -> Result<claude::Streamed, claude::StreamError> {
        self.bodies.lock().unwrap().push(body.clone());
        std::thread::sleep(*self.slow.lock().unwrap());
        let content = body["messages"][0]["content"].as_str().unwrap_or("");
        let asked = content
            .split_once("idea:\n")
            .map_or(content, |(_, w)| w)
            .to_string();
        let rule = body["system"]
            .as_str()
            .is_some_and(|s| s.contains("You turn the user's trading idea"));
        if rule && asked.contains("cutoff") {
            return Err(claude::StreamError {
                message: "the stream broke".into(),
                usage: claude::Usage {
                    input: 2000,
                    output: 0,
                    cache_read: 0,
                    cache_write: 0,
                    web_searches: 0,
                    ..Default::default()
                },
                model: String::new(),
            });
        }
        let first = body["messages"].as_array().is_some_and(|m| m.len() == 1);
        if !rule && first && content.contains("use bigdata") {
            return Ok(claude::Streamed {
                content: vec![
                    json!({"type": "tool_use", "id": "t1", "name": "bigdata_search", "input": {"query": "gold news"}}),
                ],
                stop_reason: "tool_use".into(),
                model: body["model"].as_str().unwrap_or("").to_string(),
                usage: claude::Usage {
                    input: 2000,
                    output: 100,
                    cache_read: 0,
                    cache_write: 0,
                    web_searches: 0,
                    ..Default::default()
                },
                ..Default::default()
            });
        }
        let text = if rule {
            rule_text(&asked)
        } else {
            "Gold rose on a weaker dollar. <img src=x onerror=alert(1)> [1]\n\nSources:\n1. Gold and the dollar — https://news.example.com/gold".into()
        };
        Ok(claude::Streamed {
            content: vec![json!({"type": "text", "text": text})],
            stop_reason: "end_turn".into(),
            model: body["model"].as_str().unwrap_or("").to_string(),
            usage: claude::Usage {
                input: 2000,
                output: 300,
                cache_read: 0,
                cache_write: 0,
                web_searches: 0,
                ..Default::default()
            },
            ..Default::default()
        })
    }
}

type TestApp = common::App;

struct World {
    dir: tempfile::TempDir,
    app: TestApp,
    port: Arc<Port>,
    store: Arc<Store>,
    msgs: Arc<FakeMessenger>,
    askj: Arc<Askj>,
    cookie: Mutex<Option<String>>,
}

fn day(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

fn project(dir: &Path) {
    common::project(dir);
    std::fs::write(dir.join(".env"), "").unwrap();
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    std::fs::create_dir_all(dir.join("results")).unwrap();
    for f in ["ideas.csv", "engine_check.json"] {
        std::fs::copy(repo.join("results").join(f), dir.join("results").join(f)).unwrap();
    }
    let mut s = BTreeMap::new();
    s.insert(
        "SPY".to_string(),
        backtest::desk::made_up_bars(day(2019, 6, 3), day(2026, 11, 25), true),
    );
    s.insert(
        "XLK".to_string(),
        backtest::desk::made_up_bars(day(2019, 6, 3), day(2026, 11, 25), false),
    );
    backtest::desk::write_prices(&dir.join("data/prices.parquet"), &s).unwrap();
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
    let askj = Arc::new(Askj::default());
    app.set_chat_model(askj.clone());
    web::research::start(&app);
    World {
        dir,
        app,
        port,
        store,
        msgs,
        askj,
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

    async fn rule(&self, words: &str) -> Value {
        let (s, v) = self
            .post("/api/research/rule", json!({"words": words}))
            .await;
        assert_eq!(s, StatusCode::OK, "{v}");
        v
    }

    async fn settled(&self, id: i64) -> Value {
        for _ in 0..1200 {
            let (_, v) = self.get(&format!("/api/research/{id}")).await;
            if !matches!(v["state"].as_str(), Some("queued" | "running")) {
                return v;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("try {id} did not finish");
    }

    async fn state_is(&self, id: i64, want: &str) {
        for _ in 0..600 {
            let (_, v) = self.get(&format!("/api/research/{id}")).await;
            if v["state"] == want {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("try {id} never reached {want}");
    }

    fn system_yaml(&self) -> Vec<u8> {
        std::fs::read(self.dir.path().join("config/system.yaml")).unwrap()
    }

    fn count(&self, table: &str) -> i64 {
        self.store
            .query_json(&format!("SELECT COUNT(*) AS n FROM {table}"), &[])
            .unwrap()[0]["n"]
            .as_i64()
            .unwrap()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn words_become_a_rule_a_test_and_an_idea_and_nothing_else() {
    let w = world();
    w.set_up().await;
    let yaml = w.system_yaml();
    let before: Vec<i64> = [
        "orders",
        "limit_settings",
        "strategy_modes",
        "bot_instructions",
        "books",
        "positions",
    ]
    .iter()
    .map(|t| w.count(t))
    .collect();

    let d = w
        .rule("Buy SPY when its 2-day RSI is under 10 in an uptrend")
        .await;
    assert_eq!(d["state"], "draft");
    assert_eq!(d["family"], "DIP-BUY");
    assert_eq!(d["ticker"], "SPY");
    let f = &d["filled"];
    assert_eq!(f["rsi_below"]["from"], "words");
    for k in ["stop", "line_days"] {
        assert_eq!(f[k]["from"], "sleeves", "{k}");
        assert!(f[k]["why"].as_str().unwrap().contains("XLC dip-buy"), "{k}");
    }
    for k in ["max_days", "exit_above_avg_days"] {
        assert_eq!(f[k]["from"], "default", "{k}");
    }
    assert_eq!(d["settings"]["stop"], 0.08);
    let rows = d["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 4);
    let first: String = rows[0]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["t"].as_str().or(p["shown"].as_str()).unwrap().to_string())
        .collect();
    assert_eq!(
        first,
        "Buys SPY at the next open after a close with its 2-day RSI below 10 while it closes above its 200-day average."
    );
    let spent = w.store.claude_spent("2026-11-30").unwrap();
    assert!(spent > 0.0);
    assert!(d["cost_usd"].as_f64().unwrap() > 0.0);

    let id = d["id"].as_i64().unwrap();
    let (s, v) = w.post(&format!("/api/research/{id}/run"), json!({})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let t = w.settled(id).await;
    assert_eq!(t["state"], "passed", "{}", t["stopped_at"]);
    assert_eq!(t["stage"], 6);

    let row = w
        .store
        .query_json(
            "SELECT result, trades FROM research_tries WHERE id = ?1",
            &[&id],
        )
        .unwrap()
        .remove(0);
    let saved: Value = serde_json::from_str(row["result"].as_str().unwrap()).unwrap();
    assert_eq!(t["result"], saved);
    let m = &t["result"]["gate"]["training"];
    let dbl = &t["result"]["gate"]["training_double"];
    assert!(m["trades"].as_u64().unwrap() > 0);
    assert!(dbl["total_return"].as_f64().unwrap() < m["total_return"].as_f64().unwrap());
    assert!(t["result"]["random_training"]["of"] == 1000);
    assert!(t["result"]["gate"]["gate"]["normal_costs"].is_object());
    assert!(!t["trades"].as_array().unwrap().is_empty());
    assert_eq!(t["src"], format!("table research_tries, row id={id}"));
    assert!(
        w.store
            .research_gate_logged(t["version_id"].as_str().unwrap())
            .unwrap()
            .is_some()
    );

    let (s, v) = w.post(&format!("/api/research/{id}/send"), json!({})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let (_, again) = w.post(&format!("/api/research/{id}/send"), json!({})).await;
    assert_eq!(again["already"], true);
    let ideas = w.store.ideas().unwrap();
    assert_eq!(ideas.len(), 1);
    assert_eq!(ideas[0]["kind"], "research");
    assert_eq!(ideas[0]["symbol"], "SPY");
    assert!(ideas[0]["title"].as_str().unwrap().contains("passed"));
    assert!(ideas[0]["why"].as_str().unwrap().starts_with("Buys SPY"));

    assert_eq!(w.port.order_calls.load(Ordering::SeqCst), 0);
    assert_eq!(w.system_yaml(), yaml);
    let after: Vec<i64> = [
        "orders",
        "limit_settings",
        "strategy_modes",
        "bot_instructions",
        "books",
        "positions",
    ]
    .iter()
    .map(|t| w.count(t))
    .collect();
    assert_eq!(after, before);

    let (_, o) = w.get("/api/research").await;
    assert_eq!(o["tried"], 11, "one try and the ten by hand");
    assert_eq!(o["passed"], 4, "this one and three by hand");
    assert_eq!(o["on_paper"], 0);
    assert_eq!(o["by_hand"].as_array().unwrap().len(), 10);
    assert_eq!(o["available"], json!(["SPY", "XLK"]));
    assert_eq!(o["windows"]["locked_start"], "2025-07-01");
    let (_, hand) = w.get("/api/research/byhand/3").await;
    assert_eq!(hand["row"]["name"], "DBC ibs");
    assert!(
        hand["src"]
            .as_str()
            .unwrap()
            .contains("results/ideas.csv, row 3")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_family_a_setting_or_a_ticker_the_program_lacks_is_refused_in_one_line() {
    let w = world();
    w.set_up().await;
    let v = w.rule("Buy ARKK on dips").await;
    assert_eq!(
        v["refused"],
        "No history for ARKK in the research data: SPY, XLK are there."
    );
    let v = w.rule("a zigzag rule").await;
    assert!(v["refused"].as_str().unwrap().contains("ZIGZAG"));
    assert_eq!(v["families"].as_array().unwrap().len(), 7);
    let v = w.rule("Buy SPY when volume doubles").await;
    assert!(
        v["refused"]
            .as_str()
            .unwrap()
            .contains("DIP-BUY takes no setting \"volume_above\""),
        "{v}"
    );
    let v = w.rule("some poetry about the sea").await;
    assert!(v["refused"].as_str().unwrap().contains("fit none"));
    assert!(v["families"][0].as_str().unwrap().starts_with("DIP-BUY: "));
    let (_, o) = w.get("/api/research").await;
    assert_eq!(o["tried"], 10, "a refusal is not a try");
    let (s, _) = w.post("/api/research/rule", json!({"words": ""})).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_gate_test_is_claimed_before_it_is_read_and_never_read_twice() {
    let w = world();
    w.set_up().await;
    w.app.set_fault("gate claim", true);
    let a = w.rule("Buy SPY dips").await;
    let id = a["id"].as_i64().unwrap();
    w.post(&format!("/api/research/{id}/run"), json!({})).await;
    let t = w.settled(id).await;
    assert_eq!(t["state"], "error", "{t}");
    assert!(
        t["stopped_at"]
            .as_str()
            .unwrap()
            .contains("so the gate test was not read"),
        "{}",
        t["stopped_at"]
    );
    w.app.set_fault("gate claim", false);
    assert_eq!(
        w.store
            .research_gate_logged(a["version_id"].as_str().unwrap())
            .unwrap(),
        None
    );
    let vid = a["version_id"].as_str().unwrap().to_string();
    w.store.research_gate_claim(&vid, id).unwrap();
    let b = w.rule("Buy SPY dips").await["id"].as_i64().unwrap();
    w.post(&format!("/api/research/{b}/run"), json!({})).await;
    let t = w.settled(b).await;
    assert_eq!(t["state"], "failed");
    assert!(
        t["stopped_at"]
            .as_str()
            .unwrap()
            .starts_with("gate test: begun once before"),
        "{}",
        t["stopped_at"]
    );
    assert!(
        t["trades"]
            .as_array()
            .unwrap()
            .iter()
            .all(|x| x["window"] == "training")
    );
    assert_eq!(
        w.store.research_gate_logged(&vid).unwrap().as_deref(),
        Some("")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_answer_that_is_not_the_json_asked_for_is_refused_never_a_default_rule() {
    let w = world();
    w.set_up().await;
    for (k, _) in MALFORMED {
        let v = w.rule(&format!("Buy SPY dips {k}")).await;
        assert_eq!(v["refused"], web::research::UNREAD, "{k}: {v}");
        assert!(v.get("family").is_none(), "{k}: no rule made");
    }
    let v = w.rule("Buy SPY dips longname").await;
    let line = v["refused"].as_str().unwrap();
    assert!(line.len() < 300, "{line}");
    assert!(line.contains("ZZZZ…"), "{line}");
    let drafts = w
        .store
        .query_json(
            "SELECT COUNT(*) AS n FROM research_tries WHERE state <> 'refused'",
            &[],
        )
        .unwrap();
    assert_eq!(drafts[0]["n"], 0, "no draft, no default rule");
    let (_, o) = w.get("/api/research").await;
    assert_eq!(o["tried"], 10);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_gap_is_filled_from_the_sleeves_then_the_default_and_a_change_is_checked_again() {
    let w = world();
    w.set_up().await;
    let v = w.rule("Buy SPY after three down days").await;
    assert_eq!(v["filled"]["down_days"]["from"], "words");
    assert_eq!(v["filled"]["max_days"]["from"], "default");
    assert_eq!(v["settings"]["max_days"], 5.0);
    assert_eq!(v["filled"]["line_days"]["from"], "sleeves");
    let v = w.rule("Buy SPY on a low ibs close").await;
    assert_eq!(v["filled"]["ibs_below"]["from"], "default");
    assert!(
        v["filled"]["ibs_below"]["why"]
            .as_str()
            .unwrap()
            .contains("IBS's own default")
    );
    assert_eq!(v["filled"]["stop"]["from"], "sleeves");

    let id = v["id"].as_i64().unwrap();
    let set = format!("/api/research/{id}/set");
    let (s, e) = w.post(&set, json!({"key": "line_days", "value": 0})).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{e}");
    let (s, _) = w
        .post(&set, json!({"key": "line_days", "value": 20.5}))
        .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, _) = w
        .post(&set, json!({"key": "volume_above", "value": 1}))
        .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, _) = w.post(&set, json!({"ticker": "ARKK"})).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let old = v["version_id"].clone();
    let (s, c) = w
        .post(&set, json!({"key": "line_days", "value": 150}))
        .await;
    assert_eq!(s, StatusCode::OK, "{c}");
    assert_eq!(c["settings"]["line_days"], 150.0);
    assert_eq!(c["filled"]["line_days"]["from"], "changed");
    assert_ne!(c["version_id"], old);
    let (s, c) = w.post(&set, json!({"ticker": "xlk"})).await;
    assert_eq!(s, StatusCode::OK, "{c}");
    assert_eq!(c["ticker"], "XLK");
    w.post(&format!("/api/research/{id}/run"), json!({})).await;
    let (s, _) = w
        .post(&set, json!({"key": "line_days", "value": 100}))
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "a run's numbers stay");
    let t = w.settled(id).await;
    assert_eq!(t["state"], "failed");
    let (_, n) = w
        .post(&format!("/api/research/{id}/change"), json!({}))
        .await;
    assert_eq!(n["state"], "draft");
    assert_eq!(n["parent_id"], id);
    assert_eq!(n["settings"], t["settings"]);
    let (_, o) = w.get("/api/research").await;
    assert_eq!(o["tried"], 11);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_run_at_a_time_off_the_minute_and_a_second_waits() {
    let w = world();
    w.set_up().await;
    let hold = web::research::Hold::new();
    w.app.hold_research(Some(hold.clone()));
    let a = w.rule("Buy SPY dips").await["id"].as_i64().unwrap();
    let b = w.rule("Buy XLK dips").await["id"].as_i64().unwrap();
    w.post(&format!("/api/research/{a}/run"), json!({})).await;
    w.post(&format!("/api/research/{b}/run"), json!({})).await;
    w.state_is(a, "running").await;
    let (_, o) = w.get(&format!("/api/research/{b}")).await;
    assert_eq!(o["state"], "queued");
    let quick = tokio::time::timeout(Duration::from_secs(2), async {
        w.store
            .insert_note(
                "system",
                station_core::Mode::Paper,
                "check",
                "",
                "the minute's write",
            )
            .unwrap();
        w.get("/api/research").await
    })
    .await
    .expect("the service answered while a run was held");
    assert_eq!(quick.1["running"], a);
    hold.release();
    let ta = w.settled(a).await;
    let tb = w.settled(b).await;
    assert!(
        tb["started_at"].as_str().unwrap() >= ta["finished_at"].as_str().unwrap(),
        "the second started after the first ended"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stuck_test_ends_at_its_limit_the_queue_goes_on_and_new_tests_wait_for_it() {
    let w = world();
    w.set_up().await;
    let hold = web::research::Hold::stuck();
    w.app.hold_research(Some(hold.clone()));
    w.app.set_research_run_max(Duration::from_millis(300));
    let a = w.rule("Buy SPY dips").await["id"].as_i64().unwrap();
    let b = w.rule("Buy XLK dips").await["id"].as_i64().unwrap();
    let c = w.rule("Buy SPY after three down days").await["id"]
        .as_i64()
        .unwrap();
    w.post(&format!("/api/research/{a}/run"), json!({})).await;
    w.post(&format!("/api/research/{b}/run"), json!({})).await;
    let (_, q) = w
        .post(
            "/api/research/question",
            json!({"words": "What moved gold?"}),
        )
        .await;
    let ta = tokio::time::timeout(Duration::from_secs(20), w.settled(a))
        .await
        .expect("the try ended at its limit, the step still stuck");
    assert_eq!(ta["state"], "not_finished");
    assert!(ta["stopped_at"].as_str().unwrap().contains("run it again"));
    let tb = w.settled(b).await;
    assert_eq!(tb["state"], "not_finished");
    assert!(
        tb["stopped_at"]
            .as_str()
            .unwrap()
            .contains(&format!("the test of try {a} is still running")),
        "{}",
        tb["stopped_at"]
    );
    let tq = w.settled(q["id"].as_i64().unwrap()).await;
    assert_eq!(tq["state"], "done");
    let (s, e) = w.post(&format!("/api/research/{c}/run"), json!({})).await;
    assert_eq!(s, StatusCode::CONFLICT, "{e}");
    let log = std::fs::read_to_string(w.dir.path().join("logs/paper/screen_log.jsonl")).unwrap();
    assert!(
        log.contains(&format!("rule test of try {a} still running")),
        "{log}"
    );
    hold.release();
    let mut ran = false;
    for _ in 0..200 {
        let (s, _) = w.post(&format!("/api/research/{c}/run"), json!({})).await;
        if s == StatusCode::OK {
            ran = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(ran, "the desk ran tests again once the stuck one ended");
    let log = std::fs::read_to_string(w.dir.path().join("logs/paper/screen_log.jsonl")).unwrap();
    assert!(
        log.contains(&format!("rule test of try {a} ended")),
        "{log}"
    );

    let id = w
        .store
        .research_add(&store::NewTry {
            kind: "idea".into(),
            words: "left running".into(),
            state: "running".into(),
            ..Default::default()
        })
        .unwrap();
    let _again = app_on(
        w.dir.path(),
        w.store.clone(),
        w.port.clone(),
        w.msgs.clone(),
    );
    let row = w.store.research_try(id).unwrap().unwrap();
    assert_eq!(row["state"], "not_finished");
    assert_eq!(
        row["stopped_at"],
        "not finished: the service restarted; run it again"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_question_becomes_a_report_with_its_sources_cost_idea_and_telegram_line() {
    let w = world();
    w.set_up().await;
    let (s, q) = w
        .post(
            "/api/research/question",
            json!({"words": "What moved gold this month?"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{q}");
    let id = q["id"].as_i64().unwrap();
    let t = w.settled(id).await;
    assert_eq!(t["state"], "done", "{}", t["stopped_at"]);
    assert!(
        t["report"].as_str().unwrap().contains("<img src=x"),
        "kept as text"
    );
    assert_eq!(t["sources"], json!(["https://news.example.com/gold"]));
    assert!(t["cost_usd"].as_f64().unwrap() > 0.0);
    let used = w
        .store
        .query_json(
            "SELECT COUNT(*) AS n FROM claude_usage WHERE purpose = 'research'",
            &[],
        )
        .unwrap();
    assert_eq!(used[0]["n"], 1);
    let body = w.askj.bodies.lock().unwrap().last().unwrap().clone();
    let deep = web::chat::ChatSettings::default().deep_model;
    assert_eq!(body["model"], deep);
    let names: Vec<String> = body["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["name"].as_str().map(String::from))
        .collect();
    assert!(names.contains(&"get_books".to_string()));
    for write in web::claude_tools::WRITE_TOOLS {
        assert!(!names.contains(&write.to_string()), "{write}");
    }
    assert!(!names.contains(&"add_idea".to_string()));
    let ideas = w.store.ideas().unwrap();
    assert_eq!(ideas.len(), 1);
    assert_eq!(ideas[0]["kind"], "report");
    assert!(
        w.msgs
            .sent()
            .iter()
            .any(|m| m.contains("Research desk") && m.contains("ready"))
    );
    assert_eq!(w.port.order_calls.load(Ordering::SeqCst), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_reports_bigdata_searches_are_askjs_not_the_news_feeds() {
    let w = world();
    w.set_up().await;
    let fake: web::claude_tools::BigdataFake = Arc::new(|_what: &str, _i: &Value| {
        Ok((
            json!({"results": [], "usage": {"premium_news_tokens": 1000}}),
            0.0,
        ))
    });
    w.app.set_vendor_fakes(Some(fake), None);
    let (_, q) = w
        .post(
            "/api/research/question",
            json!({"words": "What moved gold? use bigdata"}),
        )
        .await;
    let t = w.settled(q["id"].as_i64().unwrap()).await;
    assert_eq!(t["state"], "done", "{}", t["stopped_at"]);
    let rows = w
        .store
        .query_json(
            "SELECT units, unit FROM vendor_usage WHERE vendor = 'bigdata'",
            &[],
        )
        .unwrap();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0]["unit"], web::research::REPORT_UNIT);
    assert!((rows[0]["units"].as_f64().unwrap() - 9.6).abs() < 1e-9);
    assert_eq!(w.app.bigdata_spent_today(), 0.0, "the feed's 150 untouched");
    w.app.set_bigdata_state(vec![], None);
    let (_, st) = w.get("/api/setup/status").await;
    let bd = st["news_providers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["code"] == "BIGDATA")
        .unwrap()
        .clone();
    assert!(
        (bd["credits_today"].as_f64().unwrap() - 9.6).abs() < 1e-6,
        "{bd}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_report_is_saved_before_it_is_told_and_says_when_its_idea_was_not() {
    let w = world();
    w.set_up().await;
    w.app.set_fault("ideas", true);
    let (_, q) = w
        .post(
            "/api/research/question",
            json!({"words": "What moved gold this month?"}),
        )
        .await;
    let id = q["id"].as_i64().unwrap();
    let t = w.settled(id).await;
    assert_eq!(t["state"], "done");
    assert_eq!(t["stopped_at"], web::research::NOT_SENT);
    assert!(t["idea_id"].is_null());
    assert!(w.store.ideas().unwrap().is_empty());
    let told = w.msgs.sent();
    assert!(
        told.iter()
            .any(|m| m.contains("could not be saved to Ideas: Send to Ideas there")),
        "{told:?}"
    );
    assert!(!told.iter().any(|m| m.contains("in Ideas (")), "{told:?}");
    w.app.set_fault("ideas", false);
    let (s, v) = w.post(&format!("/api/research/{id}/send"), json!({})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let t = w.settled(id).await;
    assert!(t["idea_id"].is_i64());
    assert_eq!(t["stopped_at"], "");

    w.app.set_fault("research finish", true);
    let (_, q) = w
        .post(
            "/api/research/question",
            json!({"words": "Why did oil fall?"}),
        )
        .await;
    let id2 = q["id"].as_i64().unwrap();
    for _ in 0..200 {
        if w.msgs
            .sent()
            .iter()
            .any(|m| m.contains("could not be saved; ask again"))
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        w.msgs
            .sent()
            .iter()
            .any(|m| m.contains("\"Why did oil fall?\" finished but could not be saved"))
    );
    let row = w.store.research_try(id2).unwrap().unwrap();
    assert_eq!(
        row["state"], "running",
        "the next start marks it not finished"
    );
    assert_eq!(w.store.ideas().unwrap().len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_requests_near_the_days_limit_cannot_both_go() {
    let w = world();
    w.set_up().await;
    let quick = web::chat::ChatSettings::default().quick_model;
    let words = "Buy SPY dips";
    let body = json!({
        "model": quick, "max_tokens": 1500, "system": web::research::rule_system(),
        "messages": [{"role": "user", "content": format!("Tickers with history in the research data: SPY, XLK.\n\nThe user's idea:\n{words}")}],
    });
    let bound = web::chat::request_bound(&quick, &body);
    let limit = web::chat::ChatSettings::default().daily_limit;
    w.store
        .record_claude_usage(
            "2026-11-30",
            &quick,
            [0, 0, 0, 0],
            limit - 1.5 * bound,
            0,
            "chat",
        )
        .unwrap();
    *w.askj.slow.lock().unwrap() = Duration::from_millis(400);
    let (a, b) = tokio::join!(
        w.post("/api/research/rule", json!({"words": words})),
        w.post("/api/research/rule", json!({"words": words})),
    );
    let mut codes = [a.0, b.0];
    codes.sort();
    assert_eq!(
        codes,
        [StatusCode::OK, StatusCode::TOO_MANY_REQUESTS],
        "{} {}",
        a.1,
        b.1
    );
    let refused = if a.0 == StatusCode::OK { &b.1 } else { &a.1 };
    assert!(
        refused.to_string().contains("could cost up to"),
        "{refused}"
    );
    assert_eq!(w.askj.bodies.lock().unwrap().len(), 1, "one request went");
    let spent = w.store.claude_spent("2026-11-30").unwrap();
    assert!(spent <= limit, "{spent} of {limit}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_rule_request_cut_off_is_counted_at_its_own_output_bound() {
    let w = world();
    w.set_up().await;
    let (s, _) = w
        .post(
            "/api/research/rule",
            json!({"words": "Buy SPY dips cutoff"}),
        )
        .await;
    assert_eq!(s, StatusCode::BAD_GATEWAY);
    let row = w
        .store
        .query_json(
            "SELECT input_tokens, output_tokens FROM claude_usage WHERE purpose = 'research'",
            &[],
        )
        .unwrap();
    assert_eq!(row.len(), 1);
    assert_eq!(row[0]["input_tokens"], 2000);
    assert_eq!(
        row[0]["output_tokens"], 1500,
        "the rule request's bound, not 16,000"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_day_already_spent_refuses_a_rule_and_a_report_before_any_request() {
    let w = world();
    w.set_up().await;
    w.store
        .record_claude_usage(
            "2026-11-30",
            "claude-opus-5-5",
            [0, 0, 0, 0],
            1000.0,
            0,
            "chat",
        )
        .unwrap();
    let (s, v) = w
        .post("/api/research/rule", json!({"words": "Buy SPY dips"}))
        .await;
    assert_eq!(s, StatusCode::TOO_MANY_REQUESTS, "{v}");
    let (_, q) = w
        .post(
            "/api/research/question",
            json!({"words": "What moved gold?"}),
        )
        .await;
    let t = w.settled(q["id"].as_i64().unwrap()).await;
    assert_eq!(t["state"], "error");
    assert!(
        t["stopped_at"]
            .as_str()
            .unwrap()
            .contains("Daily limit reached")
    );
    assert!(w.askj.bodies.lock().unwrap().is_empty(), "no request went");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn research_and_backtest_in_the_chat_go_to_the_desk() {
    let w = world();
    w.set_up().await;
    let (s, v) = w
        .post(
            "/api/claude/send",
            json!({"text": "/research what moved gold?"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["local"], true);
    let (_, v) = w
        .post(
            "/api/claude/send",
            json!({"text": "/backtest buy SPY dips in an uptrend"}),
        )
        .await;
    assert_eq!(v["local"], true);
    let (_, c) = w.get("/api/claude").await;
    let said: Vec<String> = c["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["role"] == "assistant")
        .map(|m| m["text"].as_str().unwrap().to_string())
        .collect();
    assert!(
        said[0].starts_with("Queued on F9 Research as try"),
        "{said:?}"
    );
    assert!(said[1].contains("Buys SPY at the next open"), "{said:?}");
    let (_, o) = w.get("/api/research").await;
    assert_eq!(o["questions"].as_array().unwrap().len(), 1);
    assert_eq!(o["ideas"].as_array().unwrap().len(), 1);

    *w.askj.slow.lock().unwrap() = Duration::from_millis(800);
    let (first, second) = tokio::join!(
        w.post(
            "/api/claude/send",
            json!({"text": "/backtest buy XLK dips in an uptrend"})
        ),
        async {
            tokio::time::sleep(Duration::from_millis(200)).await;
            w.post(
                "/api/claude/send",
                json!({"text": "/backtest buy SPY dips"}),
            )
            .await
        },
    );
    assert_eq!(first.0, StatusCode::OK, "{}", first.1);
    assert_eq!(second.0, StatusCode::CONFLICT, "{}", second.1);
    let rule_requests = w
        .askj
        .bodies
        .lock()
        .unwrap()
        .iter()
        .filter(|b| {
            b["system"]
                .as_str()
                .is_some_and(|s| s.contains("You turn the user's trading idea"))
        })
        .count();
    assert_eq!(rule_requests, 2, "the second /backtest sent nothing");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_page_that_goes_away_during_a_backtest_does_not_hold_up_the_chat() {
    let w = world();
    w.set_up().await;
    *w.askj.slow.lock().unwrap() = Duration::from_millis(600);
    let left = tokio::time::timeout(
        Duration::from_millis(200),
        w.post(
            "/api/claude/send",
            json!({"text": "/backtest buy XLK dips in an uptrend"}),
        ),
    )
    .await;
    assert!(left.is_err(), "the page left before the answer came");
    let mut live = Value::Null;
    for _ in 0..100 {
        live = w.get("/api/claude/live").await.1["live"].clone();
        if live["done"] == true {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(live["status"], "done", "{live}");
    assert!(live["text"].as_str().unwrap().contains("XLK"), "{live}");
    let (s, v) = w.post("/api/claude/send", json!({"text": "/help"})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stop_ends_a_backtest_reply_too() {
    let w = world();
    w.set_up().await;
    *w.askj.slow.lock().unwrap() = Duration::from_secs(3);
    let (sent, live) = tokio::join!(
        w.post(
            "/api/claude/send",
            json!({"text": "/backtest buy XLK dips in an uptrend"})
        ),
        async {
            tokio::time::sleep(Duration::from_millis(200)).await;
            w.post("/api/claude/stop", json!({})).await;
            tokio::time::sleep(Duration::from_millis(800)).await;
            w.get("/api/claude/live").await.1["live"].clone()
        },
    );
    assert_eq!(live["status"], "stopped", "{live}");
    assert_eq!(sent.0, StatusCode::OK, "{}", sent.1);
}

#[test]
fn the_desks_files_name_no_order_call_setting_or_unlock() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for f in [
        "crates/web/src/research.rs",
        "crates/backtest/src/desk.rs",
        "crates/store/src/research.rs",
        "screen/src/pages/research.ts",
    ] {
        let text = std::fs::read_to_string(repo.join(f)).unwrap();
        let text = text.split("#[cfg(test)]").next().unwrap();
        let code: String = text
            .lines()
            .map(|l| l.split("//").next().unwrap_or(""))
            .collect::<Vec<_>>()
            .join("\n");
        let calls: Vec<String> = ["place", "cancel", "modify", "preview"]
            .iter()
            .map(|c| format!(".{c}_order("))
            .collect();
        for bad in calls.iter().map(String::as_str).chain([
            "unlock_locked_test",
            "LockedTest",
            "engine.send",
            "intent",
            "set_mode",
            "limit_settings",
            "strategy_modes",
            "set_autonomy",
            "bot_instructions",
            "fs::write",
            "/api/ticket",
            "/api/limits",
            "/api/strategies",
            "/api/instructions",
            "/api/exclusions",
        ]) {
            assert!(!code.contains(bad), "{f} holds {bad}");
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_idea_carries_the_fills_made_in_its_ticker_beside_the_result_not_in_it() {
    let w = world();
    w.set_up().await;
    let d = w
        .rule("Buy SPY when its 2-day RSI is under 10 in an uptrend")
        .await;
    let id = d["id"].as_i64().unwrap();
    w.post(&format!("/api/research/{id}/run"), json!({})).await;
    let t = w.settled(id).await;
    assert_eq!(t["state"], "passed", "{}", t["stopped_at"]);
    let result_before = t["result"].clone();

    let at = "2026-11-30T15:00:00.000Z";
    for (n, symbol) in [(1, "SPY"), (2, "GLDM")] {
        let (pr, cid) = (format!("p{n}"), format!("c{n}"));
        let row = w
            .store
            .apaper_hold(
                store::alpaca::Book::Paper,
                &store::alpaca::NewAlpacaOrder {
                    preview_ref: &pr,
                    client_order_id: &cid,
                    symbol,
                    side: "buy",
                    order_type: "limit",
                    qty: Some("2"),
                    notional: None,
                    limit_price: Some("100"),
                    created_at: at,
                    expires_at: at,
                    session: "regular",
                },
            )
            .unwrap();
        w.store
            .apaper_answer(
                store::alpaca::Book::Paper,
                row,
                &store::alpaca::AlpacaAnswer {
                    status: "sent",
                    alpaca_id: Some("a"),
                    state: Some("filled"),
                    filled_qty: Some("2"),
                    filled_avg_price: Some("100"),
                    answer: "ok",
                },
                at,
            )
            .unwrap();
    }
    let (s, v) = w.post(&format!("/api/research/{id}/send"), json!({})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let ideas = w.store.ideas().unwrap();
    let evidence: Value = serde_json::from_str(ideas[0]["evidence"].as_str().unwrap()).unwrap();
    let own = evidence["own_fills"].as_array().unwrap();
    assert_eq!(own.len(), 1, "{evidence}");
    assert_eq!(own[0]["broker"], "Alpaca");
    assert_eq!(own[0]["mode"], "PAPER");
    assert_eq!(own[0]["qty"], "2");
    assert!(!evidence.to_string().contains("GLDM"), "{evidence}");
    let (_, again) = w.get(&format!("/api/research/{id}")).await;
    assert_eq!(again["result"], result_before, "the result moved");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_populated_research_fill_output_never_carries_a_key_account_or_ref() {
    const REFS: [&str; 6] = [
        "jz-prev-LEAKCHECK0001",
        "jz-ap-LEAKCHECK0001",
        "ALPACA-ID-LEAKCHECK01",
        "jz-wprev-LEAKCHECK0002",
        "jz-wb-LEAKCHECK0002",
        "SBXACCT-LEAKCHECK0003",
    ];
    let w = world();
    w.set_up().await;
    let d = w
        .rule("Buy SPY when its 2-day RSI is under 10 in an uptrend")
        .await;
    let id = d["id"].as_i64().unwrap();
    w.post(&format!("/api/research/{id}/run"), json!({})).await;
    let t = w.settled(id).await;
    assert_eq!(t["state"], "passed", "{}", t["stopped_at"]);

    let at = "2026-11-30T15:00:00.000Z";
    let row = w
        .store
        .apaper_hold(
            store::alpaca::Book::Paper,
            &store::alpaca::NewAlpacaOrder {
                preview_ref: REFS[0],
                client_order_id: REFS[1],
                symbol: "SPY",
                side: "buy",
                order_type: "limit",
                qty: Some("2"),
                notional: None,
                limit_price: Some("100"),
                created_at: at,
                expires_at: at,
                session: "regular",
            },
        )
        .unwrap();
    w.store
        .apaper_answer(
            store::alpaca::Book::Paper,
            row,
            &store::alpaca::AlpacaAnswer {
                status: "sent",
                alpaca_id: Some(REFS[2]),
                state: Some("filled"),
                filled_qty: Some("2"),
                filled_avg_price: Some("100"),
                answer: "ok",
            },
            at,
        )
        .unwrap();
    let row = w
        .store
        .wpaper_hold(
            store::webull::Book::Paper,
            &store::webull::NewWebullOrder {
                preview_ref: REFS[3],
                client_order_id: REFS[4],
                account_id: REFS[5],
                symbol: "SPY",
                side: "sell",
                order_type: "limit",
                qty: "1",
                limit_price: Some("101"),
                ref_price: None,
                created_at: at,
                expires_at: at,
                session: "regular",
            },
        )
        .unwrap();
    w.store
        .wpaper_answer(
            store::webull::Book::Paper,
            row,
            &store::webull::WebullAnswer {
                status: "sent",
                webull_id: Some(REFS[4]),
                state: Some("filled"),
                filled_qty: Some("1"),
                filled_avg_price: Some("101"),
                answer: "ok",
            },
            at,
        )
        .unwrap();
    let (s, v) = w.post(&format!("/api/research/{id}/send"), json!({})).await;
    assert_eq!(s, StatusCode::OK, "{v}");

    let ideas = w.store.ideas().unwrap();
    let evidence: Value = serde_json::from_str(ideas[0]["evidence"].as_str().unwrap()).unwrap();
    let own = evidence["own_fills"].as_array().unwrap();
    assert_eq!(own.len(), 2, "both brokers' fills are there: {evidence}");

    let mut outputs = vec![format!("{ideas:?}"), evidence.to_string()];
    outputs.extend(w.msgs.sent());
    let mut log_lines = 0;
    for kind in ["runs", "skips", "alerts", "notes", "changes"] {
        let v = w
            .app
            .run_tool("get_logs", &json!({"kind": kind}))
            .await
            .unwrap();
        log_lines += v[kind].as_array().map_or(0, Vec::len);
        outputs.push(format!("{kind}: {v}"));
    }
    assert!(log_lines > 0, "no log lines to scan: {outputs:?}");
    for text in outputs {
        for leak in REFS {
            assert!(!text.contains(leak), "leaked {leak} in {text}");
        }
    }
}
