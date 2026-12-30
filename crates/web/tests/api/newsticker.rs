//! The news ticker's cards: which headline is a press release on a stock, and the companies' logos.

use std::time::Duration;

use web::logos::picture_kind;

use super::*;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nmade up";

fn at() -> DateTime<Utc> {
    calendar::ny_time(NaiveDate::from_ymd_opt(2026, 11, 30).unwrap(), 10, 0)
}

async fn logo(w: &World, symbol: &str) -> common::Got {
    let cookie = w.cookie.lock().unwrap().clone();
    let path = format!("/api/news/logo?symbol={symbol}");
    let mut req = common::request("GET", &path, None, cookie);
    req.extensions_mut().insert(ConnectInfo(local()));
    common::answer(&w.app, req, &w.cookie).await
}

fn keep_words(got: &common::Got) -> &str {
    got.headers["cache-control"].to_str().unwrap()
}

#[tokio::test]
async fn a_logo_is_asked_for_once_and_kept() {
    let (w, _) = sec_world(at());
    assert_eq!(logo(&w, "PLMF").await.status, StatusCode::UNAUTHORIZED);
    w.set_up().await;
    let got = logo(&w, "PLMF").await;
    assert_eq!(
        (got.status, keep_words(&got)),
        (StatusCode::NO_CONTENT, "no-store")
    );

    let asked = Arc::new(Mutex::new(vec![]));
    let log = asked.clone();
    let ask = move |s: &str| {
        log.lock().unwrap().push(s.to_string());
        Ok(match s {
            "PLMF" => Some(PNG.to_vec()),
            // No picture the screen should show.
            "QMVR" => Some(b"<svg onload=x>".to_vec()),
            _ => None,
        })
    };
    // One asks for all: the others only put theirs in line.
    assert!(w.app.want_logo("PLMF"));
    for more in ["QMVR", "ZLTX", "QMVR"] {
        assert!(!w.app.want_logo(more));
    }
    w.app.logos_with(ask, Duration::ZERO).await;
    assert_eq!(*asked.lock().unwrap(), ["PLMF", "QMVR", "ZLTX"]);

    let got = logo(&w, "PLMF").await;
    assert_eq!(got.status, StatusCode::OK);
    assert_eq!(got.headers["content-type"], "image/png");
    assert_eq!(keep_words(&got), "private, max-age=604800");
    for none in ["QMVR", "ZLTX", "..%2F..%2F.env", "plmf"] {
        let got = logo(&w, none).await;
        assert_eq!(got.status, StatusCode::NO_CONTENT, "{none}");
        assert_eq!(keep_words(&got), "private, max-age=86400", "{none}");
    }
    assert_eq!(picture_kind(&[0xff, 0xd8, 0xff, 0xe0]), Some("image/jpeg"));
}

#[tokio::test]
async fn after_a_failed_logo_none_is_asked_for_ten_minutes() {
    let (w, clock) = sec_world(at());
    w.set_up().await;
    assert!(w.app.want_logo("PLMF"));
    assert!(!w.app.want_logo("QMVR"));
    let asked = Arc::new(Mutex::new(0));
    let n = asked.clone();
    let refused = move |_: &str| {
        *n.lock().unwrap() += 1;
        Err("HTTP 429".to_string())
    };
    w.app.logos_with(refused, Duration::ZERO).await;
    assert_eq!(*asked.lock().unwrap(), 1);
    assert!(!w.app.want_logo("PLMF"));
    let later = at() + chrono::Duration::minutes(11);
    clock.store(later.timestamp(), std::sync::atomic::Ordering::SeqCst);
    assert!(w.app.want_logo("PLMF"));
}

#[tokio::test]
async fn the_news_says_which_headline_is_a_press_release() {
    let (w, _) = sec_world(at());
    w.set_up().await;
    let on = ["PLMF".to_string()];
    let row = |key, headline, link| store::NewNews {
        key,
        published_at: "2026-11-30T14:59:00.000Z",
        source: "ALPACA",
        headline,
        link: Some(link),
        symbols: &on,
        topics: &[],
    };
    let rows = [
        row(
            "a",
            "Palmfield wins a contract",
            "https://www.prnewswire.com/a",
        ),
        row(
            "b",
            "Why Palmfield is up today",
            "https://www.benzinga.com/b",
        ),
    ];
    w.store.add_news(&rows, at()).unwrap();
    let (_, v) = w.get("/api/news?filter=all").await;
    let of = |words: &str| {
        let items = v["items"].as_array().unwrap();
        let i = items
            .iter()
            .find(|i| i["headline"].as_str().unwrap().contains(words));
        i.unwrap()["release"].clone()
    };
    assert_eq!((of("contract"), of("Why")), (json!(true), json!(false)));
}

#[tokio::test]
async fn the_tickers_prices_take_no_place_on_the_live_stream() {
    let (w, _) = sec_world(at());
    w.set_up().await;
    let (s, v) = w
        .post(
            "/api/setup/vendor",
            json!({
                "vendor": "alpaca",
                "key": "PKMADEUPNEWSTICKER001",
                "secret": "made-up-newsticker-secret-00000001"
            }),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    w.app.alpaca_market.use_snapshots(Arc::new(|syms, _| {
        let row = json!({"latestTrade": {"p": 5.0, "t": "2026-11-30T15:00:00Z"}});
        let rows: serde_json::Map<_, _> = syms.iter().map(|s| (s.clone(), row.clone())).collect();
        Ok(Value::from(rows).to_string().into_bytes())
    }));
    let wanted = || Vec::from_iter(w.app.alpaca_market.live_wanted());
    let (s, v) = w
        .get("/api/alpaca/quotes?glance=true&symbols=PLMF,QMVR")
        .await;
    assert_eq!(
        (s, v["quotes"][1]["last"].as_f64()),
        (StatusCode::OK, Some(5.0))
    );
    assert!(wanted().is_empty());
    w.get("/api/alpaca/quotes?symbols=PLMF").await;
    assert_eq!(wanted(), ["PLMF"]);
}
