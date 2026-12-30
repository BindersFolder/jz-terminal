//! Day and Keep: the user's own two lists, from the tap to the evening a stock drops off.

use super::*;

fn ny(month: u32, day: u32, hour: u32, minute: u32) -> DateTime<Utc> {
    let year = if month == 1 { 2027 } else { 2026 };
    calendar::ny_time(
        NaiveDate::from_ymd_opt(year, month, day).unwrap(),
        hour,
        minute,
    )
}

/// A practice world whose clock the test sets.
async fn day_world(at: DateTime<Utc>) -> (World, Arc<Mutex<DateTime<Utc>>>) {
    let now = Arc::new(Mutex::new(at));
    let clock = now.clone();
    let w = world_at(
        Arc::new(move || *clock.lock().unwrap()),
        Arc::new(Fake::default()),
    );
    w.set_up().await;
    (w, now)
}

async fn pick(w: &World, body: Value) -> (StatusCode, Value) {
    w.post("/api/picks", body).await
}

fn on(v: &Value) -> (Value, Value) {
    (v["day"]["symbols"].clone(), v["keep"]["symbols"].clone())
}

async fn lists(w: &World) -> Vec<(String, Value, Vec<String>)> {
    let (_, v) = w.get("/api/watchlists").await;
    let items = |l: &Value| {
        let all = l["items"].as_array().unwrap();
        all.iter()
            .map(|i| i["symbol"].as_str().unwrap().to_string())
            .collect()
    };
    let all = v["lists"].as_array().unwrap();
    all.iter()
        .map(|l| {
            (
                l["name"].as_str().unwrap().to_string(),
                l["role"].clone(),
                items(l),
            )
        })
        .collect()
}

fn history(w: &World) -> Vec<(String, Value, Value)> {
    let rows = w
        .store
        .query_json(
            "SELECT symbol, price, ended_how FROM watch_picks ORDER BY id",
            &[],
        )
        .unwrap();
    rows.iter()
        .map(|r| {
            (
                r["symbol"].as_str().unwrap().to_string(),
                r["price"].clone(),
                r["ended_how"].clone(),
            )
        })
        .collect()
}

#[tokio::test]
async fn a_tap_puts_a_stock_on_day_and_the_menu_moves_it_with_no_broker_asked() {
    let (w, _) = day_world(ny(12, 28, 10, 0)).await;
    let (s, v) = w.get("/api/picks").await;
    assert_eq!((s, on(&v)), (StatusCode::OK, (json!([]), json!([]))));
    assert!(
        lists(&w).await.iter().all(|l| l.1.is_null()),
        "none is made yet"
    );

    let (s, v) = pick(&w, json!({"do": "put", "symbol": "qmvr", "price": 4.86})).await;
    assert_eq!((s, on(&v)), (StatusCode::OK, (json!(["QMVR"]), json!([]))));
    // A second tap from another window is no second stock.
    pick(&w, json!({"do": "put", "symbol": "QMVR", "to": "day"})).await;
    let (_, v) = pick(&w, json!({"do": "put", "symbol": "PLMF", "to": "keep"})).await;
    assert_eq!(on(&v), (json!(["QMVR"]), json!(["PLMF"])));

    // Keep takes it off Day: it is on one of the two.
    let (_, v) = pick(&w, json!({"do": "put", "symbol": "QMVR", "to": "keep"})).await;
    assert_eq!(on(&v), (json!([]), json!(["PLMF", "QMVR"])));

    // To a list of the user's own, and off Keep.
    let (_, made) = w.post("/api/watchlists", json!({"name": "Ships"})).await;
    let id = made["id"].as_i64().unwrap();
    let (_, v) = pick(&w, json!({"do": "put", "symbol": "QMVR", "to": id})).await;
    assert_eq!(on(&v), (json!([]), json!(["PLMF"])));
    // From that list to Day.
    let (_, v) = pick(
        &w,
        json!({"do": "put", "symbol": "QMVR", "to": "day", "from": id}),
    )
    .await;
    assert_eq!(on(&v), (json!(["QMVR"]), json!(["PLMF"])));
    let all = lists(&w).await;
    let named = |n: &str| all.iter().find(|l| l.0 == n).cloned().unwrap();
    assert_eq!(named("Ships").2, Vec::<String>::new());
    assert_eq!(named("Day").1, "day");
    assert_eq!(named("Keep").1, "keep");
    assert_eq!(named("Ships").1, Value::Null);

    let (_, v) = pick(&w, json!({"do": "remove", "symbol": "QMVR"})).await;
    assert_eq!(on(&v), (json!([]), json!(["PLMF"])));
    assert_eq!(history(&w)[0].1, "4.86", "the price it was picked at");
    assert!(w.port.placed.lock().unwrap().is_empty());
    assert_eq!(w.store.count("orders").unwrap(), 0);
}

#[tokio::test]
async fn a_day_stock_leaves_at_8_pm_of_its_second_trading_day_and_stays_in_the_history() {
    let (w, now) = day_world(ny(12, 27, 19, 0)).await;
    // Sunday evening: it counts from Monday.
    pick(&w, json!({"do": "put", "symbol": "QMVR"})).await;
    pick(&w, json!({"do": "put", "symbol": "PLMF", "to": "keep"})).await;
    *now.lock().unwrap() = ny(12, 29, 19, 59);
    pick(&w, json!({"do": "put", "symbol": "GRTW"})).await;
    let (_, v) = w.get("/api/picks").await;
    assert_eq!(on(&v), (json!(["QMVR", "GRTW"]), json!(["PLMF"])));
    *now.lock().unwrap() = ny(12, 29, 20, 0);
    // The page of the lists sees it gone too, whichever reads first.
    let day = lists(&w).await.into_iter().find(|l| l.0 == "Day").unwrap();
    assert_eq!(day.2, ["GRTW"]);
    // Put back, it starts its two days anew.
    pick(&w, json!({"do": "put", "symbol": "QMVR"})).await;
    // Over New Year's Day: Wednesday's stocks are there on Thursday until 8 PM, Keep's always.
    *now.lock().unwrap() = ny(12, 31, 19, 0);
    let (_, v) = w.get("/api/picks").await;
    assert_eq!(on(&v), (json!(["QMVR"]), json!(["PLMF"])));
    *now.lock().unwrap() = ny(1, 3, 12, 0);
    let (_, v) = w.get("/api/picks").await;
    assert_eq!(on(&v), (json!([]), json!(["PLMF"])));
    let ends: Vec<_> = history(&w).into_iter().map(|h| (h.0, h.2)).collect();
    let over = |s: &str| (s.to_string(), json!("over"));
    assert_eq!(
        ends,
        [
            over("QMVR"),
            ("PLMF".to_string(), json!("")),
            over("GRTW"),
            over("QMVR"),
        ]
    );
}

#[tokio::test]
async fn a_note_and_what_is_wrong_are_said_and_a_full_list_loses_nothing() {
    let (w, _) = day_world(ny(12, 28, 10, 0)).await;
    let (_, v) = pick(
        &w,
        json!({"do": "note", "symbol": "QMVR", "text": " gap  and go \n"}),
    )
    .await;
    assert_eq!(v["notes"], json!({"QMVR": "gap and go"}));
    let (_, v) = pick(&w, json!({"do": "note", "symbol": "QMVR", "text": ""})).await;
    assert_eq!(v["notes"], json!({}));
    let long = "x".repeat(201);
    for bad in [
        json!({"do": "note", "symbol": "QMVR", "text": long}),
        json!({"do": "put", "symbol": "/NQ"}),
        json!({"do": "put", "symbol": ""}),
        json!({"do": "put", "symbol": "QMVR", "to": "week"}),
        json!({"do": "put", "symbol": "QMVR", "to": 999}),
        json!({"do": "buy", "symbol": "QMVR"}),
    ] {
        let (s, v) = pick(&w, bad.clone()).await;
        assert!(s.is_client_error(), "{bad} {v}");
    }

    let (_, made) = w.post("/api/watchlists", json!({"name": "Full"})).await;
    let id = made["id"].as_i64().unwrap();
    let most = store::WATCH_ITEMS_MAX;
    for i in 0..most {
        let letters = [i / 676 % 26, i / 26 % 26, i % 26];
        let sym: String = letters.iter().map(|n| (b'A' + *n as u8) as char).collect();
        let add = format!("/api/watchlists/{id}/add");
        let (s, _) = w.post(&add, json!({"symbol": sym, "kind": "stock"})).await;
        assert_eq!(s, StatusCode::OK);
    }
    pick(&w, json!({"do": "put", "symbol": "QMVR"})).await;
    let (s, _) = pick(&w, json!({"do": "put", "symbol": "QMVR", "to": id})).await;
    assert!(s.is_client_error());
    let (_, v) = w.get("/api/picks").await;
    assert_eq!(on(&v).0, json!(["QMVR"]), "still where it was");
}

#[tokio::test]
async fn every_window_hears_a_change_at_once() {
    let (w, _) = day_world(ny(12, 28, 10, 0)).await;
    let mut heard = w.app.news_live.subscribe();
    pick(&w, json!({"do": "put", "symbol": "QMVR"})).await;
    let said = heard.try_recv().unwrap();
    assert_eq!(said["picks"]["day"]["symbols"], json!(["QMVR"]));
    let (_, made) = w.post("/api/watchlists", json!({"name": "Ships"})).await;
    assert!(heard.try_recv().unwrap()["picks"].is_object());
    let id = made["id"].as_i64().unwrap();
    w.post(
        &format!("/api/watchlists/{id}/add"),
        json!({"symbol": "PLMF", "kind": "stock"}),
    )
    .await;
    assert!(heard.try_recv().unwrap()["picks"].is_object());
}
