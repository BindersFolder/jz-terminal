//! A stock that meets all five pillars: told on every page once a day, on a list or not.

use web::scanner::feed::News;

use super::*;

fn at() -> DateTime<Utc> {
    calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 7).unwrap(), 10, 0)
}

/// GAIN with a float typed in by hand, so that its news alone decides the fifth pillar.
async fn gain_world(
    news: fn(DateTime<Utc>, DateTime<Utc>) -> News,
) -> (World, web::scanner::feed::Sources) {
    let w = scanner_world(at()).await;
    let feed = Arc::new(GainFeed {
        name: "five-standin",
        news,
        snapshot: not_offered,
    });
    let float = json!({"symbol": "GAIN", "shares": 3_200_000});
    let (s, v) = w.post("/api/scanner/float", float).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    (w, one_source(&feed))
}

fn rounds(w: &World, src: &web::scanner::feed::Sources, from: i64) {
    rounds_at(w, src, from, 4);
}

/// With the daily list's line at `line` pillars.
fn rounds_at(w: &World, src: &web::scanner::feed::Sources, from: i64, line: u8) {
    let mut set = web::scanner::engine::Settings {
        on: true,
        ..Default::default()
    };
    set.daily.line = line;
    for i in from..from + 8 {
        scanner_round(w, src, &set, at() + chrono::Duration::seconds(i * 5));
    }
}

fn told_five(rx: &mut tokio::sync::broadcast::Receiver<Value>) -> Vec<Value> {
    std::iter::from_fn(|| rx.try_recv().ok())
        .filter_map(|v| v.get("five").cloned())
        .collect()
}

async fn five_alerts(w: &World) -> usize {
    let (_, a) = w.get("/api/scanner/alerts").await;
    let all = a["alerts"].as_array().unwrap();
    all.iter().filter(|x| x["kind"] == "all_five").count()
}

async fn messages(w: &World) -> Vec<String> {
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let sent = w.msgs.sent();
    sent.into_iter().filter(|m| m.contains("GAIN")).collect()
}

#[tokio::test]
async fn a_stock_with_all_five_is_told_once_to_every_window_with_no_list_asked() {
    let (w, src) = gain_world(|_, now| News::Found {
        headline: "GAIN wins a contract".into(),
        source: "GLOBENEWSWIRE".into(),
        at: now - chrono::Duration::minutes(10),
        id: "1".into(),
        screen_only: false,
    })
    .await;
    let mut windows = [w.app.news_live.subscribe(), w.app.news_live.subscribe()];
    rounds(&w, &src, 0);
    let (_, body) = w.get("/api/scanner").await;
    assert_eq!(body["rows"][0]["score"]["met"], 5, "{body}");
    for rx in &mut windows {
        let told = told_five(rx);
        assert_eq!(told.len(), 1, "{told:?}");
        assert_eq!(told[0]["symbol"], "GAIN");
        assert!(told[0]["change"].as_str().unwrap().starts_with('+'));
        let words = told[0]["words"].as_str().unwrap();
        assert!(words.starts_with("All 5 pillars: $"), "{words}");
        assert!(words.contains("3.2M float, contract news"), "{words}");
    }
    assert_eq!(five_alerts(&w).await, 1);
    let sent = messages(&w).await;
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert!(sent[0].starts_with("Scanner: GAIN REACHED 4/5. MET 4/5,"));
    assert!(sent[1].starts_with("Scanner: GAIN ALL 5 PILLARS. +"));
    // It stays at five: nothing more is said.
    rounds(&w, &src, 8);
    assert!(told_five(&mut windows[0]).is_empty());
    assert_eq!(five_alerts(&w).await, 1);
    assert!(w.port.placed.lock().unwrap().is_empty());
}

#[tokio::test]
async fn one_message_not_two_when_the_daily_line_says_five_at_the_same_moment() {
    let (w, src) = gain_world(|_, now| News::Found {
        headline: "GAIN wins a contract".into(),
        source: "GLOBENEWSWIRE".into(),
        at: now - chrono::Duration::minutes(10),
        id: "1".into(),
        screen_only: false,
    })
    .await;
    rounds_at(&w, &src, 0, 5);
    assert_eq!(five_alerts(&w).await, 1);
    let sent = messages(&w).await;
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(sent[0].starts_with("Scanner: GAIN REACHED 5/5. MET 5/5,"));
}

#[tokio::test]
async fn alpacas_headline_makes_the_fifth_on_the_screen_alone() {
    let (w, src) = gain_world(|since, _| News::Found {
        headline: "GAIN screen-only story".into(),
        source: "ALPACA".into(),
        at: since + chrono::Duration::hours(1),
        id: "alp-gain".into(),
        screen_only: true,
    })
    .await;
    let mut window = w.app.news_live.subscribe();
    rounds(&w, &src, 0);
    assert_eq!(told_five(&mut window).len(), 1);
    assert_eq!(five_alerts(&w).await, 1);
    for m in messages(&w).await {
        assert!(!m.contains("5/5") && !m.contains("ALL 5"), "{m}");
    }
    let asked = json!({"rows": 30});
    let askj = w.app.run_tool("get_scanner", &asked).await.unwrap();
    let askj = askj.to_string();
    assert!(
        !askj.contains("all_five") && !askj.contains("ALL 5"),
        "{askj}"
    );
}

#[tokio::test]
async fn its_chip_switches_it_off_and_four_pillars_are_not_enough() {
    let news: fn(DateTime<Utc>, DateTime<Utc>) -> News =
        |_, _| News::NotChecked { why: "w".into() };
    let (w, src) = gain_world(news).await;
    let mut window = w.app.news_live.subscribe();
    rounds(&w, &src, 0);
    assert!(told_five(&mut window).is_empty());
    assert_eq!(five_alerts(&w).await, 0);

    let (w, src) = gain_world(|_, now| News::Found {
        headline: "GAIN wins a contract".into(),
        source: "GLOBENEWSWIRE".into(),
        at: now - chrono::Duration::minutes(10),
        id: "1".into(),
        screen_only: false,
    })
    .await;
    let off = json!({"alerts_off": ["all_five"]});
    let (s, v) = w.post("/api/scanner/settings", off).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let mut window = w.app.news_live.subscribe();
    rounds(&w, &src, 0);
    assert!(told_five(&mut window).is_empty());
    assert_eq!(five_alerts(&w).await, 0);
}
