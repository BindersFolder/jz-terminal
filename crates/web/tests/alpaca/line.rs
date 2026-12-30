use super::*;

/// How long a chart's line stays open, looked at for so long; None where it is open still.
async fn ends(w: &World, sym: &str, within: Duration) -> Option<Duration> {
    let cookie = w.cookie.lock().unwrap().clone().unwrap();
    let ask = Request::builder()
        .uri(format!("/api/alpaca/stream?symbol={sym}"))
        .header("cookie", cookie)
        .extension(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 4))))
        .body(Body::empty())
        .unwrap();
    let res = web::router(w.app.clone()).oneshot(ask).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let from = std::time::Instant::now();
    let all = axum::body::to_bytes(res.into_body(), usize::MAX);
    let all = tokio::time::timeout(within, all).await.ok()?.unwrap();
    assert!(String::from_utf8_lossy(&all).contains("event: ready"));
    Some(from.elapsed())
}

#[tokio::test]
async fn a_chart_whose_stock_gets_no_live_prices_has_its_line_ended() {
    let w = world();
    w.set_up().await;
    let quote = json!([{"T": "q", "S": "ABCD", "bp": 5.0, "ap": 5.01}]);
    web::haltlines::stream_for_tests(&w.app, Some("iex"), &quote);
    let within = Duration::from_secs(12);
    let (carried, left_out) = tokio::join!(ends(&w, "ABCD", within), ends(&w, "WXYZ", within));
    assert_eq!(carried, None, "its prices arrive");
    let left_out = left_out.expect("the line of a stock left out stays open and says nothing");
    assert!(left_out > Duration::from_secs(5), "{left_out:?}");
}
