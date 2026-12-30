//! The stops and targets as the pages ask for them: the ticket, and the stops' own routes.

use super::*;

const PREVIEW: &str = "/api/alpaca/exits/preview";
const START: &str = "/api/alpaca/exits/start";
const MOVE: &str = "/api/alpaca/exits/move";
const REMOVE: &str = "/api/alpaca/exits/remove";
const OFF_ALL: &str = "/api/alpaca/exits/off-all";
const LIVE: &str = "/api/alpaca/live/exits";
const PRESET: &str = "/api/setup/exit-preset";

fn pct(stop: &str, target: &str) -> Value {
    let leg = |v: &str| (!v.is_empty()).then(|| json!({"kind": "pct", "value": v}));
    json!({"stop": leg(stop), "target": leg(target)})
}

/// A buy whose only stop is the one to be watched.
fn buy(qty: &str, limit: &str, exit: Value) -> Value {
    json!({"symbol": "SPY", "side": "buy", "order_type": "limit",
        "qty": qty, "limit_price": limit, "exit": exit})
}

fn all_words(v: &Value) -> String {
    let words = v["exit"]["words"].as_array().unwrap();
    let words: Vec<&str> = words.iter().map(|w| w.as_str().unwrap()).collect();
    words.join(" ")
}

impl Eye {
    fn count(&self, table: &str) -> i64 {
        let q = format!("SELECT count(*) AS n FROM {table}");
        self.w.store.query_json(&q, &[]).unwrap()[0]["n"]
            .as_i64()
            .unwrap()
    }

    /// The stop kept with a Preview, which the ticket guards check.
    fn planned_stop(&self, r: &str) -> Value {
        let q = "SELECT stop_price FROM ticket_guard_stops WHERE preview_ref = ?1";
        self.w.store.query_json(q, &[&r]).unwrap()[0]["stop_price"].clone()
    }

    pub(super) fn order_row(&self, r: &str) -> serde_json::Map<String, Value> {
        if self.live {
            self.w.live_row(r)
        } else {
            self.w.row(r)
        }
    }

    /// The ticket as its page reads it.
    async fn ticket(&self) -> Value {
        let path = if self.live {
            "/api/alpaca/live/ticket"
        } else {
            "/api/alpaca/ticket"
        };
        let (s, v) = self.w.get(path).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        v
    }

    /// A Preview with a stop, that is held.
    pub(super) async fn shown(&self, b: Value) -> (String, Value) {
        let (s, v) = self.w.preview_in(self.live, b).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        (v["ref"].as_str().unwrap().to_string(), v)
    }

    pub(super) async fn sent(&self, r: &str) -> Value {
        let (s, v) = self.w.send_in(self.live, r).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        v
    }

    pub(super) fn open(&self) -> Vec<ExitRow> {
        self.w
            .store
            .apaper_exits()
            .exit_rows(self.book(), None)
            .unwrap()
    }

    async fn moved(&self, id: i64, version: i64, which: &str, price: &str) -> Value {
        let b = json!({"id": id, "version": version, "which": which, "price": price});
        let (s, v) = self.w.post(MOVE, b).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        v
    }

    async fn refused(&self, path: &str, b: Value) -> String {
        let (s, v) = self.w.post(path, b).await;
        assert!(s.is_client_error(), "{path}: {s} {v}");
        err(&v)
    }

    pub(super) fn mode(&self) -> &'static str {
        if self.live { "live" } else { "paper" }
    }
}

#[tokio::test]
async fn a_preview_with_no_stop_is_as_before_and_keeps_none() {
    for live in [false, true] {
        let e = Eye::over(live).await;
        let (r, v) = e.shown(buy_limit("10", "10")).await;
        assert!(v.get("exit").is_none(), "{v}");
        assert!(!v["facts"].to_string().contains("watches"), "{v}");
        e.sent(&r).await;
        assert_eq!(e.count("alpaca_exit_plans"), 0);
        assert_eq!(e.count("alpaca_exits"), 0);
        let v = e.ticket().await;
        assert_eq!(v["exits"], json!([]), "{v}");
        assert_eq!(v.get("exits_live_on").is_some(), live, "{v}");
        assert!(v["orders"][0].get("exit").is_none(), "{v}");
        // As another broker's ticket sends it, null is none.
        let mut b = buy_limit("10", "10");
        b["exit"] = Value::Null;
        let (_, v) = e.shown(b).await;
        assert!(v.get("exit").is_none(), "{v}");
    }
}

#[tokio::test]
async fn a_buy_starts_its_stop_which_counts_from_the_real_fill_and_sells() {
    for live in [false, true] {
        let mut e = Eye::over(live).await;
        // "Stop required on BUY" is on: the watched stop is the ticket's stop.
        let (r, v) = e.shown(buy("40", "10", pct("2", "4"))).await;
        let x = &v["exit"];
        assert_eq!(
            (&x["on"], &x["stop_about"], &x["target_about"], &x["floor"]),
            (
                &json!(true),
                &json!("9.80"),
                &json!("10.40"),
                &json!("8.82")
            ),
            "{v}"
        );
        assert_eq!(x["joins"], Value::Null);
        let words = all_words(&v);
        for part in [
            "Stop about 9.80, 2% under your fill.",
            "Target about 10.40, 4% over your fill.",
            "After hours the stop sells no lower than 8.82.",
            "In regular hours it sells at the market price, whatever that is.",
            "it may cancel your other open SPY sells made in this app",
            "Your server watches this. If the server is off, nothing sells.",
        ] {
            assert!(words.contains(part), "{part}: {words}");
        }
        let facts = v["facts"].as_array().unwrap();
        for w in x["words"].as_array().unwrap() {
            assert!(facts.contains(w), "{w} is not in the facts: {v}");
        }
        assert_eq!(e.planned_stop(&r), "9.80");
        assert!(e.open().is_empty(), "a Preview started a stop");

        e.sent(&r).await;
        let v = e.ticket().await;
        let row = &v["exits"][0];
        assert_eq!(
            (&row["status"], &row["stop"]["price"], &row["mode"]),
            (&json!("waiting"), &json!("9.80"), &json!(e.mode())),
            "{row}"
        );
        let id = row["id"].as_i64().unwrap();
        let cid = e.order_row(&r)["client_order_id"]
            .as_str()
            .unwrap()
            .to_string();
        let order = e.fake().id_of(&cid).unwrap();
        e.fake().fill(&order, 40.0, 9.9).unwrap();
        e.spy(9.9);
        e.looks(4).await;
        let row = e.row(id);
        assert_eq!(row.status, ExitStatus::On);
        // 2% under 9.90, where it filled, and not under the limit.
        assert_eq!(row.prices.stop.as_deref(), Some("9.70"));

        e.spy(9.6);
        e.looks(2).await;
        let (sale, qty, _) = e.last();
        assert_eq!(qty, "40");
        e.fake().fill(&sale, 40.0, 9.6).unwrap();
        e.looks(4).await;
        assert_eq!(e.status(id), ExitStatus::Sold);
        // The order list tells a stop's sale from the owner's own orders.
        let v = e.ticket().await;
        let orders = v["orders"].as_array().unwrap();
        let sale = orders.iter().find(|o| o["side"] == "sell").unwrap();
        assert_eq!(sale["exit"], "stop", "{sale}");
        let words = sale["words"].as_str().unwrap();
        assert!(words.ends_with(" · by your stop"), "{words}");
        let own = orders.iter().filter(|o| o["side"] == "buy");
        for o in own {
            assert!(o.get("exit").is_none(), "{o}");
        }
        assert_eq!(v["exits"][0]["status"], "sold", "{v}");
        e.w.later(601);
        assert_eq!(e.ticket().await["exits"], json!([]));
    }
}

#[tokio::test]
async fn a_target_s_sale_and_a_sell_now_are_told_apart() {
    let mut e = Eye::new().await;
    e.held("SPY", "100", 10.0, &plan("9.70", "10.60"));
    e.spy(10.7);
    e.looks(3).await;
    let v = e.ticket().await;
    assert_eq!(v["orders"][0]["exit"], "target", "{v}");
    let words = v["orders"][0]["words"].as_str().unwrap();
    assert!(words.ends_with(" · by your target"), "{words}");

    let id = e.held("AMD", "20", 50.0, &plan("48", ""));
    e.price(Source::Sip, "AMD", quoted(50.0, 50.01, 0));
    e.look().await;
    let b = json!({"id": id, "version": e.row(id).version});
    let (s, v) = e.w.post("/api/alpaca/exits/sell-now", b).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["exit"]["status"], "selling", "{v}");
    e.until_sold(2).await;
    let v = e.ticket().await;
    assert_eq!(v["orders"][0]["exit"], "sell_now", "{v}");
    let words = v["orders"][0]["words"].as_str().unwrap();
    assert!(words.ends_with(" · by your Sell now"), "{words}");
}

#[tokio::test]
async fn real_money_stops_off_at_the_preview_keep_none_and_the_send_is_ordinary() {
    let e = Eye::over(true).await;
    e.stops_live(false);
    // The planned stop still answers "Stop required on BUY".
    let (r, v) = e.shown(buy("10", "10", pct("2", ""))).await;
    let x = &v["exit"];
    assert_eq!(
        (&x["on"], &x["stop_about"], &x["floor"], &x["joins"]),
        (&json!(false), &json!("9.80"), &Value::Null, &Value::Null),
        "{v}"
    );
    assert_eq!(x["words"][0], "Planned only: nothing will sell for you.");
    assert!(!all_words(&v).contains("watches"), "{v}");
    assert_eq!(e.count("alpaca_exit_plans"), 0);
    assert_eq!(e.planned_stop(&r), "9.80");
    // On again after the Preview: what was shown is what is sent, with no stop.
    e.stops_live(true);
    assert_eq!(e.sent(&r).await["status"], "sent");
    assert_eq!(e.count("alpaca_exits"), 0);
    e.stops_live(false);
    // A MARKET buy with no price now: a stop at a price is still the ticket's stop.
    let at = json!({"stop": {"kind": "price", "value": "9.50"}, "target": null});
    let b = json!({"symbol": "SPY", "side": "buy", "order_type": "market", "notional": "100",
        "exit": at});
    let (r, v) = e.shown(b).await;
    assert_eq!(v["exit"]["stop_about"], "9.50", "{v}");
    assert_eq!(e.planned_stop(&r), "9.50");
    // A plan that would sell at once is refused as it is with the switch on.
    let at = json!({"stop": {"kind": "price", "value": "10.50"}, "target": null});
    let (s, v) = e.w.live_preview(buy("10", "10", at)).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert!(err(&v).contains("would sell at once"), "{v}");
}

#[tokio::test]
async fn real_money_stops_off_after_the_preview_refuse_the_send() {
    let e = Eye::over(true).await;
    let (r, _) = e.shown(buy("10", "10", pct("2", ""))).await;
    e.stops_live(false);
    let posts = e.w.posts_anywhere();
    e.w.live_arm(&r).await;
    let (s, v) = e.w.live_send(&r).await;
    assert!(s.is_client_error(), "{v}");
    assert_eq!(
        err(&v),
        "Stops for real money were turned off after this Preview. Preview again. Nothing was sent."
    );
    assert_eq!(v["not_sent"], true, "{v}");
    assert_eq!(e.w.posts_anywhere(), posts);
    assert!(e.open().is_empty());
    assert_eq!(e.w.live_row(&r)["status"], "not_sent");
    // Spent: turning them on again does not bring that Preview back.
    e.stops_live(true);
    e.w.live_arm(&r).await;
    let (s, v) = e.w.live_send(&r).await;
    assert!(s.is_client_error(), "{v}");
    assert_eq!(e.w.posts_anywhere(), posts);
}

#[tokio::test]
async fn a_ticket_with_only_a_target_still_needs_its_stop() {
    let e = Eye::new().await;
    let (s, v) = e.w.preview(buy("10", "10", pct("", "4"))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert!(err(&v).contains("requires a stop price"), "{v}");
    let mut b = buy("10", "10", pct("", "4"));
    b["stop_price"] = json!("9.50");
    let (r, v) = e.shown(b).await;
    assert_eq!(v["exit"]["stop_about"], Value::Null, "{v}");
    assert_eq!(v["exit"]["target_about"], "10.40", "{v}");
    assert_eq!(e.planned_stop(&r), "9.50");
    e.sent(&r).await;
    assert_eq!(e.open()[0].prices.stop, None);
}

#[tokio::test]
async fn a_stop_goes_only_with_a_stock_buy_that_opens() {
    let e = Eye::new().await;
    e.fake().hold("SPY", 10.0, 10.0);
    let mut b = sell("5");
    b["exit"] = pct("2", "");
    let (s, v) = e.w.preview(b).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    let only = "A stop and target go only with a stock BUY that opens or adds. Nothing was held.";
    assert_eq!(err(&v), only);
    // Buying back a short.
    *e.w.peek.positions.lock().unwrap() = Some(json!([
        {"symbol": "SPY", "qty": "-5", "side": "short", "avg_entry_price": "10", "market_value": "-50"}]));
    let (s, v) = e.w.preview(buy("5", "10", pct("2", ""))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert_eq!(err(&v), only);
    *e.w.peek.positions.lock().unwrap() = None;
    for (bad, why) in [
        (json!({}), "Set a stop"),
        (json!({"stop": null, "target": null}), "Set a stop"),
        (json!("2%"), "could not be read"),
        (
            json!({"stop": {"kind": "pct", "value": "2"}, "target": null, "mode": "live"}),
            "could not be read",
        ),
    ] {
        let (s, v) = e.w.preview(buy("5", "10", bad.clone())).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{bad}: {v}");
        assert!(err(&v).contains(why), "{bad}: {v}");
    }
    assert_eq!(e.count("alpaca_exit_plans"), 0);
    // Webull watches none, and says so.
    let (s, v) =
        e.w.post(
            "/api/webull/preview",
            json!({"mode": "paper", "symbol": "SPY", "side": "buy", "order_type": "limit",
                "qty": "1", "limit_price": "10", "exit": pct("2", "")}),
        )
        .await;
    assert!(s.is_client_error(), "{v}");
}

#[tokio::test]
async fn a_second_buy_joins_and_a_preview_from_before_is_refused() {
    let mut e = Eye::new().await;
    let (r, _) = e.shown(buy("100", "10", pct("2", ""))).await;
    // Seen with no stop open, and sent with one open.
    let (late, v) = e.shown(buy("50", "10", pct("2", ""))).await;
    assert_eq!(v["exit"]["joins"], Value::Null);
    e.sent(&r).await;
    let id = e.open()[0].id;
    let posts = e.sold().len();
    let (s, v) = e.w.send(&late).await;
    assert!(s.is_client_error(), "{v}");
    assert_eq!(
        err(&v),
        "The stop on this stock changed after this Preview. Preview again. Nothing was sent."
    );
    assert_eq!(
        (v["not_sent"].clone(), e.sold().len()),
        (json!(true), posts)
    );

    let cid = e.w.row(&r)["client_order_id"].as_str().unwrap().to_string();
    let order = e.fake().id_of(&cid).unwrap();
    e.fake().fill(&order, 100.0, 10.0).unwrap();
    e.spy(9.95);
    e.looks(4).await;
    assert_eq!(e.status(id), ExitStatus::On);
    // Read as it is now: 100 at 10.00 and 100 more at 11.00 are 10.50.
    let (r, v) = e.shown(buy("100", "11", pct("2", ""))).await;
    let x = &v["exit"];
    assert_eq!(
        (&x["joins"], &x["stop_about"]),
        (&json!(id), &json!("10.29")),
        "{v}"
    );
    let words = all_words(&v);
    for part in [
        "2% under your average fill",
        "One stop for these and the 100 it already covers.",
    ] {
        assert!(words.contains(part), "{part}: {words}");
    }
    let (_, v) = e.shown(buy("100", "11", pct("3", ""))).await;
    let words = all_words(&v);
    assert!(
        words.contains(
            "Your 100 covered already keep their stop 9.80 until this buy first fills. Then this covers all of them."
        ),
        "{words}"
    );
    e.sent(&r).await;
    assert_eq!((e.open().len(), e.open()[0].id), (1, id));
    // While it sells, no buy joins it.
    let ver = e.row(id).version;
    web::exits::sell_now(&house(&e.w.app), id, ver).unwrap();
    let (s, v) = e.w.preview(buy("10", "10", pct("2", ""))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert_eq!(
        err(&v),
        "Your stop on SPY is selling now: sort that out first, or buy without a stop. Nothing was held."
    );
}

#[tokio::test]
async fn shares_held_before_are_not_covered_and_it_says_so() {
    let e = Eye::new().await;
    e.fake().hold("SPY", 50.0, 10.0);
    let (_, v) = e.shown(buy("100", "10", pct("2", ""))).await;
    let words = all_words(&v);
    assert!(
        words.contains("Covers these 100, not the 50 you already held."),
        "{words}"
    );
}

#[tokio::test]
async fn a_refused_buy_ends_its_stop() {
    let mut e = Eye::new().await;
    let (r, _) = e.shown(buy("100", "10", pct("2", ""))).await;
    let no = json!({"code": 40310000, "message": "insufficient buying power"});
    e.fake()
        .next_place(alpaca::fake::NextPlace::Refuse(403, no.to_string()));
    let (_, v) = e.w.send(&r).await;
    assert_ne!(v["status"], "sent", "{v}");
    e.looks(3).await;
    assert!(e.open().is_empty(), "{:?}", e.open());
    let v = e.ticket().await;
    assert_eq!(v["exits"][0]["status"], "ended", "{v}");
    assert_eq!(e.told("NEEDS YOU"), 0);
}

#[tokio::test]
async fn a_market_buy_is_worked_out_from_the_price_now_or_refused() {
    let e = Eye::new().await;
    let b = json!({"symbol": "SPY", "side": "buy", "order_type": "market", "notional": "1000",
        "exit": pct("2", "")});
    let (s, v) = e.w.preview(b.clone()).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert_eq!(
        err(&v),
        "No fresh price for SPY, so its stop cannot be worked out. Use a limit, or buy without a stop. Nothing was held."
    );
    // One exchange's quote is no price to count from; its trade is.
    e.price(
        Source::Iex,
        "SPY",
        Arc::new(|now| {
            json!({"latestQuote": {"bp": 5.0, "ap": 25.0, "t": iso(now)},
                "latestTrade": {"p": 11.0, "t": iso(now)}})
        }),
    );
    let (_, v) = e.shown(b.clone()).await;
    assert_eq!(v["exit"]["stop_about"], "10.78", "{v}");
    e.price(Source::Sip, "SPY", quoted(9.99, 10.0, 0));
    let (_, v) = e.shown(b.clone()).await;
    assert_eq!(v["exit"]["stop_about"], "9.80", "{v}");
    let words = all_words(&v);
    for part in [
        "Worked out from 10.00 now. It settles at your real fill.",
        "After hours only whole shares sell. A part of a share waits for 9:30 am.",
    ] {
        assert!(words.contains(part), "{part}: {words}");
    }
    // A target leaves a part of a share, which a stop at the market still has.
    let not = "A part of a share left over is not covered then.";
    for (exit, stays) in [(pct("2", "4"), true), (pct("", "4"), false)] {
        let mut b = b.clone();
        (b["exit"], b["stop_price"]) = (exit, json!("9"));
        let (_, v) = e.shown(b).await;
        let words = all_words(&v);
        let covers = "The target sells whole shares only. Your stop still covers a part of a share left over.";
        assert_eq!(
            (words.contains(covers), words.contains(not)),
            (stays, !stays),
            "{words}"
        );
    }
    // Closed: the last known price, with its time.
    e.go_to(at_ny(5, 12, 0, 0));
    e.quiet();
    e.price(
        Source::Sip,
        "SPY",
        traded(10.0, at_ny(4, 19, 58, 0).timestamp_millis()),
    );
    let (_, v) = e.shown(b).await;
    assert_eq!(v["exit"]["stop_about"], "9.80", "{v}");
    let words = all_words(&v);
    assert!(
        words.contains("Worked out from the last trade, 10.00 at Dec 4 7:58 pm."),
        "{words}"
    );
}

#[tokio::test]
async fn a_size_a_limit_cannot_sell_is_refused() {
    let e = Eye::new().await;
    e.spy(9.99);
    let of = |exit: Value| {
        json!({"symbol": "SPY", "side": "buy", "order_type": "market", "notional": "5",
            "stop_price": "9", "exit": exit})
    };
    let mut rests = pct("2", "");
    rests["sale"] = json!("no_lower");
    rests["no_lower"] = json!("9.50");
    for x in [pct("", "4"), rests] {
        let (s, v) = e.w.preview(of(x)).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
        assert!(err(&v).starts_with("Under one share only a stop"), "{v}");
    }
    let (s, v) = e.w.preview(of(pct("2", ""))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
}

#[tokio::test]
async fn protect_covers_what_is_held_and_starts_once() {
    for live in [false, true] {
        let e = Eye::over(live).await;
        e.fake().hold("SPY", 100.0, 10.0);
        e.spy(10.5);
        let ask = |p: Value| json!({"mode": e.mode(), "symbol": "SPY", "plan": p});
        let (s, v) = e.w.post(PREVIEW, ask(pct("2", "10"))).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        let x = &v["exit"];
        assert_eq!(
            (&v["qty"], &x["on"], &x["stop_about"], &x["target_about"]),
            (&json!("100"), &json!(true), &json!("9.80"), &json!("11.00")),
            "{v}"
        );
        let words = v["words"].to_string();
        for part in [
            "2% under your average cost",
            "Covers the 100 shares you hold.",
        ] {
            assert!(words.contains(part), "{part}: {words}");
        }
        assert!(e.open().is_empty(), "a Preview started a stop");
        let r = json!({"ref": v["ref"]});
        let (s, v) = e.w.post(START, r.clone()).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        assert_eq!(
            (&v["exit"]["status"], &v["exit"]["stop"]["price"]),
            (&json!("on"), &json!("9.80")),
            "{v}"
        );
        assert_eq!(v["exit"]["mode"], e.mode());
        // All covered now: neither the same ref nor another Preview starts a second.
        let no = e.refused(START, r).await;
        assert!(no.contains("already covers all"), "{no}");
        let no = e.refused(PREVIEW, ask(pct("2", ""))).await;
        assert!(no.contains("already covers all the SPY you hold"), "{no}");
        assert_eq!(e.open().len(), 1);
        // Would sell at once, not held, not a stock, no price.
        e.fake().hold("AMD", 5.0, 50.0);
        let of = |sym: &str, p: Value| json!({"mode": e.mode(), "symbol": sym, "plan": p});
        let no = e.refused(PREVIEW, of("AMD", pct("2", ""))).await;
        assert!(no.starts_with("No fresh price for AMD now"), "{no}");
        e.price(Source::Sip, "AMD", quoted(40.0, 40.01, 0));
        let no = e.refused(PREVIEW, of("AMD", pct("2", ""))).await;
        assert!(no.contains("would sell at once"), "{no}");
        let no = e.refused(PREVIEW, of("QQQ", pct("2", ""))).await;
        assert!(no.starts_with("You hold no QQQ"), "{no}");
        assert!(e.sold().iter().all(|b| b["side"] == "buy"));
    }
}

#[tokio::test]
async fn a_protect_whose_shares_or_time_changed_does_not_start() {
    let e = Eye::new().await;
    e.fake().hold("SPY", 100.0, 10.0);
    e.spy(10.5);
    let ask = json!({"mode": "paper", "symbol": "SPY", "plan": pct("2", "")});
    let (_, v) = e.w.post(PREVIEW, ask.clone()).await;
    let r = json!({"ref": v["ref"]});
    e.fake().hold("SPY", 60.0, 10.0);
    let no = e.refused(START, r.clone()).await;
    assert_eq!(
        no,
        "Your SPY shares changed after this Preview. Preview again."
    );
    e.fake().hold("SPY", 100.0, 10.0);
    // It would sell at once by now.
    e.spy(9.0);
    let no = e.refused(START, r.clone()).await;
    assert!(no.contains("would sell at once"), "{no}");
    e.spy(10.5);
    e.w.later(601);
    let no = e.refused(START, r).await;
    assert_eq!(no, "This Preview ran out. Preview again.");
    let no = e.refused(START, json!({"ref": "nothing"})).await;
    assert_eq!(no, "This Preview is not known here. Preview again.");
    // Trading off: nothing is asked, and nothing starts.
    e.w.turn(false).await;
    let no = e.refused(PREVIEW, ask).await;
    assert!(no.contains("off"), "{no}");
    assert!(e.open().is_empty());
    // The ref of a buy's Preview starts nothing here.
    e.w.turn(true).await;
    let (r, _) = e.shown(buy("10", "10", pct("2", ""))).await;
    let no = e.refused(START, json!({ "ref": r })).await;
    assert_eq!(no, "This Preview is not known here. Preview again.");
    assert!(e.open().is_empty());
}

#[tokio::test]
async fn protect_waits_for_a_buy_that_is_still_filling() {
    let e = Eye::new().await;
    e.spy(10.5);
    let (id, order) = e.bought("100", "10", &plan("9.70", "")).await;
    e.fake().fill(&order, 40.0, 10.0).unwrap();
    // Filled at Alpaca and not yet read here: those 40 are the buy's, and not bare.
    let ask = json!({"mode": "paper", "symbol": "SPY", "plan": pct("2", "")});
    let no = e.refused(PREVIEW, ask).await;
    assert!(
        no.contains("A buy of SPY under your stop is still open"),
        "{no}"
    );
    assert_eq!(e.open().len(), 1);
    assert_eq!(e.status(id), ExitStatus::Waiting);
}

#[tokio::test]
async fn protect_with_real_money_stops_off_only_plans() {
    let e = Eye::over(true).await;
    e.stops_live(false);
    e.fake().hold("SPY", 100.0, 10.0);
    e.spy(10.5);
    let ask = json!({"mode": "live", "symbol": "SPY", "plan": pct("2", "")});
    let (s, v) = e.w.post(PREVIEW, ask.clone()).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["exit"]["on"], false, "{v}");
    assert_eq!(v["words"][0], "Planned only: nothing will sell for you.");
    let no = e.refused(START, json!({"ref": v["ref"]})).await;
    assert_eq!(no, "This Preview is not known here. Preview again.");
    // On at the Preview, off at the Start.
    e.stops_live(true);
    let (_, v) = e.w.post(PREVIEW, ask).await;
    e.stops_live(false);
    let no = e.refused(START, json!({"ref": v["ref"]})).await;
    assert_eq!(
        no,
        "Stops for real money were turned off after this Preview. Preview again."
    );
    assert!(e.open().is_empty());
}

#[tokio::test]
async fn protect_works_while_the_market_is_closed_from_the_last_known_price() {
    let mut e = Eye::new().await;
    e.go_to(at_ny(5, 12, 0, 0));
    e.fake().hold("SPY", 100.0, 10.0);
    let trail = json!({"stop": {"kind": "trail_pct", "value": "2"}, "target": null});
    let ask = |p: &Value| json!({"mode": "paper", "symbol": "SPY", "plan": p});
    let no = e.refused(PREVIEW, ask(&trail)).await;
    assert_eq!(no, "No price is known for SPY, so nothing was done.");
    let friday = at_ny(4, 19, 58, 0).timestamp_millis();
    e.price(Source::Sip, "SPY", traded(11.0, friday));
    let (s, v) = e.w.post(PREVIEW, ask(&trail)).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["exit"]["stop_about"], "10.78", "{v}");
    let words = v["words"].to_string();
    assert!(
        words.contains(
            "The market is closed. This is checked against the last trade, 11.00 at Dec 4 7:58 pm, and again when trading opens Sun 8:00 pm."
        ),
        "{words}"
    );
    let (s, v) = e.w.post(START, json!({"ref": v["ref"]})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let id = v["exit"]["id"].as_i64().unwrap();
    assert_eq!(v["exit"]["stop"]["price"], "10.78", "{v}");
    assert_eq!(e.row(id).high.as_deref(), Some("11.00"));
    e.looks(3).await;
    assert!(e.sold().is_empty());
}

#[tokio::test]
async fn a_line_moves_only_to_a_price_that_does_not_sell_now() {
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.50", "10.60"));
    e.spy(9.55);
    e.look().await;
    let v0 = e.row(id).version;
    let v = e.moved(id, v0, "stop", "9.40").await;
    assert_eq!(v["moved"], true, "{v}");
    assert_eq!(v["exit"]["stop"]["price"], "9.40", "{v}");
    let v1 = v["exit"]["version"].as_i64().unwrap();
    assert!(v1 > v0);
    // Another page, still at the old version.
    let v = e.moved(id, v0, "stop", "9.45").await;
    assert_eq!(
        (&v["moved"], &v["why"]),
        (&json!(false), &json!("version")),
        "{v}"
    );
    assert_eq!(v["exit"]["stop"]["price"], "9.40", "{v}");
    let v = e.moved(id, v1, "stop", "9.60").await;
    assert_eq!(v["why"], "would_sell", "{v}");
    assert_eq!(
        v["words"],
        "SPY is 9.55. A stop at 9.60 sells 100 now at about 9.55. Sell now?"
    );
    let v = e.moved(id, v1, "target", "9.50").await;
    assert_eq!(v["why"], "would_sell", "{v}");
    assert_eq!(e.row(id).version, v1);
    e.quiet();
    let v = e.moved(id, v1, "stop", "9.30").await;
    assert_eq!(v["why"], "no_price", "{v}");
    assert_eq!(e.row(id).version, v1);
    e.spy(9.55);
    let v = e.moved(id, v1, "target", "11").await;
    assert_eq!(v["exit"]["target"]["price"], "11.00", "{v}");
    // Not a price, both at once, and a stop there is not: refused as asked.
    let ver = e.row(id).version;
    for (which, price) in [("stop", "abc"), ("stop", "-1"), ("both", "9.40")] {
        let b = json!({"id": id, "version": ver, "which": which, "price": price});
        e.refused(MOVE, b).await;
    }
    let b = json!({"id": 999, "version": 1, "which": "stop", "price": "9.40"});
    assert_eq!(e.refused(MOVE, b).await, "There is no such stop.");
    // Selling, and over.
    web::exits::sell_now(&house(&e.w.app), id, ver).unwrap();
    let v = e.moved(id, e.row(id).version, "stop", "9.30").await;
    assert_eq!(v["why"], "selling", "{v}");
    e.until_sold(1).await;
    let (order, _, _) = e.last();
    e.fake().fill(&order, 100.0, 9.55).unwrap();
    e.until_over(id).await;
    let v = e.moved(id, e.row(id).version, "stop", "9.30").await;
    assert_eq!(
        (&v["why"], &v["exit"]["status"]),
        (&json!("ended"), &json!("sold")),
        "{v}"
    );
}

#[tokio::test]
async fn a_moved_stop_is_the_one_that_sells() {
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.50", ""));
    e.spy(9.6);
    e.looks(2).await;
    let v = e.moved(id, e.row(id).version, "stop", "9.55").await;
    assert_eq!(v["moved"], true, "{v}");
    e.spy(9.52);
    e.looks(2).await;
    assert_eq!(e.status(id), ExitStatus::Selling);
    assert_eq!(e.told("Stop 9.55 hit"), 1, "{:?}", e.w.msgs.sent());
}

#[tokio::test]
async fn a_trailing_stop_moved_keeps_trailing_at_its_new_distance() {
    let mut e = Eye::new().await;
    let trail = ExitPlan {
        stop: leg("trail_dollars", "0.50"),
        ..plan("", "")
    };
    let id = e.held("SPY", "100", 10.0, &trail);
    e.spy(10.0);
    e.looks(2).await;
    let v = e.moved(id, e.row(id).version, "stop", "9.70").await;
    assert_eq!(v["exit"]["stop"]["price"], "9.70", "{v}");
    assert_eq!(v["exit"]["stop"]["kind"], "trail_dollars", "{v}");
    e.spy(11.0);
    e.looks(3).await;
    assert_eq!(e.row(id).prices.stop.as_deref(), Some("10.70"));
    // Let go at its high: that would sell now, so it is asked and nothing is kept.
    let before = e.row(id);
    let v = e.moved(id, before.version, "stop", "11").await;
    assert_eq!(
        (&v["moved"], &v["why"]),
        (&json!(false), &json!("would_sell")),
        "{v}"
    );
    assert_eq!(
        v["words"],
        "SPY is 11.00. A stop at 11.00 sells 100 now at about 11.00. Sell now?"
    );
    // Over a high not raised yet but under the price: it would not sell, and has no place there.
    e.spy(12.0);
    let b = json!({"id": id, "version": before.version, "which": "stop", "price": "11.50"});
    let w = e.refused(MOVE, b).await;
    assert!(w.contains("A trailing stop must be under 11.00"), "{w}");
    e.quiet();
    e.go_to(at_ny(5, 12, 0, 0));
    let friday = at_ny(4, 19, 58, 0).timestamp_millis();
    e.price(Source::Sip, "SPY", traded(10.9, friday));
    let v = e.moved(id, before.version, "stop", "11.20").await;
    assert_eq!(v["why"], "would_sell", "{v}");
    let w = v["words"].as_str().unwrap();
    assert!(w.contains("Nothing can be sold until trading opens") && !w.contains("Sell now"));
    let after = e.row(id);
    assert_eq!((after.version, after.plan), (before.version, before.plan));
    assert!(e.sold().is_empty());
}

#[tokio::test]
async fn a_line_moves_while_closed_and_is_checked_when_trading_opens() {
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.50", "10.60"));
    e.spy(10.0);
    e.look().await;
    e.go_to(at_ny(5, 12, 0, 0));
    e.quiet();
    let ver = e.row(id).version;
    let v = e.moved(id, ver, "stop", "9.40").await;
    assert_eq!(v["why"], "no_price", "{v}");
    let friday = at_ny(4, 19, 58, 0).timestamp_millis();
    e.price(Source::Sip, "SPY", traded(9.55, friday));
    let v = e.moved(id, ver, "stop", "9.60").await;
    assert_eq!(
        (&v["moved"], &v["why"], &v["exit"]["watch"]),
        (&json!(false), &json!("would_sell"), &json!("closed")),
        "{v}"
    );
    let words = v["words"].as_str().unwrap();
    assert!(
        words.contains("Nothing can be sold until trading opens Sun 8:00 pm")
            && words.contains("the last trade, 9.55 at Dec 4 7:58 pm")
            && !words.contains("Sell now"),
        "{words}"
    );
    let v = e.moved(id, ver, "target", "9.50").await;
    assert_eq!(v["why"], "would_sell", "{v}");
    let v = e.moved(id, ver, "stop", "9.40").await;
    assert_eq!(v["moved"], true, "{v}");
    let words = v["exit"]["words"].as_str().unwrap();
    assert!(
        words.contains("Checked against the last trade, 9.55 at Dec 4 7:58 pm. It is checked again when trading opens Sun 8:00 pm."),
        "{words}"
    );
    e.looks(3).await;
    assert!(e.sold().is_empty());
    // Open: those words are over, and a gap under the stop sells.
    e.go_to(at_ny(6, 20, 1, 0));
    e.quiet();
    e.price(Source::Overnight, "SPY", quoted(9.5, 9.51, 0));
    e.look().await;
    let words = e.json(id)["words"].to_string();
    assert!(!words.contains("Checked against"), "{words}");
    e.price(Source::Overnight, "SPY", quoted(9.3, 9.31, 0));
    e.looks(5).await;
    assert_eq!(e.status(id), ExitStatus::Selling);
}

#[tokio::test]
async fn a_side_or_all_of_it_is_taken_off() {
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.50", "10.60"));
    e.spy(10.0);
    e.look().await;
    let ver = e.row(id).version;
    let b = |which: &str, v: i64| json!({"id": id, "version": v, "which": which});
    let (s, v) = e.w.post(REMOVE, b("target", ver)).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(
        (&v["exit"]["target"], &v["exit"]["status"]),
        (&Value::Null, &json!("on")),
        "{v}"
    );
    let ver2 = v["exit"]["version"].as_i64().unwrap();
    let no = e.refused(REMOVE, b("both", ver)).await;
    assert!(no.contains("changed a moment ago"), "{no}");
    let no = e.refused(REMOVE, b("target", ver2)).await;
    assert_eq!(no, "That side is not on it any more.");
    let (_, v) = e.w.post(REMOVE, b("stop", ver2)).await;
    assert_eq!(v["exit"]["status"], "ended", "{v}");
    e.spy(9.0);
    e.looks(4).await;
    assert!(e.sold().is_empty());

    // Stop selling is the same button on a row that sells.
    let id = e.held("AMD", "20", 50.0, &plan("48", "60"));
    e.price(Source::Sip, "AMD", quoted(47.0, 47.01, 0));
    e.looks(3).await;
    assert_eq!(e.status(id), ExitStatus::Selling);
    let ver = e.row(id).version;
    let one = json!({"id": id, "version": ver, "which": "stop"});
    let no = e.refused(REMOVE, one).await;
    assert!(no.starts_with("It is selling now."), "{no}");
    let both = json!({"id": id, "version": ver, "which": "both"});
    let (s, v) = e.w.post(REMOVE, both).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["exit"]["status"], "ended", "{v}");
    assert!(e.fake().open_now().iter().all(|o| o["symbol"] != "AMD"));
}

#[tokio::test]
async fn taking_a_stop_off_a_buy_leaves_the_buy() {
    let e = Eye::new().await;
    let (r, _) = e.shown(buy("100", "10", pct("2", ""))).await;
    e.sent(&r).await;
    let row = &e.open()[0];
    let b = json!({"id": row.id, "version": row.version, "which": "both"});
    let (s, v) = e.w.post(REMOVE, b).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["exit"]["status"], "ended", "{v}");
    let words = v["exit"]["words"].as_str().unwrap();
    assert!(words.contains("Its buy goes on without a stop."), "{words}");
    let open = e.fake().open_now();
    assert!(open.iter().any(|o| o["side"] == "buy"), "{open:?}");
}

#[tokio::test]
async fn off_all_ends_the_stops_it_was_told_of_and_no_other() {
    let mut e = Eye::new().await;
    let a = e.held("SPY", "100", 10.0, &plan("9.50", ""));
    let b = e.held("AMD", "20", 50.0, &plan("48", ""));
    e.price(Source::Sip, "AMD", quoted(47.0, 47.01, 0));
    e.spy(10.0);
    e.looks(3).await;
    assert_eq!(e.status(b), ExitStatus::Selling);
    let c = e.held("QQQ", "5", 100.0, &plan("90", ""));
    let no = e
        .refused(OFF_ALL, json!({"mode": "paper", "ids": []}))
        .await;
    assert!(no.contains("nothing was changed"), "{no}");
    // A row of the other mode is not this one's to end.
    let (_, v) = e.w.post(OFF_ALL, json!({"mode": "live", "ids": [a]})).await;
    assert_eq!(v["ended"], json!([]), "{v}");
    let (s, v) =
        e.w.post(OFF_ALL, json!({"mode": "paper", "ids": [a, b]}))
            .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["ended"], json!([a]), "{v}");
    // The one that sells, and the one that came after the page was read.
    let left: Vec<i64> = v["left"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_i64().unwrap())
        .collect();
    assert!(left.contains(&b) && left.contains(&c), "{v}");
    assert_eq!(e.status(a), ExitStatus::Ended);
    assert_eq!(e.status(c), ExitStatus::On);
}

#[tokio::test]
async fn the_real_money_switch_needs_its_proof_and_names_what_it_ends() {
    let mut e = Eye::over(true).await;
    e.stops_live(false);
    let on = |more: Value| {
        let mut b = json!({"on": true});
        b.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        b
    };
    for bad in [
        on(json!({})),
        on(json!({"confirm": true})),
        on(json!({"password": PASSWORD})),
        on(json!({"confirm": true, "password": "not this one"})),
        on(json!({"confirm": true, "password": PASSWORD, "ids": []})),
        on(json!({"confirm": true, "password": PASSWORD, "mode": "live"})),
    ] {
        e.refused(LIVE, bad).await;
        assert_eq!(e.w.get(LIVE).await.1["on"], false);
    }
    let (s, v) =
        e.w.post(LIVE, on(json!({"confirm": true, "password": PASSWORD})))
            .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v, json!({"on": true, "open": []}));
    assert_eq!(e.ticket().await["exits_live_on"], true);

    let id = e.held("SPY", "100", 10.0, &plan("9.50", ""));
    let sells = e.held("AMD", "20", 50.0, &plan("48", ""));
    e.price(Source::Sip, "AMD", quoted(47.0, 47.01, 0));
    e.spy(10.0);
    e.looks(3).await;
    assert_eq!(e.w.get(LIVE).await.1["open"].as_array().unwrap().len(), 2);
    let no = e.refused(LIVE, json!({"on": false})).await;
    assert!(no.contains("names the stops it ends"), "{no}");
    assert_eq!(e.w.get(LIVE).await.1["on"], true);
    // Off works with the server's key gone.
    let seal = e.w.dir.path().join("data/seal.key");
    let kept = std::fs::read(&seal).unwrap();
    std::fs::remove_file(&seal).unwrap();
    std::fs::create_dir(&seal).unwrap();
    let (s, v) = e.w.post(LIVE, json!({"on": false, "ids": [id]})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["on"], false, "{v}");
    let open = v["open"].as_array().unwrap();
    assert_eq!((open.len(), &open[0]["id"]), (1, &json!(sells)), "{v}");
    std::fs::remove_dir(&seal).unwrap();
    std::fs::write(&seal, kept).unwrap();
    assert_eq!(e.w.get(LIVE).await.1["on"], false);
    assert_eq!(e.status(id), ExitStatus::Ended);
    // Each change is a row in Changes.
    let q = "SELECT what, after FROM changes ORDER BY id DESC LIMIT 2";
    let rows = e.w.store.query_json(q, &[]).unwrap();
    assert!(
        rows.iter()
            .all(|r| r["what"].as_str().unwrap().contains("alpaca")),
        "{rows:?}"
    );
}

#[tokio::test]
async fn real_money_trading_off_names_the_stops_that_still_sell() {
    let e = Eye::over(true).await;
    let off = json!({"on": false});
    let (s, v) = e.w.post("/api/alpaca/live/trading", off.clone()).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(v.get("exits").is_none(), "{v}");
    e.w.live_turn(true).await;
    let id = e.held("SPY", "100", 10.0, &plan("9.50", ""));
    let (_, v) = e.w.post("/api/alpaca/live/trading", off).await;
    assert_eq!(v["exits"][0]["id"], id, "{v}");
    assert_eq!(e.status(id), ExitStatus::On);
    // The page checks the keys of this read: it has no new one.
    let (_, v) = e.w.get("/api/alpaca/live/trading").await;
    assert!(v.get("exits").is_none(), "{v}");
}

#[tokio::test]
async fn the_usual_stop_is_kept_without_a_price_in_it() {
    let e = Eye::new().await;
    assert_eq!(
        e.w.get(PRESET).await.1,
        json!({"plan": null, "saved_at": null})
    );
    let trail = json!({"stop": {"kind": "trail_pct", "value": "2"},
        "target": {"kind": "dollars", "value": "0.50"}});
    let (s, v) = e.w.post(PRESET, json!({"plan": trail})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["plan"]["stop"]["kind"], "trail_pct", "{v}");
    assert_eq!(v["plan"]["floor_pct"], 10, "{v}");
    assert!(v["saved_at"].is_string(), "{v}");
    assert_eq!(e.w.get(PRESET).await.1, v);
    let fixed = json!({"stop": {"kind": "price", "value": "9"}, "target": null});
    for bad in [
        json!({}),
        json!({"plan": fixed}),
        json!({"plan": {"stop": null, "target": null}}),
        json!({"plan": null, "x": 1}),
    ] {
        e.refused(PRESET, bad).await;
        assert_eq!(e.w.get(PRESET).await.1, v);
    }
    let (_, v) = e.w.post(PRESET, json!({"plan": null})).await;
    assert_eq!(v["plan"], Value::Null, "{v}");
    assert!(v["saved_at"].is_string(), "{v}");
}

#[tokio::test]
async fn every_route_of_the_stops_needs_the_login() {
    let e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.50", ""));
    for p in [LIVE, PRESET] {
        let (s, _) = e.w.call("GET", p, None, false).await;
        assert_eq!(s, StatusCode::UNAUTHORIZED, "{p}");
    }
    let one = json!({"id": id, "version": 1});
    for (p, b) in [
        (
            PREVIEW,
            json!({"mode": "paper", "symbol": "SPY", "plan": pct("2", "")}),
        ),
        (START, json!({"ref": "x"})),
        (
            MOVE,
            json!({"id": id, "version": 1, "which": "stop", "price": "9"}),
        ),
        ("/api/alpaca/exits/sell-now", one.clone()),
        ("/api/alpaca/exits/resume", one),
        (REMOVE, json!({"id": id, "version": 1, "which": "both"})),
        (OFF_ALL, json!({"mode": "paper", "ids": [id]})),
        (LIVE, json!({"on": false, "ids": [id]})),
        (PRESET, json!({"plan": null})),
    ] {
        assert!(router::is_write(p), "{p}");
        let (s, _) = e.w.call("POST", p, Some(b.clone()), false).await;
        assert_eq!(s, StatusCode::UNAUTHORIZED, "{p}");
        let mut more = b;
        more["more"] = json!(1);
        let (s, v) = e.w.post(p, more).await;
        assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{p}: {v}");
    }
    assert_eq!(e.status(id), ExitStatus::On);
}

#[tokio::test]
async fn resume_watches_again_and_its_refusals_are_plain() {
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.50", ""));
    e.spy(10.0);
    e.look().await;
    let row = e.row(id);
    let needs = e.w.store.apaper_exits().exit_to(
        id,
        row.version,
        ExitStatus::NeedsYou,
        "Look at it.",
        &engine::exits::prices,
        &store::stamp(e.now()),
    );
    assert!(matches!(needs.unwrap(), ExitMoved::Done(_)));
    let path = "/api/alpaca/exits/resume";
    let old = json!({"id": id, "version": row.version});
    let no = e.refused(path, old).await;
    assert!(no.contains("changed a moment ago"), "{no}");
    let now = json!({"id": id, "version": e.row(id).version});
    let (s, v) = e.w.post(path, now).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["exit"]["status"], "on", "{v}");
}

#[tokio::test]
async fn track_price_reads_the_stops_sources_where_schwab_has_nothing_fresh() {
    let e = Eye::new().await;
    // Schwab's fake answers with a quote from long ago.
    let at = |q: &str| format!("/api/schwab/quote?symbol=SPY{q}");
    let (_, plain) = e.w.get(&at("")).await;
    let (_, none) = e.w.get(&at("&for=alpaca")).await;
    assert_eq!(none["src"], plain["src"], "no other price: Schwab's answer");
    let tried = e.asked.lock().unwrap().clone();
    assert!(
        !tried.is_empty() && !tried.iter().any(|t| t.0 == Source::Schwab),
        "{tried:?}"
    );
    e.go_to(at_ny(6, 21, 0, 0));
    let old = e.now().timestamp_millis() - 5_000;
    e.price(
        Source::Overnight,
        "SPY",
        Arc::new(move |now| {
            json!({"latestQuote": {"bp": 9.5, "ap": 9.52, "t": iso(now - 5_000)},
                "latestTrade": {"p": 5.0, "t": iso(now)}})
        }),
    );
    let (s, v) = e.w.get(&at("&for=alpaca")).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(
        (&v["bid"], &v["ask"], &v["last"], &v["age_s"]),
        (&json!(9.5), &json!(9.52), &Value::Null, &json!(5)),
        "the overnight feed's trade is late and is not a price: {v}"
    );
    assert_eq!(
        (&v["src"], &v["realtime"], &v["quote_time"]),
        (&json!("Alpaca (overnight)"), &json!(true), &json!(old)),
        "{v}"
    );
    // Every other ticket reads Schwab alone, as before.
    let asked = e.asked.lock().unwrap().len();
    let (_, v) = e.w.get(&at("")).await;
    assert_ne!(v["src"], "Alpaca (overnight)");
    assert_eq!(e.asked.lock().unwrap().len(), asked);
}

/// Disconnect takes the paper keys away, which trade as well as read the news. The question says
/// so and names the paper stops that are on.
#[tokio::test]
async fn the_question_before_the_paper_keys_go_names_what_stops() {
    let e = Eye::new().await;
    let ask = async || {
        let body = json!({"login": "alpaca"});
        let (s, v) = e.w.post("/api/setup/disconnect", body).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        v["confirm"].as_str().unwrap().to_string()
    };
    let q = ask().await;
    assert!(q.starts_with("Disconnect Alpaca?"), "{q}");
    assert!(q.contains("Alpaca paper trading stops"), "{q}");
    assert!(q.contains("scanner's Alpaca lists"), "{q}");
    assert!(!q.contains("cannot sell from then on"), "{q}");
    let id = e.held("SPY", "10", 50.0, &plan("49", ""));
    let q = ask().await;
    assert!(
        q.contains("cannot sell from then on: SPY, 10 shares. It stays"),
        "{q}"
    );
    assert_eq!(e.status(id), ExitStatus::On, "asking ended it");
    e.held("QQQ", "1", 50.0, &plan("49", ""));
    let q = ask().await;
    assert!(q.contains("These 2 stops cannot sell from then on"), "{q}");
}
