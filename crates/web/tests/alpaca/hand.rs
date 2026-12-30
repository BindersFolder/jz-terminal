//! What a stop still covers and may sell once its owner trades by hand, an answer is lost, Alpaca
//! refuses, or a price list grows old.

use super::*;

fn iso_row(bid: f64, ask: f64, trade: f64, at: i64) -> Raw {
    Arc::new(move |now| {
        json!({"latestQuote": {"bp": bid, "ap": ask, "t": iso(now)},
            "latestTrade": {"p": trade, "t": iso(at)}})
    })
}

fn schwab_row(bid: f64, ask: f64, trade: f64, at: i64) -> Raw {
    Arc::new(move |now| {
        json!({"realtime": true, "bid": bid, "ask": ask, "quote_time": now, "last": trade,
            "trade_time": at})
    })
}

/// One trade after hours, beside a bid too far under its ask to count alone: Alpaca shows it, then
/// Schwab with a time of its own, then Alpaca again.
#[tokio::test]
async fn one_trade_seen_at_two_sources_is_one_trade() {
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.70", ""));
    e.go_to(at_ny(4, 17, 0, 0));
    let t = e.now().timestamp_millis() + 2000;
    e.price(Source::Sip, "SPY", iso_row(9.1, 10.6, 9.2, t));
    e.looks(5).await;
    for _ in 0..2 {
        e.quiet();
        e.price(Source::Schwab, "SPY", schwab_row(9.1, 10.6, 9.2, t + 7));
        e.look().await;
        assert!(e.sold().is_empty(), "one trade sold: {:?}", e.w.msgs.sent());
        e.quiet();
        e.price(Source::Sip, "SPY", iso_row(9.1, 10.6, 9.2, t));
        e.look().await;
        assert!(e.sold().is_empty(), "one trade sold: {:?}", e.w.msgs.sent());
    }
    let said = "Only one trade at 9.20 (bid 9.10), under your stop. Waiting for a second.";
    assert_eq!(e.told(said), 1, "{:?}", e.w.msgs.sent());
    assert_eq!(e.json(id)["words"], said);
    // Another trade, seen at the other source: that is the second.
    e.quiet();
    e.price(
        Source::Schwab,
        "SPY",
        schwab_row(9.1, 10.6, 9.2, e.now().timestamp_millis()),
    );
    e.look().await;
    assert_eq!(e.sold().len(), 1, "{:?}", e.json(id));
}

/// A refusal of long ago, or of the other side, is not the first of two.
#[tokio::test]
async fn an_old_refusal_of_the_target_is_not_the_stops_first() {
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.70", "10.40"));
    let refuse = |e: &Eye, why: &str| e.fake().next_place(NextPlace::Refuse(403, why.into()));
    refuse(&e, "no target");
    e.spy(10.4);
    e.look().await;
    e.spy(10.1);
    e.looks(700).await;
    // The target's own next try, half an hour on, is refused once too.
    refuse(&e, "no target again");
    e.spy(10.4);
    e.look().await;
    e.spy(10.1);
    e.looks(3).await;
    assert_eq!((e.status(id), e.sold().len()), (ExitStatus::On, 2));
    // And the stop right after it.
    refuse(&e, "no stop");
    e.spy(9.6);
    e.looks(3).await;
    assert_eq!((e.status(id), e.sold().len()), (ExitStatus::Selling, 3));
    e.looks(4).await;
    assert_eq!((e.status(id), e.sold().len()), (ExitStatus::Selling, 4));
    assert_eq!(e.told("NEEDS YOU"), 0, "{:?}", e.w.msgs.sent());
}

/// The stop's sale ended with nothing filled, and the owner sold the shares another way: the row
/// is over, and a new stop can go on.
#[tokio::test]
async fn a_stop_that_sold_nothing_ends_once_its_shares_are_gone() {
    // After hours, under the floor after one sale that did not fill.
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.60", ""));
    e.go_to(at_ny(4, 17, 0, 0));
    e.spy(9.5);
    e.looks(5).await;
    assert_eq!((e.status(id), e.sold().len()), (ExitStatus::Selling, 1));
    e.spy(8.4);
    e.looks(8).await;
    for o in e.fake().open_now() {
        let id = o["id"].as_str().unwrap();
        e.fake().move_to(id, "canceled").unwrap();
    }
    e.fake().hold("SPY", 0.0, 10.0);
    e.looks(30).await;
    let over = |e: &Eye| {
        let r = e.row(id);
        assert_eq!(r.status, ExitStatus::Ended, "{r:?}");
        let said = "Your account holds none of it now, so its stop is off.";
        assert_eq!(r.detail, said);
        assert_eq!(e.told(said), 1, "{:?}", e.w.msgs.sent());
        assert_eq!(e.sold().len(), 1);
    };
    over(&e);
    // In the day, refused once.
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.70", ""));
    e.fake()
        .next_place(NextPlace::Refuse(403, "no first".into()));
    e.spy(9.6);
    e.looks(2).await;
    assert_eq!((e.status(id), e.sold().len()), (ExitStatus::Selling, 1));
    e.fake().hold("SPY", 0.0, 10.0);
    e.looks(30).await;
    over(&e);
    assert_eq!(e.start("SPY", "10", 9.6, &plan("9.00", "")), id + 1);
}

/// The halt list stops being read while the stock is on it: prices of now decide, as with no list.
#[tokio::test]
async fn a_halt_list_grown_old_does_not_hold_a_stop_back() {
    for resumes in ["", "10:05:00"] {
        let mut e = Eye::new().await;
        let id = e.held("SPY", "100", 10.0, &plan("9.70", ""));
        e.spy(9.9);
        e.looks(2).await;
        e.halts(&[("SPY", resumes)]);
        e.looks(2).await;
        assert_eq!(e.json(id)["watch"], "halted");
        e.go_to(at_ny(4, 11, 0, 0));
        e.spy(9.9);
        e.looks(3).await;
        let v = e.json(id);
        assert_eq!(
            (&v["watch"], &v["watch_words"]),
            (
                &json!("yes"),
                &json!("Watched by your server. The halt list is old.")
            ),
            "{v}"
        );
        let said = "the halt list is old (made 10:00 am) and still has SPY as halted. This stop goes by the prices of now, and sells if it is hit.";
        assert_eq!(e.told(said), 1, "{resumes:?}: {:?}", e.w.msgs.sent());
        e.spy(9.0);
        e.look().await;
        assert!(e.sold().is_empty(), "one reading sold");
        e.look().await;
        assert_eq!(e.sold().len(), 1, "{resumes:?}: {:?}", e.w.msgs.sent());
        assert_eq!(e.told("the halt list is old"), 1);
    }
}

/// A halted stock's prices are old: the row says so and sells nothing, however old the list is.
#[tokio::test]
async fn a_halt_list_grown_old_makes_no_old_price_new() {
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.70", ""));
    e.halts(&[("SPY", "")]);
    e.look().await;
    e.go_to(at_ny(4, 11, 0, 0));
    e.price(Source::Sip, "SPY", quoted(9.0, 9.01, 1800));
    e.looks(30).await;
    assert!(e.sold().is_empty());
    assert_eq!(e.json(id)["watch"], "not_checked");
}

/// The resume time has come and the list is not newer yet: a trade made after it shows that the
/// stock trades. A quote does not: quotes come first, and the time can be put off.
#[tokio::test]
async fn a_trade_after_the_resume_time_ends_the_wait_for_a_newer_list() {
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.70", ""));
    let resumes = at_ny(4, 10, 1, 0);
    e.halts(&[("SPY", "10:01:00")]);
    e.spy(9.6);
    e.looks(3).await;
    assert_eq!(e.json(id)["watch"], "halted");
    e.go_to(resumes);
    e.looks(4).await;
    assert!(e.sold().is_empty(), "sold on quotes alone");
    assert_eq!(e.json(id)["watch"], "halted");
    // A trade from before the time says nothing.
    let old = resumes.timestamp_millis() - 1;
    e.price(Source::Sip, "SPY", iso_row(9.6, 9.61, 9.6, old));
    e.looks(2).await;
    assert!(e.sold().is_empty());
    let new = e.now().timestamp_millis() + 1000;
    e.price(Source::Sip, "SPY", iso_row(9.6, 9.61, 9.6, new));
    e.look().await;
    assert!(e.sold().is_empty(), "one reading after the halt sold");
    e.look().await;
    assert_eq!(e.sold().len(), 1, "{:?}", e.json(id));
    assert_eq!(e.status(id), ExitStatus::Selling);
}

/// Nasdaq fills in a pause's end late. A trade made after the pause began and after the list was
/// made shows that the stock trades; one made before either shows nothing, however late it comes.
#[tokio::test]
async fn a_trade_after_the_halt_and_after_its_list_shows_that_the_stock_trades() {
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.70", ""));
    e.go_to(at_ny(4, 10, 5, 0));
    e.halts_from("10:01:00", &[("SPY", "")]);
    // From before the pause, and from after its start but before the list.
    for t in [at_ny(4, 10, 0, 59), at_ny(4, 10, 4, 59)] {
        let t = t.timestamp_millis();
        e.price(Source::Sip, "SPY", iso_row(9.6, 9.61, 9.6, t));
        e.looks(3).await;
        assert!(e.sold().is_empty(), "sold on a trade from before");
        assert_eq!(e.json(id)["watch"], "halted");
    }
    let trades = |e: &Eye, bid: f64| {
        let t = e.now().timestamp_millis() + 1000;
        e.price(Source::Sip, "SPY", iso_row(bid, bid + 0.01, bid, t));
    };
    trades(&e, 9.9);
    e.look().await;
    assert_eq!(e.json(id)["watch"], "yes", "{}", e.json(id));
    // Paused again right after: that trade says nothing of the new pause.
    e.go_to(at_ny(4, 10, 6, 0));
    e.halts_from("10:05:40", &[("SPY", "")]);
    e.spy(9.6);
    e.looks(4).await;
    assert_eq!(e.json(id)["watch"], "halted");
    assert!(e.sold().is_empty(), "sold in the second pause");
    trades(&e, 9.6);
    e.look().await;
    assert!(e.sold().is_empty(), "one reading after the halt sold");
    e.look().await;
    assert_eq!(e.sold().len(), 1, "{:?}", e.json(id));
}

/// "No access" and "too many requests" are no word on the order: they never count as refusals.
#[tokio::test]
async fn a_sale_answered_401_or_429_is_tried_again_and_never_counts_as_refused() {
    for live in [false, true] {
        for status in [401, 429] {
            let mut e = Eye::over(live).await;
            let id = e.held("SPY", "100", 10.0, &plan("9.70", ""));
            for _ in 0..3 {
                e.fake()
                    .next_place(NextPlace::Refuse(status, "not now".into()));
            }
            e.spy(9.6);
            for _ in 0..22 {
                if e.fake().open_now().is_empty() {
                    e.look().await;
                }
            }
            let at = format!("live {live}, {status}: {:?}", e.w.msgs.sent());
            assert_eq!(e.status(id), ExitStatus::Selling, "{at}");
            assert_eq!(e.sells(), 4, "{at}");
            assert_eq!(e.fake().open_now().len(), 1, "{at}");
            assert_eq!(e.told("NEEDS YOU"), 0, "{at}");
            assert_eq!(
                e.told(&format!("Alpaca answered {status}: not now")),
                1,
                "{at}"
            );
        }
    }
}

fn with_stop(qty: &str, limit: &str, kind: &str, value: &str) -> Value {
    json!({"symbol": "SPY", "side": "buy", "order_type": "limit", "qty": qty, "limit_price": limit,
        "exit": {"stop": {"kind": kind, "value": value}, "target": null}})
}

const SOLD_BY_HAND: &str = "You sold the shares it covered, so its stop is off.";
const CLOSING: &str =
    "Your old stop on SPY is still being closed: preview again in a few seconds. Nothing was held.";

impl Eye {
    /// An order of the owner's from this app's ticket, working at Alpaca. Its id there.
    async fn by_hand(&self, b: Value) -> String {
        let (r, _) = self.shown(b).await;
        let v = self.sent(&r).await;
        assert_eq!(v["status"], "sent", "{v}");
        let row = self.order_row(&r);
        self.fake()
            .id_of(row["client_order_id"].as_str().unwrap())
            .unwrap()
    }

    /// The same, filled at once.
    async fn hand(&self, b: Value, price: f64) {
        let qty: f64 = b["qty"].as_str().unwrap().parse().unwrap();
        let o = self.by_hand(b).await;
        self.fake().fill(&o, qty, price).unwrap();
    }

    fn sells(&self) -> usize {
        let sent = self.sold();
        sent.iter().filter(|b| b["side"] == "sell").count()
    }
}

/// Sold by hand in this app and bought back before the account is read again: the old stop and
/// the old target are not for the new shares.
#[tokio::test]
async fn shares_bought_back_after_a_sale_by_hand_are_not_the_old_row_s() {
    for (live, wait, back) in [
        (true, 0, 9.5),
        (true, 1, 10.65),
        (false, 0, 9.5),
        (false, 1, 9.5),
        (false, 0, 10.65),
        (false, 40, 9.5),
    ] {
        let mut e = Eye::over(live).await;
        let id = e.held("SPY", "40", 10.0, &plan("9.70", "10.60"));
        e.spy(9.8);
        e.looks(3).await;
        e.hand(sell("40"), 9.8).await;
        e.looks(wait).await;
        e.spy(back);
        e.hand(buy_limit("40", &back.to_string()), back).await;
        e.looks(12).await;
        let at = format!("live {live}, {wait} looks, back at {back}");
        assert_eq!(e.sells(), 1, "{at}: {:?}", e.w.msgs.sent());
        let r = e.row(id);
        assert_eq!((r.status, r.qty.as_str()), (ExitStatus::Ended, "0"), "{at}");
        assert_eq!(e.told(SOLD_BY_HAND), 1, "{at}: {:?}", e.w.msgs.sent());
        assert_eq!(e.told("Every SPY share"), 0, "{at}");
    }
}

/// The averaging-down rule is about shares held: once a stop has sold them, a buy is a new trade,
/// though the ticket's last read of the account still shows them.
#[tokio::test]
async fn a_buy_below_the_shares_a_stop_has_just_sold_is_not_averaging_down() {
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.70", "10.60"));
    e.go_to(at_ny(4, 17, 0, 0));
    e.spy(9.9);
    e.looks(3).await;
    let (_, v) = e.w.get("/api/alpaca/ticket").await;
    assert_eq!(v["positions"][0]["symbol"], "SPY", "{v}");
    e.w.snapshots(&[(
        "sip",
        Snap {
            last: (9.65, 1),
            bid: 9.64,
            ask: 9.66,
            age: 1,
        },
    )]);
    let buy = || {
        let mut b = buy_limit("10", "9.65");
        b["session"] = json!("extended");
        b
    };
    let (s, v) = e.w.preview_in(false, buy()).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert!(v.to_string().contains("no averaging down"), "{v}");
    e.spy(9.65);
    e.looks(6).await;
    assert_eq!(e.status(id), ExitStatus::Selling);
    let (order, _, _) = e.last();
    e.fake().fill(&order, 100.0, 9.65).unwrap();
    let (s, v) = e.w.preview_in(false, buy()).await;
    assert_eq!(s, StatusCode::OK, "{v}");
}

/// The price goes under the stop as the owner's own sale fills: nothing more is sent or said.
#[tokio::test]
async fn a_stop_hit_as_its_shares_are_sold_by_hand_sends_nothing() {
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.70", ""));
    e.spy(9.6);
    e.look().await;
    e.hand(sell("100"), 9.65).await;
    e.looks(10).await;
    assert_eq!((e.status(id), e.sells()), (ExitStatus::Ended, 1));
    assert_eq!(e.told("NOT sold"), 0, "{:?}", e.w.msgs.sent());
    assert_eq!(e.told(SOLD_BY_HAND), 1, "{:?}", e.w.msgs.sent());
}

/// Bought again with a stop: worked out from the new buy alone, as if the old one never was.
#[tokio::test]
async fn a_stop_with_a_buy_after_a_sale_by_hand_starts_afresh() {
    for (kind, back, about) in [("pct", 12.0, "11.76"), ("trail_pct", 11.0, "10.78")] {
        for wait in [0, 2] {
            let mut e = Eye::new().await;
            let two = ExitPlan {
                stop: leg(kind, "2"),
                ..plan("", "")
            };
            let id = e.held("SPY", "100", 10.0, &two);
            e.spy(12.0);
            e.looks(3).await;
            e.hand(sell("100"), 12.0).await;
            e.looks(wait).await;
            e.spy(back);
            let (r, v) = e
                .shown(with_stop("100", &back.to_string(), kind, "2"))
                .await;
            let x = &v["exit"];
            assert_eq!(
                (&x["joins"], &x["stop_about"]),
                (&Value::Null, &json!(about)),
                "{v}"
            );
            assert!(!x["words"].to_string().contains("already"), "{v}");
            assert_eq!(e.status(id), ExitStatus::Ended);
            e.sent(&r).await;
            let cid = e.order_row(&r)["client_order_id"]
                .as_str()
                .unwrap()
                .to_string();
            let o = e.fake().id_of(&cid).unwrap();
            e.fake().fill(&o, 100.0, back).unwrap();
            e.looks(40).await;
            let new = e.open().pop().unwrap();
            assert_ne!(new.id, id);
            assert_eq!(new.prices.stop.as_deref(), Some(about));
            assert_eq!((new.qty.as_str(), e.sells()), ("100", 1));
            assert_eq!(e.told(SOLD_BY_HAND), 1, "{:?}", e.w.msgs.sent());
        }
    }
}

/// Part of the covered shares sold by hand and bought back: the row keeps the rest.
#[tokio::test]
async fn a_part_sold_by_hand_leaves_the_cover_for_good() {
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.70", ""));
    e.spy(10.5);
    e.looks(3).await;
    e.hand(sell("60"), 10.5).await;
    e.hand(buy_limit("60", "10.5"), 10.5).await;
    e.looks(3).await;
    assert_eq!(e.row(id).qty, "40");
    let said = "you sold 60 of its shares, so this covers 40 shares now.";
    assert_eq!(e.told(said), 1, "{:?}", e.w.msgs.sent());
    e.looks(60).await;
    assert_eq!((e.row(id).qty.as_str(), e.told("covers")), ("40", 1));
    e.spy(9.6);
    e.looks(3).await;
    assert_eq!(e.last().1, "40");
}

/// Shares that no stop covers are the first to go, and a sale that waits takes them in its turn.
#[tokio::test]
async fn shares_with_no_stop_are_sold_by_hand_first() {
    let mut e = Eye::new().await;
    e.fake().hold("SPY", 150.0, 10.0);
    let id = e.start("SPY", "100", 10.0, &plan("9.70", ""));
    e.spy(10.5);
    e.looks(3).await;
    let limit = |qty: &str, at: &str| {
        json!({"symbol": "SPY", "side": "sell", "order_type": "limit", "qty": qty,
            "limit_price": at})
    };
    // It waits, and has the 50 to itself: the next one is of the covered shares.
    let first = e.by_hand(limit("50", "11")).await;
    e.hand(sell("30"), 10.5).await;
    e.looks(3).await;
    assert_eq!(e.row(id).qty, "70");
    e.fake().fill(&first, 20.0, 11.0).unwrap();
    e.looks(3).await;
    e.fake().fill(&first, 30.0, 11.0).unwrap();
    e.looks(40).await;
    assert_eq!(
        (e.row(id).qty.as_str(), e.status(id)),
        ("70", ExitStatus::On)
    );
}

/// A sell that waited at Alpaca before Protect was pressed.
#[tokio::test]
async fn a_sell_working_from_before_a_stop_counts_too() {
    let mut e = Eye::new().await;
    e.fake().hold("SPY", 100.0, 10.0);
    e.spy(10.5);
    let b = json!({"symbol": "SPY", "side": "sell", "order_type": "limit", "qty": "100",
        "limit_price": "11"});
    let o = e.by_hand(b).await;
    // What filled before the stop was not under it.
    e.fake().fill(&o, 20.0, 11.0).unwrap();
    let ask = json!({"mode": "paper", "symbol": "SPY",
        "plan": {"stop": {"kind": "price", "value": "9.70"}, "target": null}});
    let (s, v) = e.w.post("/api/alpaca/exits/preview", ask).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let (s, v) =
        e.w.post("/api/alpaca/exits/start", json!({"ref": v["ref"]}))
            .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let id = e.open()[0].id;
    e.looks(3).await;
    assert_eq!(e.row(id).qty, "80");
    e.fake().fill(&o, 80.0, 11.0).unwrap();
    e.spy(9.5);
    e.hand(buy_limit("80", "9.5"), 9.5).await;
    e.looks(12).await;
    assert_eq!((e.status(id), e.sells()), (ExitStatus::Ended, 1));
}

/// The same for one whose answer was lost, which works at Alpaca all the same.
#[tokio::test]
async fn a_sell_working_unanswered_from_before_a_stop_counts_too() {
    let mut e = Eye::new().await;
    e.fake().hold("SPY", 40.0, 10.0);
    e.spy(10.5);
    let b = json!({"symbol": "SPY", "side": "sell", "order_type": "limit", "qty": "40",
        "limit_price": "11"});
    let (r, _) = e.shown(b).await;
    e.fake()
        .next_place(NextPlace::KeptButLost("cut off".into()));
    let by_id = "/v2/orders:by_client_order_id";
    e.fake().lose("GET", by_id, "no answer");
    assert_eq!(e.sent(&r).await["status"], "unclear");
    let cid = e.order_row(&r)["client_order_id"]
        .as_str()
        .unwrap()
        .to_string();
    let o = e.fake().id_of(&cid).unwrap();
    let (_, id) = e.protect("9.70").await;
    assert_eq!(e.order_row(&r)["status"], "unclear");
    e.fake().answer_again("GET", by_id);
    e.fake().fill(&o, 40.0, 11.0).unwrap();
    e.spy(9.5);
    e.hand(buy_limit("40", "9.5"), 9.5).await;
    e.looks(12).await;
    assert_eq!((e.status(id), e.sells()), (ExitStatus::Ended, 1));
}

/// A stop is not put on shares while an order for them may be on its way: that sell would be
/// under no stop.
#[tokio::test]
async fn a_stop_on_shares_held_waits_for_an_order_on_its_way() {
    let e = Eye::new().await;
    e.fake().hold("SPY", 100.0, 10.0);
    e.spy(10.0);
    let ask = json!({"mode": "paper", "symbol": "SPY",
        "plan": {"stop": {"kind": "price", "value": "9.70"}, "target": null}});
    let (s, v) = e.w.post("/api/alpaca/exits/preview", ask).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let sending = e.w.app.alpaca.hold_sends().await;
    let start =
        e.w.post("/api/alpaca/exits/start", json!({"ref": v["ref"]}));
    tokio::pin!(start);
    let early = tokio::time::timeout(Duration::from_millis(400), &mut start).await;
    assert!(early.is_err() && e.open().is_empty());
    drop(sending);
    let (s, v) = start.await;
    assert_eq!((s, e.open().len()), (StatusCode::OK, 1), "{v}");
}

/// Sold in Alpaca's own app, which this one is not told of: the account read by the next buy's
/// Preview and again by its Send are the two that agree.
#[tokio::test]
async fn shares_sold_outside_are_seen_gone_before_the_next_buy() {
    let mut e = Eye::new().await;
    let id = e.held("SPY", "40", 10.0, &plan("9.70", ""));
    e.spy(9.8);
    e.looks(3).await;
    e.fake().hold("SPY", 0.0, 10.0);
    e.spy(9.5);
    let (r, _) = e.shown(buy_limit("40", "9.5")).await;
    e.w.later(4);
    e.sent(&r).await;
    let cid = e.order_row(&r)["client_order_id"]
        .as_str()
        .unwrap()
        .to_string();
    let o = e.fake().id_of(&cid).unwrap();
    e.fake().fill(&o, 40.0, 9.5).unwrap();
    e.looks(12).await;
    assert_eq!((e.status(id), e.sells()), (ExitStatus::Ended, 0));
}

/// Fewer held than covered, and nothing here says why yet: a buy with a stop waits for the old one
/// to be over, and a plain buy waits for nothing.
#[tokio::test]
async fn a_buy_with_a_stop_waits_until_the_old_one_is_closed() {
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.70", ""));
    e.spy(9.9);
    e.looks(3).await;
    e.fake().hold("SPY", 0.0, 10.0);
    let (s, v) = e.w.preview(with_stop("100", "9.9", "pct", "2")).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert_eq!(err(&v), CLOSING);
    // Asked again at once, that is still one moment's word.
    let (_, v) = e.w.preview(with_stop("100", "9.9", "pct", "2")).await;
    assert_eq!((err(&v).as_str(), e.status(id)), (CLOSING, ExitStatus::On));
    let (_, v) = e.shown(buy_limit("100", "9.9")).await;
    let said = "Your account holds less SPY than your old stop on it covers, and that stop is not closed yet: it may take the shares bought now for its own.";
    assert!(v.to_string().contains(said), "{v}");
    e.looks(3).await;
    assert_eq!(e.status(id), ExitStatus::Ended);
    let (_, v) = e.shown(buy_limit("100", "9.9")).await;
    assert!(!v.to_string().contains("old stop"), "{v}");
    let (_, v) = e.shown(with_stop("100", "9.9", "pct", "2")).await;
    assert_eq!(v["exit"]["joins"], Value::Null, "{v}");

    // Held at its Preview and gone at its Send.
    let mut e = Eye::new().await;
    e.held("SPY", "100", 10.0, &plan("9.70", ""));
    e.spy(9.9);
    e.looks(3).await;
    let b = with_stop("100", "9.9", "price", "9.70");
    let (r, v) = e.shown(b).await;
    assert!(!v["exit"]["joins"].is_null(), "{v}");
    e.fake().hold("SPY", 0.0, 10.0);
    let (s, v) = e.w.send(&r).await;
    assert!(s.is_client_error(), "{v}");
    assert_eq!(err(&v), CLOSING.replace("held", "sent"));
    assert!(e.sold().is_empty());

    // Without a stop of its own it goes.
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.70", ""));
    e.spy(9.9);
    e.looks(3).await;
    e.fake().hold("SPY", 0.0, 10.0);
    let (r, _) = e.shown(buy_limit("100", "9.9")).await;
    assert_eq!(e.sent(&r).await["status"], "sent");
    assert_eq!(e.status(id), ExitStatus::On);
}

/// Shown as joining a stop, and its shares all sold by hand before the Send: it goes under no plan
/// it was not shown.
#[tokio::test]
async fn a_buy_shown_to_join_a_stop_since_sold_out_is_refused() {
    for wait in [0, 3] {
        let mut e = Eye::new().await;
        let id = e.held("SPY", "100", 10.0, &plan("9.70", ""));
        e.spy(9.9);
        e.looks(3).await;
        let (r, v) = e.shown(with_stop("50", "9.9", "price", "9.70")).await;
        assert_eq!(v["exit"]["joins"], json!(id), "{v}");
        e.hand(sell("100"), 9.9).await;
        e.looks(wait).await;
        let (s, v) = e.w.send(&r).await;
        assert!(s.is_client_error(), "{v}");
        assert!(err(&v).ends_with("Nothing was sent."), "{v}");
        assert_eq!((e.sold().len(), e.status(id)), (1, ExitStatus::Ended));
        assert!(e.open().is_empty());
    }
}

/// A fill of a moment ago that the positions do not show yet is no sale: the next buy joins.
#[tokio::test]
async fn a_buy_right_after_a_fill_joins_though_the_positions_are_behind() {
    let mut e = Eye::new().await;
    let (r, _) = e.shown(with_stop("100", "10", "pct", "2")).await;
    e.sent(&r).await;
    let id = e.open()[0].id;
    let cid = e.order_row(&r)["client_order_id"]
        .as_str()
        .unwrap()
        .to_string();
    let o = e.fake().id_of(&cid).unwrap();
    e.fake().fill(&o, 100.0, 10.0).unwrap();
    e.spy(10.0);
    e.looks(3).await;
    assert_eq!(e.row(id).qty, "100");
    e.fake().hold("SPY", 0.0, 10.0);
    let (_, v) = e.shown(with_stop("100", "10", "pct", "2")).await;
    assert_eq!(v["exit"]["joins"], json!(id), "{v}");
}

const LOST: &str =
    "An unanswered SELL of 40 from Dec 4 holds these shares: this stop cannot sell them.";

const CHECKING: &str = "Checking with Alpaca whether your sale of 40 arrived.";

fn all_at(at: &str) -> String {
    format!("{CHECKING} If it did not, this stop can sell them all at {at}.")
}

impl Eye {
    /// A SELL of 40 by hand that was cut off before Alpaca got it.
    async fn lost_sell(&self) -> String {
        let (r, _) = self.shown(sell("40")).await;
        let cut = NextPlace::LostBeforeKept("cut off".into());
        self.fake().next_place(cut);
        assert_eq!(self.sent(&r).await["status"], "unclear");
        r
    }

    fn lost_is(&self, r: &str) -> String {
        self.order_row(r)["status"].as_str().unwrap().to_string()
    }

    /// Alpaca has a SELL of 40 after all that never seemed to reach it.
    fn turns_up(&self, r: &str) {
        let row = self.order_row(r);
        let cid = row["client_order_id"].as_str().unwrap();
        self.outside(cid, "SPY", "sell", "40", Some("11"));
    }

    /// So many shares of the order fill, at 10.
    fn fills(&self, r: &str, qty: f64) {
        let row = self.order_row(r);
        let cid = row["client_order_id"].as_str().unwrap();
        let id = self.fake().id_of(cid).unwrap();
        self.fake().fill(&id, qty, 10.0).unwrap();
    }

    /// The stop's sale written as on its way, and the program gone before it leaves.
    fn sale_never_sent(&self, id: i64) {
        let (st, now) = (&self.w.store, store::stamp(self.now()));
        let (version, side) = (self.row(id).version, store::exits::ExitSide::Stop);
        let fired = st
            .apaper_exits()
            .exit_fire(id, version, side, "Stop 9.70 hit.", &now, |_| true);
        let store::exits::ExitMoved::Done(row) = fired.unwrap() else {
            panic!("the stop did not fire");
        };
        let order = NewAlpacaOrder {
            preview_ref: "never",
            client_order_id: "never",
            symbol: "SPY",
            side: "sell",
            order_type: "market",
            qty: Some(&row.free),
            notional: None,
            limit_price: None,
            created_at: &now,
            expires_at: &now,
            session: "regular",
        };
        let kept = st.apaper_exit_sale(id, row.version, &order, &now, |_| true);
        assert_eq!(kept.unwrap().unwrap().status, "sending");
    }

    async fn protect(&self, stop: &str) -> (Value, i64) {
        let ask = json!({"mode": self.mode(), "symbol": "SPY",
            "plan": {"stop": {"kind": "price", "value": stop}, "target": null}});
        let (s, v) = self.w.post("/api/alpaca/exits/preview", ask).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        let b = json!({"ref": v["ref"]});
        let (s, w) = self.w.post("/api/alpaca/exits/start", b).await;
        assert_eq!(s, StatusCode::OK, "{w}");
        (v, self.open()[0].id)
    }
}

fn cannot_sell(v: &Value, words: &str) {
    assert_eq!(
        (&v["watch"], &v["watch_words"], &v["words"]),
        (&json!("not_checked"), &json!("Cannot sell"), &json!(words)),
        "{v}"
    );
}

/// A SELL lost on its way last week holds a new stop's shares only until Alpaca has said twice that
/// it has no such order, and until then everything says so.
#[tokio::test]
async fn a_sell_lost_on_its_way_is_named_and_let_go_after_its_day() {
    for live in [false, true] {
        let mut e = Eye::over(live).await;
        e.fake().hold("SPY", 40.0, 10.0);
        let lost = e.lost_sell().await;
        e.fake().hold("SPY", 0.0, 10.0);
        e.go_to(at_ny(11, 10, 0, 0));
        e.spy(10.0);
        let (r, shown) = e.shown(with_stop("40", "10", "pct", "2")).await;
        e.sent(&r).await;
        let cid = e.order_row(&r)["client_order_id"]
            .as_str()
            .unwrap()
            .to_string();
        let o = e.fake().id_of(&cid).unwrap();
        e.fake().fill(&o, 40.0, 10.0).unwrap();
        e.looks(2).await;
        let id = e.open()[0].id;
        let (held, still) = (e.json(id), e.order_row(&lost)["status"].clone());
        e.looks(30).await;
        let free = e.json(id);
        e.spy(9.0);
        e.looks(3).await;
        assert_eq!(e.sells(), 2, "live {live}: {:?}", e.w.msgs.sent());
        assert_eq!(e.last().1, "40");
        assert!(shown["exit"]["words"].to_string().contains(LOST), "{shown}");
        cannot_sell(&held, &format!("{LOST} {}", all_at("10:02 am")));
        assert_eq!(e.told(LOST), 1, "{:?}", e.w.msgs.sent());
        assert_eq!(still, "unclear", "one answer is not two");
        assert_eq!(e.order_row(&lost)["status"], "not_sent");
        let said = "Alpaca has no such order, asked twice: the SELL of 40 from Dec 4 never reached it. It holds no shares now.";
        assert_eq!(e.told(said), 1, "{:?}", e.w.msgs.sent());
        assert_eq!(free["watch"], "yes", "{free}");
    }
}

const NO_SUCH: &str = "Alpaca has no such order, asked for 5 minutes: the SELL of 40 from Dec 4 never reached it. It holds no shares now.";
const BY_ID: &str = "/v2/orders:by_client_order_id";

/// On its own day it may still turn up, so it holds its shares, by name, until Alpaca has said for
/// five minutes that it has no such order.
#[tokio::test]
async fn a_sell_lost_today_holds_its_shares_for_five_minutes_and_is_named() {
    for live in [false, true] {
        let mut e = Eye::over(live).await;
        e.fake().hold("SPY", 40.0, 10.0);
        let lost = e.lost_sell().await;
        e.spy(10.0);
        let (v, id) = e.protect("9.70").await;
        assert!(v["exit"]["words"].to_string().contains(LOST), "{v}");
        e.looks(60).await;
        cannot_sell(&e.json(id), &format!("{LOST} {}", all_at("10:06 am")));
        e.spy(9.6);
        e.looks(3).await;
        let said = "NOT sold. Every SPY share is in an order that is not cancelled here: an unanswered SELL of 40 from Dec 4.";
        assert_eq!(e.told(said), 1, "{:?}", e.w.msgs.sent());
        assert_eq!((e.sells(), e.status(id)), (1, ExitStatus::On));
        // It was asked first at the first look.
        e.looks(37).await;
        assert_eq!(e.lost_is(&lost), "unclear", "not five minutes yet");
        assert_eq!(e.sells(), 1);
        e.looks(1).await;
        assert_eq!(e.lost_is(&lost), "not_sent");
        assert_eq!(e.told(NO_SUCH), 1, "{:?}", e.w.msgs.sent());
        // It tries every half minute, and an unfilled sale again at a lower price.
        for _ in 0..11 {
            if e.sells() == 1 {
                e.looks(1).await;
            }
        }
        assert_eq!((e.sells(), e.last().1.as_str()), (2, "40"));
        e.looks(10).await;
        e.never_over("SPY", 40.0);
    }
}

/// With no stop on the stock its owner sells again the same day.
#[tokio::test]
async fn a_lost_sell_can_be_sold_again_the_same_day() {
    for live in [false, true] {
        let mut e = Eye::over(live).await;
        e.fake().hold("SPY", 40.0, 10.0);
        let lost = e.lost_sell().await;
        e.looks(100).await;
        assert_eq!(e.lost_is(&lost), "unclear");
        e.looks(1).await;
        assert_eq!(e.lost_is(&lost), "not_sent");
        assert_eq!(e.told(NO_SUCH), 1, "{:?}", e.w.msgs.sent());
        let (r, _) = e.shown(sell("40")).await;
        assert_eq!(e.sent(&r).await["status"], "sent");
        assert_eq!(e.sells(), 2);
    }
}

/// A read that fails neither counts nor starts the five minutes again. What decides is a "no such
/// order" with the open orders and the shares read too.
#[tokio::test]
async fn a_read_that_fails_neither_frees_a_lost_sell_nor_starts_its_time_again() {
    for path in [BY_ID, "/v2/orders", "/v2/positions"] {
        let mut e = Eye::new().await;
        e.fake().hold("SPY", 40.0, 10.0);
        let lost = e.lost_sell().await;
        e.looks(40).await;
        e.fake().lose("GET", path, "no answer");
        e.looks(80).await;
        assert_eq!(e.lost_is(&lost), "unclear", "{path}");
        e.fake().answer_again("GET", path);
        e.looks(11).await;
        assert_eq!(e.lost_is(&lost), "not_sent", "{path}");
    }
}

/// The refusal of a second sale and the order's own line say how far the check is, and never a time
/// that is not known.
#[tokio::test]
async fn the_check_of_a_lost_sell_is_said_as_it_is() {
    let mut e = Eye::new().await;
    e.fake().hold("SPY", 100.0, 10.0);
    e.lost_sell().await;
    let said = async |e: &Eye, more: &str| {
        let (_, no) = e.w.preview_in(false, sell("100")).await;
        let want = format!("from Dec 4. {CHECKING}{more} Nothing was held.");
        assert!(err(&no).ends_with(&want), "{no}");
        let (_, v) = e.w.get("/api/alpaca/ticket").await;
        let rows = v["orders"].as_array().unwrap();
        let row = rows.iter().find(|r| r["status"] == "unclear").unwrap();
        let words = row["words"].as_str().unwrap();
        assert!(words.ends_with(&format!(" · {CHECKING}{more}")), "{row}");
    };
    let again = " If it did not, you can sell again at 10:06 am.";
    said(&e, "").await;
    e.looks(1).await;
    said(&e, again).await;
    e.fake().lose("GET", BY_ID, "no answer");
    e.looks(20).await;
    said(&e, " The last check got no answer, so it is asked again.").await;
    e.fake().answer_again("GET", BY_ID);
    e.looks(11).await;
    said(&e, again).await;
    // As many shares left the account.
    e.fake().hold("SPY", 60.0, 10.0);
    e.looks(90).await;
    said(
        &e,
        " 40 shares of SPY left the account since, so it may have sold: it holds its shares until its day is over.",
    )
    .await;
    // The keys reach another account.
    let mut e = Eye::new().await;
    let id = e.held("SPY", "40", 10.0, &plan("9.00", ""));
    e.lost_sell().await;
    e.looks(1).await;
    e.fake().set_number("PA999");
    e.looks(20).await;
    let words = e.json(id)["words"].to_string();
    assert!(!words.contains("If it did not"), "{words}");
}

/// The open orders have it, whatever is said of its id.
#[tokio::test]
async fn a_lost_sell_among_the_open_orders_is_not_let_go() {
    let mut e = Eye::new().await;
    e.fake().hold("SPY", 40.0, 10.0);
    let lost = e.lost_sell().await;
    e.looks(40).await;
    let cid = e.order_row(&lost)["client_order_id"]
        .as_str()
        .unwrap()
        .to_string();
    e.outside(&cid, "SPY", "sell", "40", Some("11"));
    e.fake().hide(&cid);
    e.looks(70).await;
    assert_eq!(e.lost_is(&lost), "sent");
    assert_eq!(e.told("never reached it"), 0);
}

/// As many shares gone from the account: it may have sold, whatever Alpaca says of its id. They
/// stay held until its day is over.
#[tokio::test]
async fn a_lost_sell_whose_shares_are_gone_is_not_let_go_on_its_day() {
    let mut e = Eye::new().await;
    e.fake().hold("SPY", 100.0, 10.0);
    let lost = e.lost_sell().await;
    e.fake().hold("SPY", 60.0, 10.0);
    e.looks(130).await;
    assert_eq!(e.lost_is(&lost), "unclear");
    // A buy since hides nothing.
    let (r, _) = e.shown(buy_limit("40", "10")).await;
    e.sent(&r).await;
    e.fills(&r, 40.0);
    e.looks(20).await;
    assert_eq!(e.lost_is(&lost), "unclear");
    e.go_to(at_ny(4, 20, 30, 0));
    e.looks(30).await;
    assert_eq!(e.lost_is(&lost), "not_sent");
    let said =
        "It holds no shares now. Yet 40 shares of SPY left the account since: look at Alpaca.";
    assert_eq!(e.told(said), 1, "{:?}", e.w.msgs.sent());
    let kept = e.order_row(&lost)["answer"].to_string();
    assert!(kept.contains("Yet 40 shares of SPY left"), "{kept}");
    assert!(!kept.contains("Nothing was sold"), "{kept}");
}

/// After its day it is let go though its shares cannot be counted, and nothing is claimed of them.
#[tokio::test]
async fn a_lost_sell_let_go_with_its_shares_not_counted_says_so() {
    for what in ["positions", "another order", "nothing kept"] {
        let mut e = Eye::new().await;
        e.fake().hold("SPY", 100.0, 10.0);
        let lost = e.lost_sell().await;
        e.fake().hold("SPY", 60.0, 10.0);
        let (r, _) = e.shown(buy_limit("40", "10")).await;
        e.sent(&r).await;
        e.go_to(at_ny(4, 20, 30, 0));
        match what {
            "positions" => e.fake().lose("GET", "/v2/positions", "no answer"),
            "another order" => {
                let cid = e.order_row(&r)["client_order_id"].clone();
                let alone = format!("{BY_ID}?client_order_id={}", cid.as_str().unwrap());
                e.fake().lose("GET", &alone, "no answer");
            }
            _ => {
                let cid = e.order_row(&lost)["client_order_id"].clone();
                let key = format!("alpaca_sell_before.{}", cid.as_str().unwrap());
                e.w.store.set_mark(&key, None).unwrap();
            }
        }
        e.looks(30).await;
        assert_eq!(e.lost_is(&lost), "not_sent", "{what}");
        let yet = "Yet it is not known whether its shares left the account: look at Alpaca.";
        assert_eq!(e.told(yet), 1, "{what}: {:?}", e.w.msgs.sent());
        let kept = e.order_row(&lost)["answer"].to_string();
        assert!(kept.contains(yet), "{what}: {kept}");
        assert!(!kept.contains("Nothing was sold"), "{what}: {kept}");
    }
}

/// The rest sold by hand meanwhile is no sign of the lost one, though the order was working before
/// it and no ticket was open to read it.
#[tokio::test]
async fn what_other_orders_sold_since_does_not_hold_a_lost_sell_back() {
    let mut e = Eye::new().await;
    e.fake().hold("SPY", 100.0, 10.0);
    let (r, _) = e.shown(sell("60")).await;
    e.sent(&r).await;
    let lost = e.lost_sell().await;
    e.looks(10).await;
    e.fills(&r, 60.0);
    e.looks(95).await;
    assert_eq!(e.lost_is(&lost), "not_sent");
    assert_eq!(e.told(NO_SUCH), 1, "{:?}", e.w.msgs.sent());
}

/// With every other read failing it is let go by the answers alone: after five minutes from the
/// first "no such order", at a read that is answered.
#[tokio::test]
async fn a_lost_sell_is_let_go_by_the_answers_alone_with_half_the_reads_failing() {
    for first_fails in [0, 1] {
        let mut e = Eye::new().await;
        e.fake().hold("SPY", 40.0, 10.0);
        let lost = e.lost_sell().await;
        // One ask each thirty seconds.
        for ask in 0..11 + first_fails {
            assert_eq!(e.lost_is(&lost), "unclear", "ask {ask}, {first_fails}");
            match (ask + first_fails) % 2 {
                0 => e.fake().answer_again("GET", BY_ID),
                _ => e.fake().lose("GET", BY_ID, "no answer"),
            }
            e.looks(10).await;
        }
        assert_eq!(e.lost_is(&lost), "not_sent", "{first_fails}");
        assert_eq!(e.told(NO_SUCH), 1, "{:?}", e.w.msgs.sent());
    }
}

/// It turns up within the five minutes, with its stop hit meanwhile: its shares were held all
/// along, so nothing else went out for them.
#[tokio::test]
async fn a_lost_sell_that_turns_up_in_the_fourth_minute_is_never_sold_twice() {
    for sold in [true, false] {
        let mut e = Eye::new().await;
        let id = e.held("SPY", "40", 10.0, &plan("9.70", ""));
        e.spy(10.0);
        let lost = e.lost_sell().await;
        e.looks(10).await;
        for _ in 0..7 {
            e.spy(9.6);
            e.looks(10).await;
        }
        let words = e.json(id)["words"].to_string();
        assert!(words.contains(CHECKING), "{words}");
        assert_eq!((e.sells(), e.lost_is(&lost).as_str()), (1, "unclear"));
        e.turns_up(&lost);
        if sold {
            e.fills(&lost, 40.0);
        }
        for _ in 0..40 {
            e.spy(9.6);
            e.look().await;
            e.never_over("SPY", if sold { 0.0 } else { 40.0 });
        }
        assert_eq!(e.lost_is(&lost), "sent");
        assert_eq!(e.told("never reached it"), 0, "{:?}", e.w.msgs.sent());
        if sold {
            assert_eq!(e.sells(), 1, "{:?}", e.w.msgs.sent());
            assert!(!e.status(id).open(), "{:?}", e.row(id));
        }
    }
}

/// The stop is hit while the lost SELL is checked: it says so, sells once the shares are free, and
/// when the lost one turns up after all both sales are named.
#[tokio::test]
async fn a_stop_hit_during_the_check_sells_once_the_shares_are_free() {
    let mut e = Eye::new().await;
    e.held("SPY", "40", 10.0, &plan("9.70", ""));
    e.spy(10.0);
    let lost = e.lost_sell().await;
    e.looks(10).await;
    for _ in 0..9 {
        e.spy(9.6);
        e.looks(10).await;
        assert_eq!(e.sells(), 1, "{:?}", e.w.msgs.sent());
    }
    for _ in 0..6 {
        e.spy(9.6);
        e.look().await;
    }
    assert_eq!(e.lost_is(&lost), "not_sent");
    assert_eq!((e.sells(), e.last().1.as_str()), (2, "40"));
    e.turns_up(&lost);
    e.looks(25).await;
    assert_eq!(e.lost_is(&lost), "sent");
    let both = "Another SELL of SPY went out since: look at both.";
    assert_eq!(e.told(both), 1, "{:?}", e.w.msgs.sent());
}

/// A part of it gone from the account: the rest can be sold again, and no word says that nothing
/// was sold.
#[tokio::test]
async fn a_lost_sell_with_a_part_of_its_shares_gone_is_let_go_and_says_so() {
    let mut e = Eye::new().await;
    e.fake().hold("SPY", 40.0, 10.0);
    let lost = e.lost_sell().await;
    e.fake().hold("SPY", 30.0, 10.0);
    e.looks(101).await;
    assert_eq!(e.lost_is(&lost), "not_sent");
    let yet = "Yet 10 shares of SPY left the account since: look at Alpaca.";
    assert_eq!(
        e.told(&format!("{NO_SUCH} {yet}")),
        1,
        "{:?}",
        e.w.msgs.sent()
    );
    let kept = e.order_row(&lost)["answer"].to_string();
    assert!(kept.contains(yet), "{kept}");
    assert!(!kept.contains("Nothing was sold"), "{kept}");
    let (_, no) = e.w.preview_in(false, sell("40")).await;
    assert!(err(&no).contains("30"), "{no}");
    e.shown(sell("30")).await;
}

/// The lost one sold, and a buy since filled as many: while that buy does not read, the shares
/// held look as if nothing had left.
#[tokio::test]
async fn a_lost_sell_is_kept_while_what_another_order_filled_does_not_read() {
    let mut e = Eye::new().await;
    e.fake().hold("SPY", 40.0, 10.0);
    let lost = e.lost_sell().await;
    let (r, _) = e.shown(buy_limit("40", "10")).await;
    e.sent(&r).await;
    e.fills(&r, 40.0);
    e.fake().hold("SPY", 40.0, 10.0);
    let cid = e.order_row(&r)["client_order_id"].clone();
    let alone = format!("{BY_ID}?client_order_id={}", cid.as_str().unwrap());
    e.fake().lose("GET", &alone, "no answer");
    e.looks(130).await;
    assert_eq!(e.lost_is(&lost), "unclear", "{:?}", e.w.msgs.sent());
    e.fake().answer_again("GET", &alone);
    e.looks(20).await;
    assert_eq!(e.lost_is(&lost), "unclear");
    let (_, no) = e.w.preview_in(false, sell("40")).await;
    assert!(
        err(&no).contains("40 shares of SPY left the account since"),
        "{no}"
    );
}

/// The program ends in the middle of a Send whose sale went through: what was held before it is
/// known all the same.
#[tokio::test]
async fn a_sell_the_program_ended_in_the_middle_of_is_kept_once_its_shares_are_gone() {
    let mut e = Eye::new().await;
    e.fake().hold("SPY", 40.0, 10.0);
    let (r, _) = e.shown(sell("40")).await;
    let cut = NextPlace::LostBeforeKept("cut off".into());
    e.fake().next_place(cut);
    let long = Duration::from_secs(600);
    e.w.app.alpaca.use_read_back_after(long);
    let half = tokio::time::timeout(Duration::from_secs(2), e.sent(&r)).await;
    assert!(half.is_err(), "it was answered");
    assert_eq!((e.sells(), e.lost_is(&r).as_str()), (1, "sending"));
    e.restart();
    web::alpaca_ticket::recover(&e.w.app).await;
    assert_eq!(e.lost_is(&r), "unclear");
    e.fake().hold("SPY", 0.0, 10.0);
    e.looks(130).await;
    assert_eq!(e.lost_is(&r), "unclear", "{:?}", e.w.msgs.sent());
}

/// A restart in between begins the five minutes again.
#[tokio::test]
async fn a_restart_asks_for_a_lost_sell_for_five_minutes_again() {
    let mut e = Eye::new().await;
    e.fake().hold("SPY", 40.0, 10.0);
    let lost = e.lost_sell().await;
    e.looks(60).await;
    e.restart();
    e.looks(100).await;
    assert_eq!(e.lost_is(&lost), "unclear");
    e.looks(1).await;
    assert_eq!(e.lost_is(&lost), "not_sent");
}

/// The stop's own sale lost on its way: once it is let go its owner puts the stop back on the same
/// day, and it sells.
#[tokio::test]
async fn the_stop_s_own_lost_sale_is_let_go_on_its_day() {
    let mut e = Eye::new().await;
    let id = e.held("SPY", "40", 10.0, &plan("9.70", ""));
    let cut = NextPlace::LostBeforeKept("cut off".into());
    e.fake().next_place(cut);
    e.spy(9.6);
    e.looks(110).await;
    assert_eq!((e.sells(), e.status(id)), (1, ExitStatus::NeedsYou));
    let words = e.json(id)["words"].as_str().unwrap().to_string();
    assert!(
        words.starts_with(NO_SUCH)
            && words.ends_with("Press Resume to have your stop watched again."),
        "{words}"
    );
    web::exits::resume(&house(&e.w.app), id, e.row(id).version).unwrap();
    e.looks(3).await;
    assert_eq!((e.sells(), e.last().1.as_str()), (2, "40"));
}

const AFTER_ALL: &str = "Alpaca has the SELL of 40 from Dec 4 after all";

/// Let go, then there after all with ten of its forty sold: the other thirty are held again.
#[tokio::test]
async fn a_sell_let_go_that_turns_up_partly_filled_holds_what_is_left() {
    let mut e = Eye::new().await;
    e.fake().hold("SPY", 40.0, 10.0);
    let lost = e.lost_sell().await;
    e.looks(101).await;
    assert_eq!(e.lost_is(&lost), "not_sent");
    e.turns_up(&lost);
    e.fills(&lost, 10.0);
    e.looks(21).await;
    assert_eq!(e.lost_is(&lost), "sent");
    let said = format!("{AFTER_ALL}: it sold 10 shares at 10.00 so far and is still working.");
    assert_eq!(e.told(&said), 1, "{:?}", e.w.msgs.sent());
    let (s, no) = e.w.preview_in(false, sell("1")).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{no}");
    assert!(err(&no).contains("30 held, 30 working to sell"), "{no}");
}

/// Let go on its own day, and Alpaca has it after all: it is put back as what it is, holds its
/// shares again, and its owner is told at once.
#[tokio::test]
async fn a_sell_let_go_that_turns_up_is_put_back_and_told() {
    for (live, restart) in [(false, false), (false, true), (true, false)] {
        let mut e = Eye::over(live).await;
        e.fake().hold("SPY", 40.0, 10.0);
        let lost = e.lost_sell().await;
        e.looks(101).await;
        assert_eq!(e.lost_is(&lost), "not_sent");
        if restart {
            e.restart();
        }
        e.looks(25).await;
        assert_eq!(
            (e.lost_is(&lost).as_str(), e.told(AFTER_ALL)),
            ("not_sent", 0)
        );
        e.turns_up(&lost);
        e.looks(21).await;
        assert_eq!(e.lost_is(&lost), "sent");
        let said = format!("{AFTER_ALL}: it is working now and holds its shares again.");
        assert_eq!(e.told(&said), 1, "{:?}", e.w.msgs.sent());
        let (s, no) = e.w.preview_in(live, sell("1")).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{no}");
        assert!(err(&no).contains("40 held, 40 working to sell"), "{no}");
        e.looks(60).await;
        assert_eq!(e.told(AFTER_ALL), 1);
    }
}

/// Turned up as sold, with another sale gone since: both are said.
#[tokio::test]
async fn a_sell_let_go_that_turns_up_sold_names_the_sale_after_it() {
    let mut e = Eye::new().await;
    e.fake().hold("SPY", 100.0, 10.0);
    let lost = e.lost_sell().await;
    e.looks(101).await;
    let (r, _) = e.shown(sell("40")).await;
    e.sent(&r).await;
    e.turns_up(&lost);
    e.fills(&lost, 40.0);
    e.looks(21).await;
    let said = format!(
        "{AFTER_ALL}: it sold 40 shares at 10.00. Another SELL of SPY went out since: look at both."
    );
    assert_eq!(e.told(&said), 1, "{:?}", e.w.msgs.sent());
    let row = e.order_row(&lost);
    assert_eq!(
        (&row["status"], &row["filled_qty"]),
        (&json!("sent"), &json!("40"))
    );
}

/// Its fills come off the stop on the stock once, whether the order or the shares are read first.
#[tokio::test]
async fn a_sell_that_turns_up_sold_comes_off_its_stop() {
    for wait in [0, 7, 14, 19] {
        let mut e = Eye::new().await;
        let id = e.held("SPY", "100", 10.0, &plan("9.00", ""));
        e.spy(10.0);
        let lost = e.lost_sell().await;
        e.looks(101 + wait).await;
        assert_eq!(
            (e.lost_is(&lost).as_str(), e.row(id).qty.as_str()),
            ("not_sent", "100")
        );
        e.turns_up(&lost);
        e.fills(&lost, 40.0);
        e.looks(45).await;
        assert_eq!(e.lost_is(&lost), "sent");
        assert_eq!(
            (e.status(id), e.row(id).qty.as_str()),
            (ExitStatus::On, "60"),
            "{wait}"
        );
    }
    // The stop's own.
    let mut e = Eye::new().await;
    let id = e.held("SPY", "40", 10.0, &plan("9.70", ""));
    e.fake()
        .next_place(NextPlace::LostBeforeKept("cut off".into()));
    e.spy(9.6);
    e.looks(110).await;
    web::exits::resume(&house(&e.w.app), id, e.row(id).version).unwrap();
    e.spy(10.0);
    let cid = e.row(id).sales[0].client_order_id.clone();
    let o = e.outside(&cid, "SPY", "sell", "40", None);
    e.fake().fill(&o, 40.0, 9.6).unwrap();
    e.looks(25).await;
    assert_eq!((e.sells(), e.row(id).qty.as_str()), (1, "0"));
    assert!(!e.status(id).open(), "{:?}", e.row(id));
}

/// Once its day is over nothing asks for it any more.
#[tokio::test]
async fn a_sell_let_go_is_asked_for_until_its_day_is_over() {
    let mut e = Eye::new().await;
    e.fake().hold("SPY", 40.0, 10.0);
    e.lost_sell().await;
    e.looks(101).await;
    let asked = e.w.sent("GET", "by_client_order_id");
    e.looks(60).await;
    let more = e.w.sent("GET", "by_client_order_id") - asked;
    assert!((2..=4).contains(&more), "{more}");
    e.go_to(at_ny(4, 20, 5, 0));
    let asked = e.w.sent("GET", "by_client_order_id");
    e.looks(60).await;
    e.restart();
    e.looks(60).await;
    assert_eq!(e.w.sent("GET", "by_client_order_id"), asked);
}

/// More held than the lost one asked for: the stop sells the rest, and says how much.
#[tokio::test]
async fn a_lost_sell_of_a_part_leaves_the_rest_to_the_stop() {
    let mut e = Eye::new().await;
    e.fake().hold("SPY", 100.0, 10.0);
    e.lost_sell().await;
    e.spy(10.0);
    let (v, id) = e.protect("9.70").await;
    let said = "An unanswered SELL of 40 from Dec 4 holds some of these shares: this stop can sell only 60.";
    assert!(v["exit"]["words"].to_string().contains(said), "{v}");
    e.looks(2).await;
    let v = e.json(id);
    let words = format!("{said} {}", all_at("10:06 am"));
    assert_eq!((&v["watch"], &v["words"]), (&json!("yes"), &json!(words)));
    e.spy(9.6);
    e.looks(2).await;
    assert_eq!((e.last().1.as_str(), e.sells()), ("60", 2));
    let left = "40 shares not sold: an unanswered SELL of 40 from Dec 4 holds them.";
    assert_eq!(e.told(left), 1, "{:?}", e.w.msgs.sent());
}

/// With no stop on the stock it is let go the same way. Until then the sales it is in the way of
/// say its name.
#[tokio::test]
async fn a_lost_sell_is_let_go_after_its_day_with_no_stop_on_the_stock() {
    for live in [false, true] {
        let mut e = Eye::over(live).await;
        e.fake().hold("SPY", 100.0, 10.0);
        let named = "SPY shares still wait on an unanswered SELL of 40 from Dec 4.";
        let lost = e.lost_sell().await;
        // On its own day it may still be working.
        e.looks(60).await;
        assert_eq!(e.order_row(&lost)["status"], "unclear");
        let (s, no) = e.w.preview_in(live, sell("61")).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{no}");
        assert!(err(&no).contains("100 held, 40 working to sell"), "{no}");
        assert!(err(&no).contains(named), "{no}");
        let (other, _) = e.shown(sell("60")).await;
        e.fake().hold("SPY", 90.0, 10.0);
        let (s, no) = e.w.send_in(live, &other).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{no}");
        assert!(err(&no).contains(named), "{no}");
        assert_eq!(e.sells(), 1);

        e.go_to(at_ny(7, 10, 0, 0));
        e.looks(2).await;
        assert_eq!(
            e.order_row(&lost)["status"],
            "unclear",
            "one answer is not two"
        );
        e.looks(30).await;
        assert_eq!(e.order_row(&lost)["status"], "not_sent");
        let said = "Alpaca has no such order, asked twice: the SELL of 40 from Dec 4 never reached it. It holds no shares now.";
        assert_eq!(e.told(said), 1, "{:?}", e.w.msgs.sent());
        let asked = e.w.sent("GET", "by_client_order_id");
        e.looks(60).await;
        assert_eq!(e.w.sent("GET", "by_client_order_id"), asked);
        let (r, _) = e.shown(sell("90")).await;
        assert_eq!(e.sent(&r).await["status"], "sent");
        assert_eq!(e.sells(), 2);
    }
}

/// The stop's own sale lost on its way, or never sent because the program stopped: once its day is
/// over and Alpaca has none, the row can be resumed, and a stop put on again sells.
#[tokio::test]
async fn the_stop_s_own_lost_sale_is_let_go_after_its_day() {
    for (off, stopped) in [(false, false), (true, false), (false, true)] {
        let mut e = Eye::new().await;
        let mut id = e.held("SPY", "40", 10.0, &plan("9.70", ""));
        if stopped {
            // Written as on its way, and the program is gone before the order leaves.
            e.sale_never_sent(id);
            e.restart();
            web::alpaca_ticket::recover(&e.w.app).await;
        } else {
            let cut = NextPlace::LostBeforeKept("cut off".into());
            e.fake().next_place(cut);
        }
        e.spy(9.6);
        e.looks(60).await;
        let sent = e.sells();
        assert_eq!(e.status(id), ExitStatus::NeedsYou);
        let resume = |e: &Eye, id| web::exits::resume(&house(&e.w.app), id, e.row(id).version);
        let no = resume(&e, id).unwrap_err();
        let mut shown = Value::Null;
        if off {
            let b = json!({"id": id, "version": e.row(id).version, "which": "both"});
            let (s, v) = e.w.post("/api/alpaca/exits/remove", b).await;
            assert_eq!(s, StatusCode::OK, "{v}");
            (shown, id) = e.protect("9.50").await;
        }
        e.go_to(at_ny(7, 10, 0, 0));
        e.spy(9.6);
        e.looks(30).await;
        if !off {
            assert_eq!(e.status(id), ExitStatus::NeedsYou, "its owner decides");
            resume(&e, id).unwrap();
        }
        e.spy(9.4);
        e.looks(3).await;
        assert_eq!(e.sells(), sent + 1, "{:?}", e.w.msgs.sent());
        assert_eq!(e.last().1, "40");
        assert_eq!(e.told("never reached it"), 1, "{:?}", e.w.msgs.sent());
        assert_eq!(
            no,
            "Alpaca has not said how its last sale ended: an unanswered SELL of 40 from Dec 4. Checking with Alpaca whether your sale of 40 arrived. If it did not, you can press Resume at 10:06 am."
        );
        assert!(
            !off || shown["exit"]["words"].to_string().contains(LOST),
            "{shown}"
        );
    }
}

/// Only a plain "no such order" from the account the SELL was for lets it go.
#[tokio::test]
async fn a_lost_sell_is_kept_while_alpaca_does_not_say_it_has_none() {
    // The read fails.
    let mut e = Eye::new().await;
    e.held("SPY", "40", 10.0, &plan("9.00", ""));
    let lost = e.lost_sell().await;
    e.go_to(at_ny(7, 10, 0, 0));
    e.spy(10.0);
    let by_id = "/v2/orders:by_client_order_id";
    e.fake().lose("GET", by_id, "no answer");
    e.looks(60).await;
    assert_eq!(e.order_row(&lost)["status"], "unclear");
    e.fake().answer_again("GET", by_id);
    e.looks(40).await;
    assert_eq!(e.order_row(&lost)["status"], "not_sent");
    // The keys reach another account.
    let mut e = Eye::new().await;
    e.held("SPY", "40", 10.0, &plan("9.00", ""));
    let lost = e.lost_sell().await;
    e.go_to(at_ny(7, 10, 0, 0));
    e.fake().set_number("PA999");
    e.looks(60).await;
    assert_eq!(e.order_row(&lost)["status"], "unclear");
    // It got there after all: it is what Alpaca says it is.
    let mut e = Eye::new().await;
    e.held("SPY", "40", 10.0, &plan("9.00", ""));
    let (r, _) = e.shown(sell("40")).await;
    let cut = NextPlace::KeptButLost("cut off".into());
    e.fake().next_place(cut);
    e.sent(&r).await;
    e.go_to(at_ny(7, 10, 0, 0));
    e.spy(10.0);
    e.looks(40).await;
    assert_eq!(e.order_row(&r)["status"], "sent");
    // With no stop on the stock it is asked for all the same.
    let mut e = Eye::new().await;
    e.fake().hold("SPY", 40.0, 10.0);
    let lost = e.lost_sell().await;
    e.go_to(at_ny(7, 10, 0, 0));
    e.looks(60).await;
    assert_eq!(e.order_row(&lost)["status"], "not_sent");
}

/// A row that needed its owner over a week-end in which the stock split, put back on right after a
/// read of the account: that read did not look for a split while the row was off.
#[tokio::test]
async fn a_stop_resumed_after_a_split_does_not_sell_by_the_old_price() {
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.70", "10.60"));
    e.spy(9.9);
    e.looks(2).await;
    for why in ["no first", "no second"] {
        e.fake().next_place(NextPlace::Refuse(403, why.into()));
    }
    e.spy(9.6);
    e.looks(8).await;
    assert_eq!(e.status(id), ExitStatus::NeedsYou);
    let sent = e.sold().len();
    e.go_to(at_ny(7, 10, 0, 0));
    e.fake().hold("SPY", 200.0, 5.0);
    e.spy(4.9);
    e.looks(2).await;
    let reads = |e: &Eye| {
        let sent = e.fake().sent.lock().unwrap();
        sent.iter()
            .filter(|s| s.url.contains("/v2/positions"))
            .count()
    };
    let before = reads(&e);
    while reads(&e) == before {
        e.look().await;
    }
    web::exits::resume(&house(&e.w.app), id, e.row(id).version).unwrap();
    e.looks(4).await;
    assert_eq!(
        e.sold().len(),
        sent,
        "sold by a price from before the split"
    );
    assert_eq!(e.status(id), ExitStatus::NeedsYou);
    assert_eq!(e.told("It looks split: 100 shares"), 1);
}

/// With no split, a stop put back on that is hit sells as it did.
#[tokio::test]
async fn a_stop_resumed_with_no_split_sells_when_it_is_hit() {
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.70", ""));
    e.spy(9.9);
    e.looks(2).await;
    for why in ["no first", "no second"] {
        e.fake().next_place(NextPlace::Refuse(403, why.into()));
    }
    e.spy(9.6);
    e.looks(8).await;
    assert_eq!(e.status(id), ExitStatus::NeedsYou);
    let sent = e.sold().len();
    web::exits::resume(&house(&e.w.app), id, e.row(id).version).unwrap();
    e.looks(3).await;
    assert_eq!(e.sold().len(), sent + 1, "{:?}", e.w.msgs.sent());
    assert_eq!(e.last().1, "100");
}

/// A stock that trades again is still on the halt list, with no end, until Nasdaq fills it in.
#[tokio::test]
async fn one_halt_is_told_once_however_often_the_list_comes() {
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.70", ""));
    e.go_to(at_ny(4, 10, 5, 0));
    e.halts_from("10:01:00", &[("SPY", "")]);
    e.spy(9.9);
    e.look().await;
    assert_eq!(e.json(id)["watch"], "halted");
    for minute in 6..10 {
        // One trade in each minute, after the list was made.
        let t = e.now().timestamp_millis() + 1000;
        e.price(Source::Sip, "SPY", iso_row(9.9, 9.91, 9.9, t));
        e.looks(2).await;
        assert_eq!(e.json(id)["watch"], "yes");
        e.go_to(at_ny(4, 10, minute, 0));
        e.halts_from("10:01:00", &[("SPY", "")]);
        e.looks(2).await;
        assert_eq!(e.json(id)["watch"], "halted");
    }
    assert_eq!(e.told("is halted"), 1, "{:?}", e.w.msgs.sent());
    // Another halt is told.
    e.go_to(at_ny(4, 10, 20, 0));
    e.halts_from("10:19:00", &[("SPY", "")]);
    e.looks(2).await;
    assert_eq!(e.told("is halted"), 2, "{:?}", e.w.msgs.sent());
}
