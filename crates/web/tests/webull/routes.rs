//! Webull's stops as the pages ask for them: their own routes, the switch for real money, and the
//! trading switches that end them.

use super::*;

const PREVIEW: &str = "/api/webull/exits/preview";
const START: &str = "/api/webull/exits/start";
const MOVE: &str = "/api/webull/exits/move";
const SELL_NOW: &str = "/api/webull/exits/sell-now";
const REMOVE: &str = "/api/webull/exits/remove";
const RESUME: &str = "/api/webull/exits/resume";
const OFF_ALL: &str = "/api/webull/exits/off-all";
const LIVE: &str = "/api/webull/live/exits";

impl Eye {
    fn word(&self) -> &'static str {
        if self.live { "live" } else { "paper" }
    }

    fn protect(&self, account: &str, plan: Value) -> Value {
        json!({"mode": self.word(), "account": account, "symbol": "SPY", "plan": plan})
    }

    async fn done(&self, path: &str, b: Value) -> Value {
        let (s, v) = self.w.post(path, b).await;
        assert_eq!(s, StatusCode::OK, "{path}: {v}");
        v
    }

    async fn no(&self, path: &str, b: Value) -> String {
        let (s, v) = self.w.post(path, b).await;
        assert!(s.is_client_error(), "{path}: {s} {v}");
        err(&v)
    }

    async fn trading(&self, b: Value) -> Value {
        self.done(&self.path("trading"), b).await
    }

    async fn trades(&self) -> bool {
        self.w.get(&self.path("trading")).await.1["on"] == true
    }
}

fn ids_of(rows: &Value) -> Vec<i64> {
    let rows = rows.as_array().unwrap().iter();
    rows.map(|r| r["id"].as_i64().unwrap()).collect()
}

#[tokio::test]
async fn protect_covers_what_the_account_named_holds_and_starts_once() {
    for live in [false, true] {
        let e = Eye::over(live).await;
        // The first CASH account holds more of it, and is not the one named.
        e.fake().hold(CASH_ACCOUNT, "SPY", 100.0, 40.0);
        e.fake().hold(MARGIN_ACCOUNT, "SPY", 10.0, 50.0);
        e.at(50.0);
        let v = e
            .done(PREVIEW, e.protect(MARGIN_ACCOUNT, pct("2", "10")))
            .await;
        let x = &v["exit"];
        assert_eq!(
            (&v["qty"], &x["on"], &x["stop_about"], &x["target_about"]),
            (&json!("10"), &json!(true), &json!("49.00"), &json!("55.00")),
            "{v}"
        );
        assert!(
            v["words"]
                .to_string()
                .contains("Covers the 10 shares you hold."),
            "{v}"
        );
        assert!(e.open().is_empty(), "a Preview started a stop");
        let r = json!({"ref": v["ref"]});
        let v = e.done(START, r.clone()).await;
        let x = &v["exit"];
        assert_eq!(
            (&x["status"], &x["stop"]["price"], &x["account"], &x["mode"]),
            (
                &json!("on"),
                &json!("49.00"),
                &json!(MARGIN_ACCOUNT),
                &json!(e.word())
            ),
            "{v}"
        );
        // All covered there now, and none of it in the other account.
        assert!(e.no(START, r).await.contains("already covers all"));
        let again = e.protect(MARGIN_ACCOUNT, pct("2", ""));
        assert!(e.no(PREVIEW, again).await.contains("already covers all"));
        let v = e
            .done(PREVIEW, e.protect(CASH_ACCOUNT, pct("30", "")))
            .await;
        assert_eq!(v["qty"], "100", "{v}");
        assert_eq!(e.open().len(), 1);
        assert_eq!(e.placed().len(), 0);
    }
}

#[tokio::test]
async fn protect_needs_an_account_it_can_read_and_shares_that_are_said() {
    for live in [false, true] {
        let e = Eye::over(live).await;
        e.at(50.0);
        let mut none = e.protect(CASH_ACCOUNT, pct("2", ""));
        none.as_object_mut().unwrap().remove("account");
        let (s, _) = e.w.post(PREVIEW, none).await;
        assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
        let before = e.requests();
        assert_eq!(
            e.no(PREVIEW, e.protect(" ", pct("2", ""))).await,
            "Say which Webull account the shares are in."
        );
        assert_eq!(e.requests(), before);
        let no = e
            .no(PREVIEW, e.protect("NOT-AN-ACCOUNT", pct("2", "")))
            .await;
        assert!(no.contains("ACCOUNT_NOT_FOUND"), "{no}");
        // An option under the stock's own symbol is none of its shares.
        e.fake().hold_option(CASH_ACCOUNT, "SPY", 5.0, 3.0);
        let no = e.no(PREVIEW, e.protect(CASH_ACCOUNT, pct("2", ""))).await;
        assert!(no.starts_with("You hold no SPY"), "{no}");
        // A row that does not say what it is may be one: how many shares is not known.
        e.fake().hold_unsaid(CASH_ACCOUNT, "SPY", 10.0, 50.0);
        assert_eq!(
            e.no(PREVIEW, e.protect(CASH_ACCOUNT, pct("2", ""))).await,
            "Webull's share count could not be read."
        );
        assert!(e.open().is_empty());
    }
}

#[tokio::test]
async fn a_protect_whose_shares_or_time_changed_does_not_start() {
    let e = Eye::over(false).await;
    e.fake().hold(CASH_ACCOUNT, "SPY", 100.0, 50.0);
    e.at(50.0);
    let v = e.done(PREVIEW, e.protect(CASH_ACCOUNT, pct("2", ""))).await;
    let r = json!({"ref": v["ref"]});
    e.fake().hold(CASH_ACCOUNT, "SPY", 60.0, 50.0);
    assert_eq!(
        e.no(START, r.clone()).await,
        "Your SPY shares changed after this Preview. Preview again."
    );
    e.fake().hold(CASH_ACCOUNT, "SPY", 100.0, 50.0);
    e.at(45.0);
    assert!(e.no(START, r.clone()).await.contains("would sell at once"));
    e.at(50.0);
    e.w.later(601);
    assert_eq!(e.no(START, r).await, "This Preview ran out. Preview again.");
    // Trading off: Webull is not asked, and nothing starts.
    e.trading(json!({"on": false})).await;
    let before = e.requests();
    let no = e.no(PREVIEW, e.protect(CASH_ACCOUNT, pct("2", ""))).await;
    assert!(no.contains("off"), "{no}");
    assert_eq!(e.requests(), before);
    assert!(e.open().is_empty());
}

#[tokio::test]
async fn protect_with_real_money_stops_off_only_plans() {
    let e = Eye::over(true).await;
    e.stops_live(false);
    e.fake().hold(CASH_ACCOUNT, "SPY", 100.0, 50.0);
    e.at(50.0);
    let ask = || e.protect(CASH_ACCOUNT, pct("2", ""));
    let v = e.done(PREVIEW, ask()).await;
    assert_eq!(v["exit"]["on"], false, "{v}");
    assert_eq!(v["words"][0], "Planned only: nothing will sell for you.");
    let no = e.no(START, json!({"ref": v["ref"]})).await;
    assert_eq!(no, "This Preview is not known here. Preview again.");
    // On at the Preview, off at the Start.
    e.stops_live(true);
    let v = e.done(PREVIEW, ask()).await;
    e.stops_live(false);
    assert_eq!(
        e.no(START, json!({"ref": v["ref"]})).await,
        "Stops for real money were turned off after this Preview. Preview again."
    );
    assert!(e.open().is_empty());
}

#[tokio::test]
async fn a_line_is_moved_and_the_moved_stop_is_the_one_that_sells() {
    for live in [false, true] {
        let mut e = Eye::over(live).await;
        let id = e.ten_in(MARGIN_ACCOUNT).await;
        let ver = e.row(id).version;
        let to =
            |v: i64, price: &str| json!({"id": id, "version": v, "which": "stop", "price": price});
        let v = e.done(MOVE, to(ver, "49.50")).await;
        assert_eq!(
            (&v["moved"], &v["exit"]["stop"]["price"]),
            (&json!(true), &json!("49.50")),
            "{v}"
        );
        // Another page, still at the version before.
        let v = e.done(MOVE, to(ver, "49.20")).await;
        assert_eq!(
            (&v["moved"], &v["why"]),
            (&json!(false), &json!("version")),
            "{v}"
        );
        let v = e.done(MOVE, to(e.row(id).version, "50.50")).await;
        assert_eq!(v["why"], "would_sell", "{v}");
        e.at(49.4);
        e.looks(2).await;
        assert_eq!(e.row(id).status, ExitStatus::Selling);
        assert!(e.told("Stop 49.50 hit"), "{:?}", e.w.msgs.sent());
    }
}

#[tokio::test]
async fn a_sell_now_sells_at_once_in_its_own_account_and_the_list_says_so() {
    for live in [false, true] {
        let mut e = Eye::over(live).await;
        e.fake().hold(CASH_ACCOUNT, "SPY", 100.0, 50.0);
        let id = e.ten_in(MARGIN_ACCOUNT).await;
        let b = json!({"id": id, "version": e.row(id).version});
        let v = e.done(SELL_NOW, b).await;
        assert_eq!(v["exit"]["status"], "selling", "{v}");
        for _ in 0..200 {
            if !e.sells().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let sale = (MARGIN_ACCOUNT.into(), "SELL".into(), "10".into());
        assert_eq!(e.placed().last(), Some(&sale));
        let v = e.ticket().await;
        let orders = v["orders"].as_array().unwrap();
        let sale = orders.iter().find(|o| o["side"] == "sell").unwrap();
        assert_eq!(sale["exit"], "sell_now", "{sale}");
        let words = sale["words"].as_str().unwrap();
        assert!(words.ends_with(" · by your Sell now"), "{words}");
    }
}

#[tokio::test]
async fn a_side_or_all_of_it_is_taken_off() {
    let mut e = Eye::over(false).await;
    e.filled(buy_in(CASH_ACCOUNT, "10", "50", pct("2", "4")), 50.0)
        .await;
    e.at(50.0);
    e.ticket().await;
    let id = e.open_in(CASH_ACCOUNT).id;
    let b = |which: &str, v: i64| json!({"id": id, "version": v, "which": which});
    let v = e.done(REMOVE, b("target", e.row(id).version)).await;
    assert_eq!(
        (&v["exit"]["target"], &v["exit"]["status"]),
        (&Value::Null, &json!("on")),
        "{v}"
    );
    let v = e.done(REMOVE, b("both", e.row(id).version)).await;
    assert_eq!(v["exit"]["status"], "ended", "{v}");
    e.at(45.0);
    e.looks(4).await;
    assert!(e.sells().is_empty());
}

/// Stop selling cancels the sale at Webull, in the stop's own account, and the row ends.
#[tokio::test]
async fn stop_selling_cancels_the_sale_at_webull() {
    for live in [false, true] {
        let mut e = Eye::over(live).await;
        e.fake().cancels(Cancels::AfterReads(1));
        let id = e.selling_in(MARGIN_ACCOUNT).await;
        let b = json!({"id": id, "version": e.row(id).version, "which": "both"});
        let v = e.done(REMOVE, b).await;
        assert_eq!(v["exit"]["status"], "ended", "{v}");
        assert_eq!(e.at_webull(id), "CANCELLED");
        e.looks(6).await;
        assert_eq!(e.sells(), ["10"]);
    }
}

#[tokio::test]
async fn off_all_ends_the_stops_it_was_told_of_and_no_other() {
    let mut e = Eye::over(false).await;
    let sells = e.selling_in(CASH_ACCOUNT).await;
    let a = e.ten_in(MARGIN_ACCOUNT).await;
    let no = e.no(OFF_ALL, json!({"mode": "paper", "ids": []})).await;
    assert!(no.contains("nothing was changed"), "{no}");
    // A row of the other mode is not this one's to end.
    let v = e.done(OFF_ALL, json!({"mode": "live", "ids": [a]})).await;
    assert_eq!(v["ended"], json!([]), "{v}");
    let v = e
        .done(OFF_ALL, json!({"mode": "paper", "ids": [a, sells]}))
        .await;
    assert_eq!(v["ended"], json!([a]), "{v}");
    assert_eq!(ids_of(&v["left"]), [sells], "{v}");
    assert_eq!(e.row(a).status, ExitStatus::Ended);
}

#[tokio::test]
async fn the_real_money_switch_needs_its_proof_and_names_what_it_ends() {
    let mut e = Eye::over(true).await;
    e.stops_live(false);
    for bad in [
        json!({"on": true}),
        json!({"on": true, "confirm": true}),
        json!({"on": true, "password": PASSWORD}),
        json!({"on": true, "confirm": true, "password": "not this one"}),
        json!({"on": true, "confirm": true, "password": PASSWORD, "ids": []}),
        json!({"on": true, "confirm": true, "password": PASSWORD, "mode": "live"}),
    ] {
        e.no(LIVE, bad).await;
        assert_eq!(e.w.get(LIVE).await.1["on"], false);
    }
    let on = json!({"on": true, "confirm": true, "password": PASSWORD});
    let v = e.done(LIVE, on.clone()).await;
    assert_eq!(v, json!({"on": true, "open": []}));
    assert_eq!(e.ticket().await["exits_live_on"], true);

    let sells = e.selling_in(CASH_ACCOUNT).await;
    let id = e.ten_in(MARGIN_ACCOUNT).await;
    assert_eq!(e.w.get(LIVE).await.1["open"].as_array().unwrap().len(), 2);
    let no = e.no(LIVE, json!({"on": false})).await;
    assert!(no.contains("names the stops it ends"), "{no}");
    assert_eq!(e.w.get(LIVE).await.1["on"], true);
    // Off works with the server's key gone.
    let seal = e.w.dir.path().join("data/seal.key");
    let kept = std::fs::read(&seal).unwrap();
    std::fs::remove_file(&seal).unwrap();
    std::fs::create_dir(&seal).unwrap();
    let v = e.done(LIVE, json!({"on": false, "ids": [id]})).await;
    assert_eq!(v["on"], false, "{v}");
    assert_eq!(ids_of(&v["open"]), [sells], "{v}");
    std::fs::remove_dir(&seal).unwrap();
    std::fs::write(&seal, kept).unwrap();
    assert_eq!(e.w.get(LIVE).await.1["on"], false);
    assert_eq!(e.row(id).status, ExitStatus::Ended);
    // Each change is a row in Changes, with this broker's name in it.
    let q = "SELECT what, after FROM changes ORDER BY id DESC LIMIT 2";
    let rows = e.w.store.query_json(q, &[]).unwrap();
    assert!(
        rows.iter()
            .all(|r| r["what"].as_str().unwrap().contains("webull_exit_live")),
        "{rows:?}"
    );
    // On needs an access that works: without it no stop could sell.
    e.w.later(16 * 86_400);
    let no = e.no(LIVE, on).await;
    assert!(no.contains("Webull access ended"), "{no}");
    assert_eq!(e.w.get(LIVE).await.1["on"], false);
}

/// Trading off asks Webull for nothing from then on, so its stops end with it. They are named
/// first, and only the ones named end.
#[tokio::test]
async fn trading_off_names_its_stops_asks_once_and_ends_them() {
    for live in [false, true] {
        let mut e = Eye::over(live).await;
        let id = e.ten_in(CASH_ACCOUNT).await;
        let v = e.trading(json!({"on": false})).await;
        assert_eq!(
            (&v["on"], &v["exits"][0]["id"], &v["exits"][0]["account"]),
            (&json!(true), &json!(id), &json!(CASH_ACCOUNT)),
            "{v}"
        );
        assert!(e.trades().await);
        assert_eq!(e.row(id).status, ExitStatus::On);
        // One that started after they were named is not ended unasked.
        let later = e.ten_in(MARGIN_ACCOUNT).await;
        let v = e.trading(json!({"on": false, "ids": [id]})).await;
        assert_eq!(
            (&v["saved"], &v["on"], &v["ended"], ids_of(&v["left"])),
            (&json!(true), &json!(false), &json!([id]), vec![later]),
            "{v}"
        );
        assert_eq!(v.get("working").is_some(), live, "{v}");
        assert!(!e.trades().await);
        let row = e.row(id);
        assert_eq!(row.status, ExitStatus::Ended);
        assert!(row.detail.contains("trading off"), "{}", row.detail);
        let before = e.requests();
        e.at(40.0);
        e.looks(12).await;
        assert_eq!(e.requests(), before);
        assert_eq!(e.row(later).status, ExitStatus::On);
        assert!(e.sells().is_empty());
        // Off already: nothing is named, and nothing is in its way.
        let v = e.trading(json!({"on": false})).await;
        assert_eq!((&v["on"], ids_of(&v["left"])), (&json!(false), vec![later]));
        // The page's read of the switch has no new key.
        let (_, v) = e.w.get(&e.path("trading")).await;
        assert!(v.get("exits").is_none() && v.get("left").is_none(), "{v}");
    }
}

/// A sale already at Webull could not be followed or cancelled with trading off: it goes first.
#[tokio::test]
async fn trading_off_cancels_the_sale_of_a_stop_it_was_told_of_first() {
    for live in [false, true] {
        for (ends, state, qty) in [
            (Cancels::AfterReads(1), "CANCELLED", "10"),
            (Cancels::Fills(48.9), "FILLED", "0"),
        ] {
            let mut e = Eye::over(live).await;
            e.fake().cancels(ends);
            let id = e.selling_in(MARGIN_ACCOUNT).await;
            let v = e.trading(json!({"on": false, "ids": [id]})).await;
            assert_eq!(
                (&v["on"], &v["ended"], &v["left"]),
                (&json!(false), &json!([id]), &json!([])),
                "{v}"
            );
            assert_eq!(e.at_webull(id), state);
            let row = e.row(id);
            assert_eq!((row.status.open(), row.qty.as_str()), (false, qty));
            let before = e.requests();
            e.looks(12).await;
            assert_eq!(e.requests(), before);
        }
    }
}

impl Eye {
    /// Messages go out on their own: waits for one.
    async fn until_told(&self, words: &str) {
        for _ in 0..200 {
            if self.told(words) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("not told: {words}: {:?}", self.w.msgs.sent());
    }
}

/// A sale that fills while trading goes off, or before its cancel, or just before Turn off was
/// pressed: its stop is over, and what it sold is said in the answer and once in a message.
#[tokio::test]
async fn trading_off_says_what_a_sale_under_way_sold() {
    for live in [false, true] {
        let all = "Sold 10 shares at 48.90 for $489.00, $11.00 less than you paid.";
        let some = "You stopped the sale. Sold 4 shares at 48.90. 6 shares left, with no stop.";
        for (ends, before, qty, left, words) in [
            (Cancels::Fills(48.9), 0.0, "10", "0", all),
            (Cancels::AfterReads(1), 4.0, "4", "6", some),
            (Cancels::AfterReads(1), 10.0, "10", "0", all),
        ] {
            let mut e = Eye::over(live).await;
            e.fake().cancels(ends);
            let id = e.selling_in(MARGIN_ACCOUNT).await;
            let other = e.ten_in(CASH_ACCOUNT).await;
            if before > 0.0 {
                e.fake().fill(&e.last_sale(id), before, 48.9).unwrap();
            }
            if before == 10.0 {
                // The watcher closes it between the question and the answer to it.
                e.looks(4).await;
                assert_eq!(e.row(id).status, ExitStatus::Sold);
            }
            let v = e.trading(json!({"on": false, "ids": [id, other]})).await;
            assert_eq!(
                (&v["on"], &v["ended"], &v["left"]),
                (&json!(false), &json!([id, other]), &json!([])),
                "{v}"
            );
            let sold = v["sold"].as_array().unwrap_or_else(|| panic!("{v}"));
            assert_eq!(sold.len(), 1, "{v}");
            let s = &sold[0];
            assert_eq!(
                (&s["id"], &s["symbol"], &s["account"]),
                (&json!(id), &json!("SPY"), &json!(MARGIN_ACCOUNT)),
                "{v}"
            );
            assert_eq!(
                (&s["qty"], &s["price"], &s["left"]),
                (&json!(qty), &json!("48.90"), &json!(left)),
                "{v}"
            );
            assert!(s["words"].as_str().unwrap().ends_with(words), "{v}");
            e.until_told(words).await;
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert_eq!(e.times_told(words), 1, "{:?}", e.w.msgs.sent());
            assert!(e.row(other).detail.contains("trading off"));
        }
    }
}

/// A cancelled sale that sold nothing is over with the switch: told, and not listed as sold.
#[tokio::test]
async fn trading_off_lists_nothing_as_sold_where_nothing_sold() {
    let mut e = Eye::over(false).await;
    e.fake().cancels(Cancels::AfterReads(1));
    let id = e.selling_in(MARGIN_ACCOUNT).await;
    let v = e.trading(json!({"on": false, "ids": [id]})).await;
    assert_eq!((&v["ended"], &v["sold"]), (&json!([id]), &json!([])), "{v}");
    e.until_told("You stopped the sale. 10 shares left, with no stop.")
        .await;
}

/// Disconnect takes the paper keys away. The question names the stops that are on, and from then
/// on they say that they cannot sell, until the keys are set again.
#[tokio::test]
async fn paper_keys_taken_away_leave_no_stop_that_says_it_sells() {
    let mut e = Eye::over(false).await;
    let ask = json!({"login": LOGIN});
    let gone = json!({"login": LOGIN, "confirm": true});
    const AT: &str = "/api/setup/disconnect";
    let q = e.done(AT, ask.clone()).await;
    let q = q["confirm"].as_str().unwrap();
    assert!(
        q.starts_with("Disconnect Webull") && !q.contains("cannot sell"),
        "{q}"
    );

    let id = e.ten_in(CASH_ACCOUNT).await;
    let q = e.done(AT, ask).await;
    let q = q["confirm"].as_str().unwrap();
    let name = "…0001";
    assert!(q.contains("SPY, 10 shares, ") && q.contains(name), "{q}");
    assert!(q.contains("cannot sell"), "{q}");
    assert_eq!(e.row(id).status, ExitStatus::On, "asking ended it");

    let env = e.w.dir.path().join(".env");
    let kept = std::fs::read(&env).unwrap();
    e.done(AT, gone).await;
    let words = "The Webull App Key and App Secret are not both set (Setup, Webull)";
    let row = e.said(id).await;
    assert_eq!(
        (&row["status"], &row["watch"], &row["watch_words"]),
        (&json!("on"), &json!("not_checked"), &json!("Cannot sell")),
        "{row}"
    );
    assert_eq!(row["words"], format!("This stop cannot sell now. {words}."));
    e.at(48.9);
    let before = e.requests();
    e.looks(25).await;
    assert_eq!(e.requests(), before);
    let said = format!("a stop cannot sell now. {words}.");
    assert_eq!(e.times_told(&said), 1, "{:?}", e.w.msgs.sent());
    assert!(!e.told("has not answered"), "{:?}", e.w.msgs.sent());

    std::fs::write(&env, kept).unwrap();
    e.looks(4).await;
    assert_eq!(e.sells(), ["10"], "{:?}", e.w.msgs.sent());
    assert_eq!(e.times_told("stops can sell again"), 1);
}

/// Webull has not said that the sale is over: trading goes off all the same, the row stays and
/// says so, and it is settled once trading is on again.
#[tokio::test]
async fn trading_goes_off_though_a_cancel_is_not_confirmed() {
    let mut e = Eye::over(false).await;
    let id = e.selling_in(CASH_ACCOUNT).await;
    let v = e.trading(json!({"on": false, "ids": [id]})).await;
    assert_eq!(
        (&v["on"], &v["ended"], ids_of(&v["left"])),
        (&json!(false), &json!([]), vec![id]),
        "{v}"
    );
    let words = v["left"][0]["words"].as_str().unwrap();
    assert!(words.contains("one may still go through"), "{words}");
    assert!(!e.trades().await);
    let before = e.requests();
    e.looks(12).await;
    assert_eq!(e.requests(), before);
    assert!(e.row(id).status.open());
    let cid = e.row(id).sales[0].client_order_id.clone();
    e.fake().move_to(&cid, "CANCELLED").unwrap();
    e.trading(json!({"on": true, "confirm": true})).await;
    e.looks(12).await;
    assert_eq!(e.row(id).status, ExitStatus::Ended, "{:?}", e.row(id));
    assert_eq!(e.sells(), ["10"]);
}

/// Turning it on names no stops, and a switch that is on already stays as it was.
#[tokio::test]
async fn trading_on_takes_no_stops() {
    let e = Eye::over(true).await;
    let on = json!({"on": true, "confirm": true, "password": PASSWORD, "ids": []});
    e.no("/api/webull/live/trading", on).await;
    let on = json!({"on": true, "confirm": true, "ids": []});
    e.no("/api/webull/trading", on).await;
    assert!(e.trades().await);
    assert_eq!(e.w.get("/api/webull/trading").await.1["on"], false);
}

/// The switch goes off between a hit and its sale. The account is not read, which is never "none
/// held": the row stays, nothing goes out, and it sells once trading is on again.
#[tokio::test]
async fn a_switch_turned_off_midway_leaves_the_stop_unread_and_not_over() {
    for live in [false, true] {
        for call in [Call::OpenOrders, Call::Positions] {
            let mut e = Eye::over(live).await;
            let id = e.ten_in(CASH_ACCOUNT).await;
            e.w.later(30);
            let (store, book) = (e.w.store.clone(), e.book());
            let off: Hook = Box::new(move || {
                let at = "2026-12-04T15:00:00.000Z";
                store
                    .set_wpaper_trading(book.into(), false, "me", at, "")
                    .unwrap();
            });
            *e.peek().on_call.lock().unwrap() = Some((call, off));
            e.at(48.9);
            e.looks(3).await;
            assert!(e.peek().on_call.lock().unwrap().is_none());
            let before = e.requests();
            e.looks(4).await;
            assert_eq!(e.requests(), before);
            assert!(e.sells().is_empty(), "{call:?}");
            let row = e.row(id);
            assert_eq!((row.status.open(), row.qty.as_str()), (true, "10"));
            assert!(!e.told("holds none"), "{:?}", e.w.msgs.sent());
            let on = json!({"on": true, "confirm": true, "password": PASSWORD});
            let on = if live {
                on
            } else {
                json!({"on": true, "confirm": true})
            };
            e.trading(on).await;
            e.looks(4).await;
            assert_eq!(e.sells(), ["10"], "{:?}", e.w.msgs.sent());
        }
    }
}

#[tokio::test]
async fn every_route_of_the_stops_needs_the_login() {
    let mut e = Eye::over(true).await;
    let id = e.ten_in(CASH_ACCOUNT).await;
    let (s, _) = e.w.call("GET", LIVE, None, false).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let one = json!({"id": id, "version": 1});
    for (p, b) in [
        (PREVIEW, e.protect(CASH_ACCOUNT, pct("2", ""))),
        (START, json!({"ref": "x"})),
        (
            MOVE,
            json!({"id": id, "version": 1, "which": "stop", "price": "9"}),
        ),
        (SELL_NOW, one.clone()),
        (RESUME, one),
        (REMOVE, json!({"id": id, "version": 1, "which": "both"})),
        (OFF_ALL, json!({"mode": "live", "ids": [id]})),
        (LIVE, json!({"on": false, "ids": [id]})),
        ("/api/webull/trading", json!({"on": false, "ids": [id]})),
        (
            "/api/webull/live/trading",
            json!({"on": false, "ids": [id]}),
        ),
    ] {
        assert!(router::is_write(p), "{p}");
        let (s, _) = e.w.call("POST", p, Some(b.clone()), false).await;
        assert_eq!(s, StatusCode::UNAUTHORIZED, "{p}");
        let mut more = b;
        more["more"] = json!(1);
        let (s, v) = e.w.post(p, more).await;
        assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{p}: {v}");
    }
    assert_eq!(e.row(id).status, ExitStatus::On);
    assert!(e.trades().await);
}

#[tokio::test]
async fn resume_watches_again() {
    let mut e = Eye::over(true).await;
    let id = e.ten_in(CASH_ACCOUNT).await;
    let ver = e.row(id).version;
    let needs = e.w.store.wpaper_exits().exit_to(
        id,
        ver,
        ExitStatus::NeedsYou,
        "Look at it.",
        &engine::exits::prices,
        &store::stamp(e.w.now()),
    );
    assert!(matches!(needs.unwrap(), store::exits::ExitMoved::Done(_)));
    let no = e.no(RESUME, json!({"id": id, "version": ver})).await;
    assert!(no.contains("changed a moment ago"), "{no}");
    let now = json!({"id": id, "version": e.row(id).version});
    // Not with the stops for real money off: it could not sell.
    e.stops_live(false);
    let no = e.no(RESUME, now.clone()).await;
    assert!(no.contains("Stops for real money are off"), "{no}");
    e.stops_live(true);
    assert_eq!(e.done(RESUME, now).await["exit"]["status"], "on");
}
