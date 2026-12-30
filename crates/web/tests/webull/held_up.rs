//! What holds a stop of Webull's up: an access that ends, a stock it does not take overnight, an
//! order it fails after taking it, a price too old, and the hours around an early close.

use super::*;

const DAY: i64 = 86_400;
const NO_NIGHT: &str = "OPENAPI_OVERNIGHT_CANT_SUPPORT_TICKER";

impl Eye {
    /// The type and the session of the last order placed.
    fn last_terms(&self) -> (String, String) {
        let n = self.w.places(self.fake());
        let b: Value = serde_json::from_str(&placed(self.fake(), n - 1)).unwrap();
        let word = |k: &str| b["new_orders"][0][k].as_str().unwrap().to_string();
        (word("order_type"), word("support_trading_session"))
    }

    fn refuse_overnight(&self) {
        let words = "The ticker does not support overnight trading".to_string();
        let no = NextPlace::RefuseAs(417, NO_NIGHT.into(), words);
        self.fake().next_place(no);
    }
}

/// The LIVE access ends by the clock just as the stop is hit. The stop stays, asks nothing, says
/// so once whatever restarts, and sells once its owner has approved a new access.
#[tokio::test]
async fn an_access_that_ends_as_the_stop_is_hit_keeps_it_and_it_sells_once_renewed() {
    let mut e = Eye::over(true).await;
    let id = e.ten_in(CASH_ACCOUNT).await;
    assert!(!e.told("access ends"), "{:?}", e.w.msgs.sent());
    e.w.approve(600).await;
    e.looks(3).await;
    assert_eq!(e.times_told("Webull access ends Dec 4 10:"), 1);
    e.w.later(700);
    let row = e.said(id).await;
    let words = row["words"].as_str().unwrap();
    assert!(
        words.starts_with("This stop cannot sell now. Webull access ended on Dec 4, 2026: press"),
        "{words}"
    );
    e.at(48.9);
    let before = e.requests();
    e.looks(4).await;
    let row = e.said(id).await;
    assert_eq!(
        (&row["status"], &row["watch"], &row["watch_words"]),
        (&json!("on"), &json!("not_checked"), &json!("Cannot sell")),
        "{row}"
    );
    let words = row["words"].as_str().unwrap();
    assert!(
        words.starts_with("Stop 49.00 hit: 48.9")
            && words.contains(" It cannot sell now. Webull access ended on Dec 4, 2026: press"),
        "{words}"
    );
    e.looks(25).await;
    assert_eq!(e.requests(), before, "Webull was asked with no access");
    assert_eq!(e.times_told("a stop cannot sell now"), 1);
    assert!(e.told("Stop 49.00 hit"), "{:?}", e.w.msgs.sent());
    e.restart().await;
    e.looks(25).await;
    assert_eq!(e.times_told("a stop cannot sell now"), 1);
    assert_eq!(e.times_told("access ends"), 1);
    assert_eq!(e.row(id).status, ExitStatus::On);
    assert!(e.sells().is_empty());

    e.w.approve(15 * DAY).await;
    e.looks(4).await;
    assert_eq!(e.sells(), ["10"], "{:?}", e.w.msgs.sent());
    assert_eq!(e.times_told("stops can sell again"), 1);
    e.fake().fill(&e.last_sale(id), 10.0, 48.9).unwrap();
    e.looks(4).await;
    assert_eq!(e.row(id).status, ExitStatus::Sold);
}

/// Webull refuses the access while its record here still reads as good.
#[tokio::test]
async fn an_access_webull_refuses_is_the_same_and_is_asked_again_by_itself() {
    let mut e = Eye::over(true).await;
    let id = e.ten_in(CASH_ACCOUNT).await;
    let end = (e.w.now() + secs(15 * DAY)).timestamp_millis();
    e.fake().token_to_trade();
    e.fake().token_is("INVALID", end);
    e.w.later(11);
    e.at(48.9);
    let before = e.requests();
    e.looks(30).await;
    // Ninety seconds: about one request in ten.
    let asked = e.requests() - before;
    assert!((3..=12).contains(&asked), "{asked}");
    let row = e.said(id).await;
    let words = row["words"].as_str().unwrap();
    assert!(
        words.starts_with("Stop 49.00 hit")
            && words.contains(" It cannot sell now. Webull does not take the LIVE access"),
        "{row}"
    );
    assert_eq!(row["status"], "on", "{row}");
    assert_eq!(e.times_told("a stop cannot sell now"), 1);
    assert!(!e.told("has not answered"), "{:?}", e.w.msgs.sent());
    assert!(e.sells().is_empty());
    e.fake().token_is("NORMAL", end);
    e.looks(8).await;
    assert_eq!(e.sells(), ["10"], "{:?}", e.w.msgs.sent());
    assert_eq!(e.times_told("stops can sell again"), 1);
}

/// "No access" and "too many requests" are no word on the order: they never count as refusals.
#[tokio::test]
async fn a_sale_answered_401_or_429_is_tried_again_and_never_counts_as_refused() {
    for live in [false, true] {
        for status in [401, 429] {
            let mut e = Eye::over(live).await;
            let id = e.ten_in(CASH_ACCOUNT).await;
            for _ in 0..3 {
                let no = NextPlace::RefuseAs(status, "NOT_NOW".into(), "not now".into());
                e.fake().next_place(no);
            }
            e.at(48.9);
            e.looks(22).await;
            let row = e.row(id);
            assert_eq!(row.status, ExitStatus::Selling, "{:?}", e.w.msgs.sent());
            assert_eq!(e.sells(), ["10", "10", "10", "10"]);
            assert_eq!(row.sales.len(), 4);
            assert!(e.fake().order(&e.last_sale(id)).is_some());
        }
    }
}

/// A SELL by hand that never got there, with no stop on the stock: named while it holds its shares,
/// and let go once its day is over and Webull has said twice that it has none.
#[tokio::test]
async fn a_lost_sell_is_let_go_after_its_day_with_no_stop_on_the_stock() {
    for live in [false, true] {
        let mut e = Eye::over(live).await;
        e.fake().hold(MARGIN_ACCOUNT, "SPY", 10.0, 50.0);
        e.fake().hold(CASH_ACCOUNT, "SPY", 10.0, 50.0);
        let (lost, _) = e.shown(sell_in(MARGIN_ACCOUNT, "4")).await;
        let cut = NextPlace::LostBeforeKept("cut off".into());
        e.fake().next_place(cut);
        assert_eq!(e.go(&lost).await.1["status"], "unclear");
        e.looks(60).await;
        assert_eq!(e.order(&lost).status, "unclear", "not five minutes yet");
        let named = "SPY shares still wait on an unanswered SELL of 4 from Dec 4.";
        let no = e.refused(sell_in(MARGIN_ACCOUNT, "10")).await;
        assert!(no.contains("10 held, 4 working to sell"), "{no}");
        assert!(no.contains(named), "{no}");
        // The other account's shares are its own.
        e.shown(sell_in(CASH_ACCOUNT, "10")).await;

        // Monday.
        e.w.later(3 * DAY);
        if live {
            e.w.approve(15 * DAY).await;
        }
        e.looks(2).await;
        assert_eq!(e.order(&lost).status, "unclear", "one answer is not two");
        e.looks(30).await;
        assert_eq!(e.order(&lost).status, "not_sent");
        let said = "Webull has no such order, asked twice: the SELL of 4 from Dec 4 never reached it. It holds no shares now.";
        assert_eq!(e.times_told(said), 1, "{:?}", e.w.msgs.sent());
        let before = e.requests();
        e.looks(60).await;
        assert_eq!(e.requests(), before);
        let sale = e.sent(sell_in(MARGIN_ACCOUNT, "10")).await;
        assert!(e.fake().order(&sale.client_order_id).is_some());
    }
}

/// On its own day it is let go once Webull has said for five minutes that it has no such order.
#[tokio::test]
async fn a_lost_sell_can_be_sold_again_the_same_day() {
    for live in [false, true] {
        let mut e = Eye::over(live).await;
        e.fake().hold(MARGIN_ACCOUNT, "SPY", 10.0, 50.0);
        let (lost, _) = e.shown(sell_in(MARGIN_ACCOUNT, "4")).await;
        let cut = NextPlace::LostBeforeKept("cut off".into());
        e.fake().next_place(cut);
        assert_eq!(e.go(&lost).await.1["status"], "unclear");
        e.looks(40).await;
        let no = e.refused(sell_in(MARGIN_ACCOUNT, "10")).await;
        let checking = "from Dec 4. Checking with Webull whether your sale of 4 arrived. If it did not, you can sell again at 10:0";
        assert!(no.contains(checking), "{no}");
        e.fake().lose(Call::Order, "no answer");
        e.looks(80).await;
        assert_eq!(
            e.order(&lost).status,
            "unclear",
            "no answer is no word on it"
        );
        e.fake().answer_again(Call::Order);
        e.looks(11).await;
        assert_eq!(e.order(&lost).status, "not_sent");
        let said = "Webull has no such order, asked for 5 minutes: the SELL of 4 from Dec 4 never reached it. It holds no shares now.";
        assert_eq!(e.times_told(said), 1, "{:?}", e.w.msgs.sent());
        let sale = e.sent(sell_in(MARGIN_ACCOUNT, "10")).await;
        assert!(e.fake().order(&sale.client_order_id).is_some());
    }
}

/// It is asked for until Webull says something of it, so its line and its Cancel never say that it
/// is not read any more.
#[tokio::test]
async fn a_lost_sell_still_asked_for_a_day_on_is_not_said_to_be_read_no_more() {
    let mut e = Eye::over(true).await;
    e.fake().hold(MARGIN_ACCOUNT, "SPY", 10.0, 50.0);
    let (lost, _) = e.shown(sell_in(MARGIN_ACCOUNT, "4")).await;
    let cut = NextPlace::LostBeforeKept("cut off".into());
    e.fake().next_place(cut);
    e.fake().lose(Call::Order, "no answer");
    assert_eq!(e.go(&lost).await.1["status"], "unclear");
    e.w.later(2 * DAY);
    e.looks(1).await;
    let id = json!(e.order(&lost).id);
    let v = e.ticket().await;
    let rows = v["orders"].as_array().unwrap();
    let row = rows.iter().find(|r| r["id"] == id).unwrap();
    let words = row["words"].as_str().unwrap();
    let said = "Checking with Webull whether your sale of 4 arrived. The last check got no answer, so it is asked again.";
    assert!(words.ends_with(said), "{row}");
    assert_eq!(row["state"], "unclear", "{row}");
    let (_, v) =
        e.w.post("/api/webull/live/cancel", json!({ "id": id }))
            .await;
    assert_eq!(v["ok"], false, "{v}");
    assert!(!v.to_string().contains("no longer read"), "{v}");
}

/// Webull has it after all: it is put back as what it is, holds its shares again, and its owner is
/// told at once.
#[tokio::test]
async fn a_sell_let_go_that_turns_up_is_put_back_and_told() {
    for live in [false, true] {
        let mut e = Eye::over(live).await;
        e.fake().hold(MARGIN_ACCOUNT, "SPY", 10.0, 50.0);
        let (lost, _) = e.shown(sell_in(MARGIN_ACCOUNT, "4")).await;
        let cut = NextPlace::LostBeforeKept("cut off".into());
        e.fake().next_place(cut);
        assert_eq!(e.go(&lost).await.1["status"], "unclear");
        e.looks(101).await;
        assert_eq!(e.order(&lost).status, "not_sent");
        e.fake().arrive();
        e.looks(21).await;
        assert_eq!(e.order(&lost).status, "sent");
        let said = "Webull has the SELL of 4 from Dec 4 after all: it is working now and holds its shares again.";
        assert_eq!(e.times_told(said), 1, "{:?}", e.w.msgs.sent());
        let no = e.refused(sell_in(MARGIN_ACCOUNT, "10")).await;
        assert!(no.contains("10 held, 4 working to sell"), "{no}");
    }
}

/// Webull may not show a sale it has just accepted: its "no such order" frees no shares of one sent
/// less than five minutes ago.
#[tokio::test]
async fn a_sale_webull_does_not_show_yet_holds_its_shares_for_five_minutes() {
    for live in [false, true] {
        let e = Eye::over(live).await;
        e.fake().hold(MARGIN_ACCOUNT, "SPY", 10.0, 50.0);
        let sale = e.sent(sell_in(MARGIN_ACCOUNT, "4")).await;
        e.fake().forget(&sale.client_order_id);
        for _ in 0..20 {
            e.ticket().await;
            let no = e.refused(sell_in(MARGIN_ACCOUNT, "10")).await;
            assert!(no.contains("10 held, 4 working to sell"), "{no}");
        }
        e.w.later(80);
        for _ in 0..3 {
            e.ticket().await;
        }
        e.shown(sell_in(MARGIN_ACCOUNT, "10")).await;
    }
}

/// A row that does not say how many are held is no sign that none are gone.
#[tokio::test]
async fn a_lost_sell_is_kept_while_webull_does_not_say_how_many_are_held() {
    let mut e = Eye::over(false).await;
    e.fake().hold(MARGIN_ACCOUNT, "SPY", 10.0, 50.0);
    let (lost, _) = e.shown(sell_in(MARGIN_ACCOUNT, "4")).await;
    let cut = NextPlace::LostBeforeKept("cut off".into());
    e.fake().next_place(cut);
    assert_eq!(e.go(&lost).await.1["status"], "unclear");
    e.fake().hold(MARGIN_ACCOUNT, "SPY", 0.0, 50.0);
    e.fake().hold_unsaid(MARGIN_ACCOUNT, "SPY", 6.0, 50.0);
    e.looks(130).await;
    assert_eq!(e.order(&lost).status, "unclear", "{:?}", e.w.msgs.sent());
}

/// A sale Webull took holds its shares while the read of it alone fails, however long.
#[tokio::test]
async fn a_sale_webull_took_holds_its_shares_while_it_does_not_read() {
    let e = Eye::over(false).await;
    e.fake().hold(MARGIN_ACCOUNT, "SPY", 10.0, 50.0);
    let sale = e.sent(sell_in(MARGIN_ACCOUNT, "4")).await;
    e.fake().forget(&sale.client_order_id);
    e.w.later(400);
    e.fake().lose(Call::Order, "no answer");
    for _ in 0..5 {
        e.ticket().await;
    }
    let no = e.refused(sell_in(MARGIN_ACCOUNT, "10")).await;
    assert!(no.contains("10 held, 4 working to sell"), "{no}");
}

/// While the open orders do not read, Webull's "no such order" alone lets nothing be sold.
#[tokio::test]
async fn no_webull_sale_goes_out_while_its_open_orders_do_not_read() {
    let e = Eye::over(false).await;
    e.fake().hold(MARGIN_ACCOUNT, "SPY", 10.0, 50.0);
    let sale = e.sent(sell_in(MARGIN_ACCOUNT, "4")).await;
    e.fake().forget(&sale.client_order_id);
    e.w.later(400);
    e.fake().lose(Call::OpenOrders, "no answer");
    for _ in 0..5 {
        e.ticket().await;
    }
    let (s, v) = e.ask(sell_in(MARGIN_ACCOUNT, "10")).await;
    assert_ne!(s, StatusCode::OK, "{v}");
    assert!(err(&v).contains("no answer"), "{v}");
}

/// Not taken overnight: told at once, not tried again all night, and tried again in the morning.
#[tokio::test]
async fn a_stock_webull_takes_no_overnight_order_for_waits_for_the_morning() {
    for live in [false, true] {
        let mut e = Eye::over(live).await;
        let id = e.ten_in(CASH_ACCOUNT).await;
        // Monday, 2:00 am.
        e.w.later(2 * DAY + 16 * 3600);
        e.refuse_overnight();
        e.at(48.9);
        // Outside regular hours the two readings are 10 seconds apart.
        e.looks(6).await;
        assert_eq!(e.sells(), ["10"], "{:?}", e.w.msgs.sent());
        assert_eq!(e.last_terms(), ("LIMIT".into(), "NIGHT".into()));
        let words = "Webull does not take SPY overnight, so it was NOT sold. It is tried again from 4:00 am.";
        assert_eq!(e.times_told(words), 1, "{:?}", e.w.msgs.sent());
        assert_eq!(e.said(id).await["words"], words);
        e.looks(20).await;
        e.restart().await;
        e.looks(20).await;
        assert_eq!(e.sells(), ["10"]);
        assert_eq!(e.row(id).status, ExitStatus::Selling);
        assert!(!e.told("NEEDS YOU"), "{:?}", e.w.msgs.sent());
        // 4:00 am and a little.
        let day = 2 * DAY + 18 * 3600 + 10;
        let now = e.w.offset.load(Ordering::SeqCst);
        e.w.later(day - now);
        e.looks(3).await;
        assert_eq!(e.sells(), ["10", "10"], "{:?}", e.w.msgs.sent());
        assert_eq!(e.last_terms(), ("LIMIT".into(), "ALL".into()));
        // One real refusal is not two.
        e.fake().move_to(&e.last_sale(id), "FAILED").unwrap();
        e.looks(8).await;
        assert_eq!(e.sells().len(), 3, "{:?}", e.w.msgs.sent());
        assert_eq!(e.row(id).status, ExitStatus::Selling);
    }
}

/// A target is held back the same way, and its owner's Sell now is tried all the same.
#[tokio::test]
async fn a_target_not_taken_overnight_waits_too_and_sell_now_does_not() {
    let mut e = Eye::over(false).await;
    e.filled(buy_in(CASH_ACCOUNT, "10", "50", pct("2", "4")), 50.0)
        .await;
    e.at(50.0);
    e.ticket().await;
    e.looks(1).await;
    let id = e.open_in(CASH_ACCOUNT).id;
    e.w.later(2 * DAY + 16 * 3600);
    e.refuse_overnight();
    e.at(52.1);
    e.looks(20).await;
    assert_eq!(e.sells(), ["10"], "{:?}", e.w.msgs.sent());
    assert_eq!(e.row(id).status, ExitStatus::On);
    assert_eq!(e.times_told("does not take SPY overnight"), 1);
    e.refuse_overnight();
    let b = json!({"id": id, "version": e.row(id).version});
    let (s, v) = e.w.post("/api/webull/exits/sell-now", b).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    for _ in 0..200 {
        if e.sells().len() > 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    e.looks(10).await;
    assert_eq!(e.sells(), ["10", "10"], "{:?}", e.w.msgs.sent());
}

/// "Accepted" is not the end: Webull can still fail the order, and gives no reason with it.
#[tokio::test]
async fn an_order_that_fails_after_it_was_accepted_is_tried_once_more() {
    for live in [false, true] {
        let mut e = Eye::over(live).await;
        let id = e.selling_in(CASH_ACCOUNT).await;
        e.fake().move_to(&e.last_sale(id), "FAILED").unwrap();
        e.looks(6).await;
        assert_eq!(e.sells(), ["10", "10"], "{:?}", e.w.msgs.sent());
        assert_eq!(e.row(id).status, ExitStatus::Selling);
        e.fake().move_to(&e.last_sale(id), "FAILED").unwrap();
        e.looks(8).await;
        assert_eq!(e.row(id).status, ExitStatus::NeedsYou);
        assert_eq!(e.row(id).qty, "10");
        assert!(e.told("Webull refused the sale twice. It gave no reason."));
        e.looks(8).await;
        assert_eq!(e.sells(), ["10", "10"]);
    }
}

/// A price too old is never sold by, and the owner is told of it.
#[tokio::test]
async fn an_old_price_never_sells() {
    for live in [false, true] {
        let mut e = Eye::over(live).await;
        let id = e.ten_in(CASH_ACCOUNT).await;
        e.age.store(900, Ordering::SeqCst);
        e.at(40.0);
        e.looks(25).await;
        assert!(e.sells().is_empty());
        assert_eq!(e.row(id).status, ExitStatus::On);
        assert_eq!(e.times_told("too old to sell by"), 1);
        assert_eq!(e.said(id).await["watch"], "not_checked");
        e.age.store(0, Ordering::SeqCst);
        e.looks(3).await;
        assert_eq!(e.sells(), ["10"], "{:?}", e.w.msgs.sent());
    }
}

/// The day before Christmas closes at 1:00 pm, and after hours end at 5:00 pm.
#[tokio::test]
async fn on_a_day_that_closes_at_one_the_sale_is_the_one_of_its_hour() {
    for live in [false, true] {
        for (after_ten, sold) in [
            // 12:50 pm: at the market, the part after the whole shares.
            (2 * 3600 + 50 * 60, Some(("MARKET", "CORE"))),
            // 1:00:30 pm: a limit, whole shares only.
            (3 * 3600 + 30, Some(("LIMIT", "ALL"))),
            // 5:01 pm: closed.
            (7 * 3600 + 60, None),
        ] {
            let mut e = Eye::over(live).await;
            if live {
                e.w.approve(40 * DAY).await;
            }
            let id = e.ten_and("0.5").await;
            let now = e.w.offset.load(Ordering::SeqCst);
            e.w.later(20 * DAY + after_ten - now);
            e.at(48.9);
            e.looks(8).await;
            let Some((kind, session)) = sold else {
                assert!(e.sells().is_empty());
                let row = e.said(id).await;
                assert_eq!(row["watch"], "closed", "{row}");
                continue;
            };
            assert_eq!(e.sells(), ["10"], "{:?}", e.w.msgs.sent());
            assert_eq!(e.last_terms(), (kind.into(), session.into()));
            e.fake().fill(&e.last_sale(id), 10.0, 48.9).unwrap();
            e.looks(8).await;
            if session == "CORE" {
                assert_eq!(e.sells(), ["10", "0.5"], "{:?}", e.w.msgs.sent());
            } else {
                assert_eq!(e.sells(), ["10"]);
                assert_eq!(e.row(id).status, ExitStatus::Sold);
                assert!(e.told("0.5 of a share is left"), "{:?}", e.w.msgs.sent());
            }
        }
    }
}

/// The account is being read when the stop is hit, and Webull is slow. Nothing failed: the sale
/// waits for that read and goes at the next look.
#[tokio::test]
async fn a_stop_hit_while_a_slow_read_runs_sells_once_the_read_ends() {
    let mut e = Eye::over(false).await;
    let id = e.ten_in(CASH_ACCOUNT).await;
    // The second of the two prices under the stop comes with the minute's read of the account.
    e.w.later(54);
    e.at(48.9);
    e.looks(1).await;
    let slow = Duration::from_secs(7);
    *e.peek().delay.lock().unwrap() = Some((Call::Positions, slow));
    e.looks(1).await;
    assert!(e.sells().is_empty());
    let row = e.said(id).await;
    let words = "The account is still being read, so nothing was sent yet.";
    assert_eq!(row["words"], words, "{row}");
    *e.peek().delay.lock().unwrap() = None;
    e.looks(1).await;
    assert_eq!(e.sells(), ["10"], "{:?}", e.w.msgs.sent());
}

/// A read that fails is another thing: it says so, and waits before the next try.
#[tokio::test]
async fn a_stop_whose_account_does_not_read_says_so() {
    let mut e = Eye::over(false).await;
    let id = e.ten_in(CASH_ACCOUNT).await;
    e.w.later(15);
    e.at(48.9);
    e.looks(1).await;
    *e.peek().fail_once.lock().unwrap() = Some(Call::Positions);
    e.looks(1).await;
    assert!(e.sells().is_empty());
    assert_eq!(
        e.said(id).await["words"],
        "The account could not be read, so nothing was sent. Trying again."
    );
    e.looks(3).await;
    assert_eq!(e.sells(), ["10"], "{:?}", e.w.msgs.sent());
}
