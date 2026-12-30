use serde_json::json;

use crate::fake::{Fake, live_key, paper_key};
use crate::shapes::{AccId, MOST_PAGES, Side};
use crate::{Call, Fail, Lane, Pace};

fn acc() -> AccId {
    AccId::parse("10000001").unwrap()
}

fn live_order(id: &str, side: &str, status: &str) -> serde_json::Value {
    json!({"side": side, "order_type": "LIMIT", "order_status": status, "order_id": id, "code": "US.AAPL", "exchange": "US", "qty": "5", "price": "180.000", "create_time": 1709251200000000i64, "dealt_qty": "0", "remark": "", "session": "RTH"})
}

#[test]
fn the_paper_client_lists_accounts_with_only_signed_get_requests() {
    let f = Fake::default();
    f.paper_ok(
        Call::PaperAccounts,
        json!({"accounts": [{"account_id": "10000001", "broker_id": 0, "market_id": 100, "intra_account_id": 0, "account_type": 1, "account_title": "US Margin Account [Paper Trading]"}]}),
    );
    let a = f.paper(paper_key()).accounts(Lane::Read).unwrap();
    assert!(a[0].usable());
    let seen = f.seen();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].path, "/api/v1.0/sim-trade/accounts");
    assert_eq!(
        seen[0].header_names,
        ["X-Api-Key", "X-Timestamp", "X-Nonce", "Authorization"]
    );
}

#[test]
fn a_live_shaped_reply_on_the_paper_path_and_the_reverse_are_unknown() {
    let f = Fake::default();
    f.live_ok(Call::PaperAccounts, json!({"accounts": []}));
    let e = f.paper(paper_key()).accounts(Lane::Read).unwrap_err();
    assert!(matches!(e, Fail::Unknown(_)), "{e:?}");
    f.paper_ok(Call::LiveAccounts, json!({"accounts": []}));
    let e = f.live(live_key()).accounts(Lane::Read).unwrap_err();
    assert!(matches!(e, Fail::Unknown(_)), "{e:?}");
}

#[test]
fn live_orders_are_read_page_by_page_until_complete_and_a_sale_on_page_two_counts() {
    let f = Fake::default();
    f.live_ok(
        Call::LiveOrders,
        json!({"orders": [live_order("1", "BUY", "SUBMITTED")], "page_flag": "p2", "completed": false}),
    );
    f.live_ok(
        Call::LiveOrders,
        json!({"orders": [live_order("2", "SELL", "SUBMITTED")], "page_flag": "", "completed": true}),
    );
    let got = f.live(live_key()).orders(&acc(), Lane::Read).unwrap();
    assert_eq!(got.orders.len(), 2);
    assert_eq!(got.orders[1].side, Some(Side::Sell));
    let q: Vec<String> = f.seen().into_iter().map(|s| s.query).collect();
    assert_eq!(
        q,
        [
            "trd_market=US&page_size=100",
            "trd_market=US&page_size=100&page_flag=p2"
        ]
    );
}

#[test]
fn a_list_past_the_page_cap_is_not_read_in_full() {
    let f = Fake::default();
    f.live_ok(
        Call::LiveOrders,
        json!({"orders": [], "page_flag": "again", "completed": false}),
    );
    let e = f.live(live_key()).orders(&acc(), Lane::Read).unwrap_err();
    assert!(matches!(e, Fail::Unknown(_)), "{e:?}");
    assert!(e.words().contains("not read in full"), "{e:?}");
    assert_eq!(f.seen().len(), MOST_PAGES);
}

#[test]
fn a_failed_second_page_fails_the_whole_list() {
    let f = Fake::default();
    f.live_ok(
        Call::LiveOrders,
        json!({"orders": [live_order("1", "SELL", "SUBMITTED")], "page_flag": "p2", "completed": false}),
    );
    f.raw(Call::LiveOrders, 502, None, "bad gateway");
    assert!(f.live(live_key()).orders(&acc(), Lane::Read).is_err());
}

#[test]
fn live_history_asks_one_symbol_s_window_around_the_order() {
    let f = Fake::default();
    f.live_ok(
        Call::LiveHistory,
        json!({"orders": [live_order("9", "SELL", "FILLED_ALL")], "page_flag": "", "completed": true}),
    );
    let around = 1_765_000_000_000i64;
    let got = f
        .live(live_key())
        .history(&acc(), "AAPL", around, Lane::Read)
        .unwrap();
    assert!(got.orders[0].ended);
    let s = &f.seen()[0];
    assert_eq!(s.path, "/api/v1.0/accounts/10000001/orders_history");
    let begin = (around - 3_600_000) * 1000;
    let end = (around + 86_400_000) * 1000;
    assert_eq!(
        s.query,
        format!("trd_market=US&code=US.AAPL&start={begin}&end={end}&page_size=100")
    );
}

#[test]
fn paper_history_follows_its_cursor_and_stops_on_has_more_false() {
    let f = Fake::default();
    let row = |id: &str| json!({"order_id": id, "side": 2, "market": 2, "symbol": "AAPL", "order_type": 1, "status": 2, "qty": "5", "cum_qty": "0", "price": "1.00", "create_time": "1735603200000000", "text": "jz-mp-0123456789abcdef"});
    f.paper_page(
        Call::PaperHistory,
        json!({"orders": [row("1")]}),
        json!({"next_key": "8000001", "has_more": true}),
    );
    f.paper_page(
        Call::PaperHistory,
        json!({"orders": [row("2")]}),
        json!({"next_key": "0", "has_more": false}),
    );
    let got = f
        .paper(paper_key())
        .history(&acc(), 1_735_603_200_000, Lane::Read)
        .unwrap();
    assert_eq!(got.orders.len(), 2);
    let q: Vec<String> = f.seen().into_iter().map(|s| s.query).collect();
    assert!(q[0].starts_with("market=100&time_begin="), "{}", q[0]);
    assert_eq!(q[1], format!("{}&next_key=8000001", q[0]));
}

#[test]
fn paper_history_without_a_plain_has_more_is_not_read_in_full() {
    let row = json!({"order_id": "1", "side": 2, "market": 2, "symbol": "AAPL", "order_type": 1, "status": 2, "qty": "5", "cum_qty": "0", "price": "1.00", "create_time": "1735603200000000", "text": ""});
    for pagination in [
        None,
        Some(json!({"next_key": "0"})),
        Some(json!({"next_key": "0", "has_more": "false"})),
        Some(json!({"next_key": "0", "has_more": null})),
    ] {
        let f = Fake::default();
        match &pagination {
            Some(p) => f.paper_page(Call::PaperHistory, json!({"orders": [row]}), p.clone()),
            None => f.paper_ok(Call::PaperHistory, json!({"orders": [row]})),
        }
        let e = f
            .paper(paper_key())
            .history(&acc(), 1_735_603_200_000, Lane::Read)
            .unwrap_err();
        assert!(matches!(e, Fail::Unknown(_)), "{pagination:?}: {e:?}");
        assert!(e.words().contains("not read in full"), "{e:?}");
    }
}

#[test]
fn moomoo_s_own_words_and_titles_lose_the_key_id_and_long_numbers() {
    let f = Fake::default();
    f.raw(
        Call::PaperAccounts,
        200,
        None,
        r#"{"ret_code":-3,"ret_msg":"bad key fake-paper-app-key for 281756476993717634","error":{"code":"invalid_parameter"}}"#,
    );
    let e = f.paper(paper_key()).accounts(Lane::Read).unwrap_err();
    let w = e.words();
    assert!(
        !w.contains("fake-paper-app-key") && !w.contains("281756476993717634"),
        "{w}"
    );
    assert!(w.contains("[key]") && w.contains("…7634"), "{w}");
    let f = Fake::default();
    f.paper_ok(
        Call::PaperAccounts,
        json!({"accounts": [{"account_id": "10000001", "market_id": 100, "account_type": 1, "account_title": "fake-paper-app-key 1001283068381087"}]}),
    );
    let a = f.paper(paper_key()).accounts(Lane::Read).unwrap();
    assert_eq!(a[0].title, "[key] …1087");
    let f = Fake::default();
    f.raw(
        Call::LiveAccounts,
        200,
        None,
        r#"{"s":"error","errcode":344,"errmsg":"fake-live-app-key not for 281756476993717634"}"#,
    );
    let e = f.live(live_key()).accounts(Lane::Read).unwrap_err();
    assert_eq!(e.words(), "Moomoo LIVE answered 344: [key] not for …7634");
    let f = Fake::default();
    f.live_ok(
        Call::LiveAccounts,
        json!({"accounts": [{"account_id": 281756476993717634u64, "account_id_str": "281756476993717634", "security_firm": "FUTUINC", "enable_market": [2], "acc_type": "margin", "display_name": "fake-live-app-key 281756476993717634"}]}),
    );
    let a = f.live(live_key()).accounts(Lane::Read).unwrap();
    assert_eq!(a.accounts[0].name, "[key] …7634");
}

#[test]
fn a_key_id_with_a_long_digit_run_or_across_the_clip_is_taken_out_before_moomoo_s_words_are_cut() {
    let id = "ak_1234567890";
    let key = crate::fake::live_key_with_id(id);
    let f = Fake::default();
    f.raw(
        Call::LiveAccounts,
        200,
        None,
        &format!(r#"{{"s":"error","errcode":344,"errmsg":"bad {id} here"}}"#),
    );
    let w = f.live(key.clone()).accounts(Lane::Read).unwrap_err();
    assert_eq!(w.words(), "Moomoo LIVE answered 344: bad [key] here");
    let f = Fake::default();
    let filler = "x".repeat(195);
    f.raw(
        Call::LiveAccounts,
        200,
        None,
        &format!(r#"{{"s":"error","errcode":344,"errmsg":"{filler} {id}"}}"#),
    );
    let w = f.live(key.clone()).accounts(Lane::Read).unwrap_err();
    let w = w.words();
    assert!(!w.contains("ak_") && !w.contains("1234"), "{w}");
    let f = Fake::default();
    f.live_ok(
        Call::LiveAccounts,
        json!({"accounts": [{"account_id": 10000001u64, "account_id_str": "10000001", "security_firm": "FUTUINC", "enable_market": [2], "acc_type": "margin", "display_name": format!("{filler}{id}")}]}),
    );
    let a = f.live(key).accounts(Lane::Read).unwrap();
    assert!(
        !a.accounts[0].name.contains("ak_") && !a.accounts[0].name.contains("123"),
        "{}",
        a.accounts[0].name
    );
}

#[test]
fn a_paper_cursor_that_is_not_plain_is_not_followed() {
    let f = Fake::default();
    f.paper_page(
        Call::PaperHistory,
        json!({"orders": []}),
        json!({"next_key": "a&market=1", "has_more": true}),
    );
    let e = f
        .paper(paper_key())
        .history(&acc(), 1_735_603_200_000, Lane::Read)
        .unwrap_err();
    assert!(e.words().contains("not plain"), "{e:?}");
    assert_eq!(f.seen().len(), 1);
}

#[test]
fn a_full_read_pace_holds_reads_but_not_an_exit_lane_read() {
    let f = Fake::default();
    f.paper_ok(Call::PaperPositions, json!({"positions": []}));
    let pace = std::sync::Arc::new(Pace::new());
    let c = f.paper_paced(paper_key(), pace.clone());
    for _ in 0..crate::pace::READS_A_MINUTE {
        pace.take_room(Lane::Read).unwrap();
    }
    let e = c.holdings(&acc(), Lane::Read).unwrap_err();
    assert!(matches!(e, Fail::Held(_)), "{e:?}");
    assert!(f.seen().is_empty());
    c.holdings(&acc(), Lane::Exit).unwrap();
    assert_eq!(f.seen().len(), 1);
}

#[test]
fn the_key_id_is_never_in_a_path_or_an_error() {
    let f = Fake::default();
    f.raw(
        Call::PaperAccounts,
        401,
        None,
        r#"{"code":-12006,"trace_id":"abc"}"#,
    );
    let e = f.paper(paper_key()).accounts(Lane::Read).unwrap_err();
    assert!(matches!(e, Fail::Key(_)));
    assert!(!e.words().contains("fake-paper-app-key"));
    let f = Fake::default();
    let e = f.paper(paper_key()).accounts(Lane::Read).unwrap_err();
    assert!(!e.words().contains("fake-paper-app-key"));
    assert!(f.seen().iter().all(|s| !s.path.contains("fake")));
}

#[test]
fn live_money_is_asked_in_usd_and_max_buy_names_cash_only() {
    let f = Fake::default();
    f.live_ok(
        Call::LiveFunds,
        json!({"currency": "USD", "power": "9", "us_net_cash_power": "5", "cash": "5", "available_funds": "5", "total_assets": "9", "frozen_cash": "0"}),
    );
    f.live_ok(
        Call::LiveMaxQty,
        json!({"max_cash_buy": "37", "max_cash_and_margin_buy": "39"}),
    );
    let c = f.live(live_key());
    assert_eq!(c.funds(&acc(), Lane::Read).unwrap().cash_power, 5.0);
    assert_eq!(
        c.max_cash_buy(&acc(), "AAPL", Some(180.0), Lane::Read)
            .unwrap(),
        37.0
    );
    let q: Vec<String> = f.seen().into_iter().map(|s| s.query).collect();
    assert_eq!(
        q,
        [
            "currency=USD",
            "code=US.AAPL&order_type=LIMIT&price=180.0000"
        ]
    );
    assert!(
        c.max_cash_buy(&acc(), "AAPL261120C275000", None, Lane::Read)
            .is_err()
    );
}
