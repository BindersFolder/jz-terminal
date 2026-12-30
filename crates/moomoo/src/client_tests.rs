use std::sync::Arc;

use serde_json::json;

use crate::fake::{Fake, keys};
use crate::shapes::BarAsk;
use crate::{Call, Fail, Pace};

#[test]
fn a_quote_read_posts_one_code_list_and_signs_what_it_sent() {
    let f = Fake::default();
    f.whole(
        Call::StockQuote,
        json!({"ret_code": 0, "ret_msg": "success",
            "data": {"quote_list": [{"code": "US.AAPL", "last_price": 180.0, "prev_close_price": 179.0}]},
            "skipped": [{"code": "US.ZZZZ", "reason": "invalid_symbol"}]}),
    );
    let c = f.client(keys());
    let (q, skipped) = c.quotes(&["AAPL".into(), "ZZZZ".into()]).unwrap();
    assert_eq!(q.len(), 1);
    assert_eq!(skipped, vec!["ZZZZ".to_string()]);
    let s = &f.seen()[0];
    assert_eq!(s.path, "/api/v1.0/quote/stock-quote");
    assert_eq!(
        s.body.as_deref(),
        Some(r#"{"code_list":["US.AAPL","US.ZZZZ"]}"#)
    );
    assert_eq!(
        s.header_names,
        vec!["X-Api-Key", "X-Timestamp", "X-Nonce", "Authorization"]
    );
    assert!(s.timestamp.parse::<i64>().unwrap() > 1_700_000_000_000);
    assert!(c.quotes(&["../x".into()]).is_err());
    assert_eq!(f.seen().len(), 1, "a refused symbol is never sent");
}

#[test]
fn a_limit_answered_with_http_200_holds_every_read_for_its_retry_after() {
    let f = Fake::default();
    f.answer(
        Call::Permissions,
        200,
        Some(3),
        json!({"ret_code": -11, "ret_msg": "rate limit exceeded", "error": {"code": "rate_limited", "message": "too many requests, retry after 3s"}}),
    );
    let pace = Arc::new(Pace::new(50));
    let c = f.client_paced(keys(), pace.clone());
    let e = c.permissions().unwrap_err();
    assert!(
        matches!(e, Fail::Held(_)) && e.words().contains("3 seconds"),
        "{e}"
    );
    assert!(pace.cooling_s().is_some());
    let e = c.sub_quota().unwrap_err();
    assert!(e.words().contains("held back"), "{e}");
    assert_eq!(f.seen().len(), 1, "nothing was asked while held");
}

#[test]
fn http_429_and_minus_12011_hold_reads_for_a_minute() {
    for (status, body) in [
        (429, json!({"ret_code": -12011, "ret_msg": "rate limited"})),
        (200, json!({"ret_code": -12011, "ret_msg": "rate limited"})),
    ] {
        let f = Fake::default();
        f.answer(Call::Permissions, status, None, body);
        let pace = Arc::new(Pace::new(50));
        let c = f.client_paced(keys(), pace.clone());
        assert!(c.permissions().unwrap_err().words().contains("60 seconds"));
        assert!(pace.cooling_s().unwrap() > 50);
    }
}

#[test]
fn a_used_up_quota_is_said_plainly_and_a_refused_key_never_shows_the_key() {
    let f = Fake::default();
    f.whole(
        Call::HistoryKline,
        json!({"ret_code": -12, "ret_msg": "history quota exceeded", "error": {"code": "history_quota_exceeded"}}),
    );
    let c = f.client(keys());
    let ask = BarAsk {
        ktype: 2,
        autype: 1,
        extended: 0,
        end: chrono::NaiveDate::from_ymd_opt(2026, 12, 15).unwrap(),
        want: 10,
        pages: 2,
    };
    let e = c.bars("AAPL", &ask).unwrap_err();
    assert!(
        matches!(e, Fail::Quota(_)) && e.words().contains("7 days"),
        "{e}"
    );
    f.answer(Call::Permissions, 200, None, json!({"ret_code": -9, "ret_msg": "fake-app-key denied", "error": {"code": "permission_denied", "message": "fake-app-key denied"}}));
    let e = c.permissions().unwrap_err();
    assert!(
        !e.words().contains("fake-app-key") && e.words().contains("[key]"),
        "{e}"
    );
    f.answer(
        Call::SubQuota,
        401,
        None,
        json!({"ret_code": -12006, "ret_msg": "auth failed"}),
    );
    assert!(c.sub_quota().unwrap_err().words().contains("clock"));
}

#[test]
fn history_walks_back_with_the_page_token_then_next_time_and_keeps_the_newest() {
    let f = Fake::default();
    let page = |t0: i64, more: bool, token: Option<&str>| {
        let mut p = json!({"has_more": more});
        if let Some(t) = token {
            p["next_page_token"] = json!(t);
        }
        json!({"ret_code": 0, "ret_msg": "success",
            "data": {"volume_precision": 0, "next_time": t0 - 1000,
                "kline_list": [
                    {"time_key": t0, "open": 1, "high": 1, "low": 1, "close": 1, "volume": 5},
                    {"time_key": t0 + 60_000, "open": 2, "high": 2, "low": 2, "close": 2, "volume": 5}]},
            "pagination": p})
    };
    f.whole(
        Call::HistoryKline,
        page(
            3_000_000,
            true,
            Some("0123456789abcdef0123456789abcdef0123456789abcdef"),
        ),
    );
    f.whole(Call::HistoryKline, page(2_000_000, true, None));
    f.whole(Call::HistoryKline, page(1_000_000, false, None));
    let c = f.client(keys());
    let ask = BarAsk {
        ktype: 1,
        autype: 0,
        extended: 1,
        end: chrono::NaiveDate::from_ymd_opt(2026, 12, 15).unwrap(),
        want: 5,
        pages: 5,
    };
    let bars = c.bars("AAPL", &ask).unwrap();
    assert_eq!(bars.len(), 5);
    assert!(bars.windows(2).all(|w| w[0].time_ms < w[1].time_ms));
    assert_eq!(bars.last().unwrap().time_ms, 3_060_000);
    let seen = f.seen();
    assert_eq!(seen.len(), 3);
    assert_eq!(seen[0].path, "/api/v1.0/quote/US.AAPL/history-kline");
    assert_eq!(
        seen[0].query,
        "end=2026-12-15&ktype=1&autype=0&num=5&extended_time=1"
    );
    assert!(
        seen[1]
            .query
            .ends_with("&page_token=0123456789abcdef0123456789abcdef0123456789abcdef")
    );
    assert!(seen[1].query.starts_with(&seen[0].query));
    assert!(seen[2].query.contains("next_time=1999000") && !seen[2].query.contains("end="));
}

#[test]
fn a_book_asks_one_code_without_a_depth_so_moomoo_gives_all_it_allows() {
    let f = Fake::default();
    f.ok(Call::OrderBook, json!([{"code": "US.NVDA", "books": [{"exchange": "NASDAQ", "bid_list": [{"price": 1.0, "volume": 2}], "ask_list": []}]}]));
    let c = f.client(keys());
    let b = c.book("nvda").unwrap();
    assert_eq!(b.venues[0].exchange, "NASDAQ");
    assert_eq!(f.seen()[0].body.as_deref(), Some(r#"{"code":"US.NVDA"}"#));
    f.ok(
        Call::RtTicker,
        json!({"volume_precision": 0, "ticker_list": []}),
    );
    c.ticks("NVDA", 9999).unwrap();
    assert_eq!(f.seen()[1].query, "num=750");
}

#[test]
fn the_shared_pace_sits_under_moomoos_address_limit() {
    let (_, ceiling, _) = crate::Client::shared_used();
    assert!(ceiling < 100);
}
