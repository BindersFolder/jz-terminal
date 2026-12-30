//! What a pretend trade comes to: when its stop counts, which day its result is of, and what the
//! page says of it.

use super::*;

/// A quote of now beside a trade made at `at`, and never again.
fn beside(bid: f64, ask: f64, last: f64, at: i64) -> Raw {
    Arc::new(move |now| {
        json!({
            "latestQuote": {"bp": bid, "ap": ask, "t": iso(now)},
            "latestTrade": {"p": last, "t": iso(at)},
        })
    })
}

impl Bots {
    /// 80 QMVR bought at $5.03 with its stop at $4.80.
    async fn with_80() -> (Self, i64) {
        let mut b = Bots::new().await;
        let id = b.buys("QMVR", "5.00", "4.80", None).await;
        b.at("QMVR", 4.95).await;
        b.at("QMVR", 5.02).await;
        (b, id)
    }

    fn sip(&self, raw: Raw) {
        self.e.price(Source::Sip, "QMVR", raw);
    }

    fn ms(&self) -> i64 {
        self.e.now().timestamp_millis()
    }

    async fn trade(&self, id: i64) -> Value {
        self.one(id).await["signals"][0]["trade"].clone()
    }

    async fn result(&self) -> String {
        let v = self.page().await;
        v["today"]["result"].as_str().unwrap().into()
    }

    /// 100 QMVR bought at $5.03 whose rule is over at 10:10 and whose stop at $4.20 is kept.
    async fn kept(day: u32) -> (Self, i64) {
        let mut b = Bots::new().await;
        b.e.go_to(at_ny(day, 10, 0, 0));
        let rule = json!({"kind": "rule", "rule": {
            "watch": {"stock": "QMVR", "when": {"over": "5.00"}},
            "do": {"act": "buy", "stop": {"price": "4.20"}}, "until": [{"clock": "10:10"}],
            "then": "keep_stop", "size": {"shares": 100}}});
        let words = "Buy 100 QMVR over $5.00, stop $4.20, until 10:10, then keep the stop";
        let id = b.start(&b.given(words, &rule.to_string()).await).await;
        b.at("QMVR", 4.95).await;
        b.at("QMVR", 5.02).await;
        b.e.go_to(at_ny(day, 10, 10, 0));
        b.look().await;
        (b, id)
    }
}

/// Monday's prices: Friday closed at $4.60.
fn monday(bid: f64) -> Raw {
    Arc::new(move |now| {
        json!({
            "latestQuote": {"bp": bid, "ap": bid + 0.01, "t": iso(now)},
            "dailyBar": {"t": "2026-12-07T05:00:00Z", "c": bid},
            "prevDailyBar": {"t": "2026-12-04T05:00:00Z", "c": 4.6}
        })
    })
}

#[tokio::test]
async fn one_trade_seen_in_two_looks_is_no_stop() {
    let (mut b, id) = Bots::with_80().await;
    b.sip(beside(4.6, 5.1, 4.78, b.ms()));
    b.look().await;
    b.look().await;
    b.look().await;
    assert_eq!(b.trade(id).await["state"], "open");
    b.sip(beside(4.6, 5.1, 4.77, b.ms()));
    b.look().await;
    assert_eq!(b.trade(id).await["out_price"], "4.60");
}

#[tokio::test]
async fn an_ask_at_the_stop_is_a_stop_without_a_trade() {
    let (mut b, id) = Bots::with_80().await;
    b.sip(quoted(4.4, 4.78, 0));
    b.look().await;
    assert_eq!(b.trade(id).await["state"], "open");
    b.look().await;
    assert_eq!(b.trade(id).await["out_price"], "4.40");
}

#[tokio::test]
async fn a_stop_reached_without_a_bid_says_so_and_goes_out_at_the_next() {
    let (mut b, id) = Bots::with_80().await;
    // Trades under the stop, and nobody bids.
    b.sip(Arc::new(
        |now| json!({"latestTrade": {"p": 4.7, "t": iso(now)}}),
    ));
    b.look().await;
    b.look().await;
    let t = b.trade(id).await;
    let words = t["words"].as_str().unwrap();
    assert!(words.contains("no price to go out at"), "{words}");
    assert_eq!(t["state"], "open");
    b.sip(stock(4.85, 4.0));
    b.look().await;
    assert_eq!(b.trade(id).await["out_price"], "4.85");
}

#[tokio::test]
async fn a_buy_long_after_its_time_says_how_late_and_how_far_the_ask_was() {
    let mut b = Bots::new().await;
    let rule = json!({"kind": "rule", "rule": {"watch": {"stock": "PLMF", "when": {"clock": "10:05"}},
        "do": {"act": "buy", "stop": {"percent": "4"}}}});
    let words = "Buy PLMF at 10:05, stop 4%";
    let id = b.start(&b.given(words, &rule.to_string()).await).await;
    b.e.go_to(at_ny(4, 10, 4, 57));
    b.look().await;
    assert!(b.now_words(id).await.starts_with("Went off, waits"));
    b.e.go_to(at_ny(4, 12, 39, 0));
    let at = b.ms() + 3_000;
    b.e.price(Source::Sip, "PLMF", beside(4.99, 5.0, 3.82, at));
    b.look().await;
    let did = b.did(id).await;
    assert_eq!(did[0].0, "bought", "{did:?}");
    assert!(did[0].1.contains("2 h 34 min late"), "{did:?}");
    assert!(did[0].1.contains("31% over the last trade"), "{did:?}");
}

#[tokio::test]
async fn an_end_that_is_reached_ends_a_bot_that_may_buy_again() {
    for (until, words, there) in [
        (json!([{"over": "5.60"}]), "until 5.60", 5.61),
        (json!([{"won": "40"}]), "until it made $40", 5.55),
    ] {
        let mut b = Bots::new().await;
        let rule = json!({"kind": "rule", "rule": {"watch": {"stock": "QMVR", "when": {"over": "5.00"}},
            "do": {"act": "buy", "stop": {"price": "4.80"}, "times": 2}, "until": until}});
        let words = format!("Buy QMVR over $5.00, up to 2 times, stop $4.80, {words}");
        let id = b.start(&b.given(&words, &rule.to_string()).await).await;
        b.at("QMVR", 4.95).await;
        b.at("QMVR", 5.02).await;
        b.at("QMVR", there).await;
        assert_eq!(b.trade(id).await["state"], "over");
        b.at("QMVR", 4.95).await;
        b.at("QMVR", 5.02).await;
        assert_eq!(b.did(id).await.len(), 1, "{words}");
        assert_eq!(b.state(id).await, "ended", "{words}");
    }
    // Its stop ends only the trade.
    let mut b = Bots::new().await;
    let rule = json!({"kind": "rule", "rule": {"watch": {"stock": "QMVR", "when": {"over": "5.00"}},
        "do": {"act": "buy", "stop": {"price": "4.80"}, "times": 2}}});
    let words = "Buy QMVR over $5.00, up to 2 times, stop $4.80";
    let id = b.start(&b.given(words, &rule.to_string()).await).await;
    for p in [4.95, 5.02, 4.79, 4.95, 5.02] {
        b.at("QMVR", p).await;
    }
    assert_eq!(b.did(id).await.len(), 2);
}

#[tokio::test]
async fn a_kept_trade_counts_from_where_the_bots_day_turned() {
    let (mut b, _) = Bots::kept(4).await;
    // $4.60 at the close, $4.40 at the end of the evening.
    b.e.go_to(at_ny(4, 19, 59, 50));
    b.sip(quoted(4.4, 4.41, 0));
    b.look().await;
    b.e.go_to(at_ny(7, 10, 0, 0));
    b.sip(monday(4.5));
    b.look().await;
    assert_eq!(b.result().await, "10.00");
}

#[tokio::test]
async fn a_restart_keeps_the_result_of_a_kept_trade_that_is_over() {
    let (mut b, id) = Bots::kept(4).await;
    b.at("QMVR", 4.60).await;
    b.e.go_to(at_ny(7, 10, 0, 0));
    b.sip(monday(4.5));
    b.look().await;
    b.sip(monday(4.19));
    b.look().await;
    b.look().await;
    assert_eq!(b.trade(id).await["out_price"], "4.19");
    assert_eq!(b.result().await, "-41.00");
    b.restart();
    assert_eq!(b.result().await, "-41.00");
    b.buys("AAA", "5.00", "4.80", None).await;
    b.look().await;
    assert_eq!(b.result().await, "-41.00");
}

#[tokio::test]
async fn a_look_over_the_turn_of_the_day_leaves_the_old_loss_behind() {
    let (mut b, _) = Bots::kept(3).await;
    b.e.go_to(at_ny(3, 19, 59, 40));
    b.at("QMVR", 4.60).await;
    b.numbers("40");
    let (offset, prices) = (b.e.w.offset.clone(), b.e.prices.clone());
    b.e.w.app.use_exit_quotes(Arc::new(move |src, syms| {
        offset.store(
            (at_ny(3, 20, 0, 1) - at_ny(4, 10, 0, 0)).num_seconds(),
            Ordering::SeqCst,
        );
        let now = at_ny(3, 20, 0, 1).timestamp_millis();
        let p = prices.lock().unwrap();
        let row = |s: &String| Some((s.clone(), p.get(&(src, s.clone()))?(now)));
        Ok(syms.iter().filter_map(row).collect())
    }));
    b.look().await;
    b.look().await;
    assert_eq!(b.e.w.store.bot_day_hit("2026-12-04").unwrap(), None);
}

#[tokio::test]
async fn the_days_loss_is_not_set_by_one_look() {
    let mut b = Bots::new().await;
    b.buys("QMVR", "5.00", "4.20", Some(100)).await;
    b.at("QMVR", 4.95).await;
    b.at("QMVR", 5.02).await;
    b.sip(stock(4.38, 4.0));
    b.look().await;
    b.at("QMVR", 5.02).await;
    assert_eq!(b.page().await["today"]["limit_hit"], false);
    b.at("QMVR", 4.38).await;
    assert_eq!(b.page().await["today"]["limit_hit"], true);
}

#[tokio::test]
async fn looks_that_no_source_answers_are_said() {
    let (mut b, id) = Bots::with_80().await;
    let down = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let (is, offset) = (down.clone(), b.e.w.offset.clone());
    b.e.w
        .app
        .use_exit_quotes(Arc::new(move |_, syms: &[String]| {
            if is.load(Ordering::SeqCst) {
                return Err("down".into());
            }
            let now = at_ny(4, 10, 0, 0) + secs(offset.load(Ordering::SeqCst));
            let row = stock(5.02, 4.0)(now.timestamp_millis());
            Ok(syms.iter().map(|s| (s.clone(), row.clone())).collect())
        }));
    for _ in 0..60 {
        b.look().await;
    }
    let words = "Nothing has looked at a price since 10:00 AM. The bots are not watching.";
    assert_eq!(b.page().await["problem"], words);
    down.store(false, Ordering::SeqCst);
    b.look().await;
    b.look().await;
    assert_eq!(b.page().await["problem"], json!(null));
    let t = b.trade(id).await;
    let words = t["words"].as_str().unwrap();
    assert!(
        words.contains("Not watched from 10:00 AM to 10:03"),
        "{words}"
    );
    // A source that answers and has no price of a quiet stock is no trouble.
    b.e.w
        .app
        .use_exit_quotes(Arc::new(|_, _| Ok(HashMap::new())));
    for _ in 0..30 {
        b.look().await;
    }
    assert_eq!(b.page().await["problem"], json!(null));
}

#[tokio::test]
async fn a_card_says_the_loss_is_reached_only_when_it_is() {
    let mut b = Bots::new().await;
    b.buys("QMVR", "5.00", "4.20", Some(100)).await;
    b.at("QMVR", 4.95).await;
    b.at("QMVR", 5.02).await;
    // A far bid with no trade beside it says nothing of the price.
    b.sip(quoted(3.0, 5.5, 0));
    b.look().await;
    b.look().await;
    assert_eq!(b.page().await["today"]["limit_hit"], false);
    let next = b.buys("AAA", "5.00", "4.80", None).await;
    let v = b.one(next).await;
    let all = notes(&v["bot"]).join(" ");
    assert!(!all.contains("is reached"), "{all}");
}

#[tokio::test]
async fn an_open_trade_without_a_price_has_no_result() {
    let (mut b, id) = Bots::with_80().await;
    assert_eq!(b.one(id).await["bot"]["result"], "-0.80");
    b.restart();
    assert_eq!(b.one(id).await["bot"]["result"], json!(null));
}

#[tokio::test]
async fn a_loss_is_called_one() {
    let (mut b, id) = Bots::with_80().await;
    b.at("QMVR", 4.79).await;
    b.look().await;
    assert_eq!(b.now_words(id).await, "Would have lost $19.20, stop $4.80");
}

#[tokio::test]
async fn a_refusal_a_stop_gets_rests_the_bots_too() {
    let mut b = Bots::new().await;
    b.buys("QMVR", "5.00", "4.80", None).await;
    b.e.held("SPY", "5", 10.0, &plan("9.00", ""));
    b.e.asked_and_cleared();
    let asked = b.e.asked.clone();
    b.e.w
        .app
        .use_exit_quotes(Arc::new(move |src, syms: &[String]| {
            asked.lock().unwrap().push((src, syms.to_vec()));
            match syms[0].as_str() {
                "SPY" => Err("HTTP 429 too many requests.".into()),
                _ => Ok(HashMap::new()),
            }
        }));
    b.e.look().await;
    b.e.asked_and_cleared();
    b.look().await;
    let of_bots = b.e.asked_and_cleared();
    let alpaca = |s: &Source| [Source::Sip, Source::Iex].contains(s);
    assert!(!of_bots.iter().any(|(s, _)| alpaca(s)), "{of_bots:?}");
    // The stops ask as before.
    b.e.look().await;
    assert!(b.e.asked_and_cleared().iter().any(|(s, _)| alpaca(s)));
}

#[tokio::test]
async fn a_buy_inside_a_halt_the_list_told_of_later_says_so() {
    let (mut b, id) = Bots::with_80().await;
    // The list names now a halt that began at the buy, and no trade was made since.
    let bought = b.trade(id).await["in_at"].as_str().unwrap().to_string();
    // New York is five hours behind in December.
    let began = DateTime::parse_from_rfc3339(&bought).unwrap() - secs(5 * 3600);
    b.halts_read = false;
    let from = began.format("%H:%M:%S").to_string();
    b.e.halts_from(&from, &[("QMVR", "")]);
    b.sip(quoted(5.02, 5.03, 0));
    b.look().await;
    b.look().await;
    let t = b.trade(id).await;
    let words = t["words"].as_str().unwrap();
    let said = "The buy was inside a halt that began at 10:00 AM: no real order fills then.";
    assert_eq!(words.matches(said).count(), 1, "{words}");
}

#[tokio::test]
async fn a_resume_without_the_four_numbers_asks_for_them() {
    let b = Bots::new().await;
    let id = b.buys("QMVR", "5.00", "4.80", None).await;
    assert_eq!(b.go(id, "paused", 1).await.0, StatusCode::OK);
    b.numbers("");
    let (s, v) = b.go(id, "on", 1).await;
    assert_eq!(s, StatusCode::CONFLICT, "{v}");
    assert_eq!(v["need"], json!(["money", "risk", "day_loss", "at_once"]));
    assert_eq!(b.state(id).await, "paused");
    b.numbers("60");
    assert_eq!(b.go(id, "on", 1).await.0, StatusCode::OK);
}

#[tokio::test]
async fn a_signal_bought_later_shows_the_time_of_its_buy() {
    let mut b = Bots::new().await;
    let id = b.buys("QMVR", "5.00", "4.80", None).await;
    b.at("QMVR", 4.95).await;
    // It goes off while the halt list is not read, and buys once it is.
    b.halts_grow_old().await;
    b.at("QMVR", 5.02).await;
    assert!(b.now_words(id).await.starts_with("Went off, waits"));
    b.halts_read = true;
    b.at("QMVR", 5.02).await;
    let v = b.one(id).await;
    let s = &v["signals"][0];
    assert_eq!(s["did"], "bought", "{v}");
    assert_eq!(s["at"], s["trade"]["in_at"], "{v}");
}
