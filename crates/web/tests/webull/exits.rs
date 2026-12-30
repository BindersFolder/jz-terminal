//! The stops and targets of Webull's ticket, over its fake accounts and made-up prices. The app
//! starts no watcher here: a test that needs a look makes it.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use store::exits::{Book, ExitRow, ExitStatus};
use web::exits::{Source, Watcher, look_for_tests};
use web::webull_exits::house;
use webull::Call;
use webull::fake::{CASH_ACCOUNT, Cancels, MARGIN_ACCOUNT, NextPlace};

use super::*;

#[path = "routes.rs"]
mod routes;

#[path = "held_up.rs"]
mod held_up;

struct Eye {
    w: World,
    live: bool,
    /// SPY's bid on every exchange now, a cent wide.
    bid: Arc<Mutex<Option<f64>>>,
    /// How old it is, in seconds.
    age: Arc<AtomicI64>,
    watcher: Watcher,
}

fn pct(stop: &str, target: &str) -> Value {
    let leg = |v: &str| (!v.is_empty()).then(|| json!({"kind": "pct", "value": v}));
    json!({"stop": leg(stop), "target": leg(target)})
}

#[tokio::test]
async fn quick_presses_with_a_stop_each_go_and_every_share_is_covered() {
    let mut e = Eye::over(true).await;
    paced_live(&e.w);
    let mut b = press("buy", ("qty", "2"), 0.05);
    b["exit"] = pct("2", "");
    let t = Instant::now();
    let (one, two) = tokio::join!(e.w.post(PRESS, b.clone()), e.w.post(PRESS, b));
    let took = t.elapsed();
    for r in [&one, &two] {
        went(r);
    }
    assert!(took < Duration::from_millis(1500), "{took:?}");
    assert_eq!(e.w.places(&e.w.live), 2);
    for i in 0..2 {
        let b: Value = serde_json::from_str(&placed(&e.w.live, i)).unwrap();
        let id = b["new_orders"][0]["client_order_id"].as_str().unwrap();
        e.w.live.fill(id, 2.0, 50.0).unwrap();
    }
    e.at(50.0);
    *e.w.live_peek.delay.lock().unwrap() = None;
    tokio::time::sleep(Duration::from_millis(2100)).await;
    e.ticket().await;
    e.looks(2).await;
    let covered: f64 = e.open().iter().map(|r| r.qty.parse::<f64>().unwrap()).sum();
    assert_eq!(covered, 4.0, "{:?}", e.open());
}

#[tokio::test]
async fn presses_by_an_older_look_leave_a_live_stop_whole() {
    let mut e = Eye::over(true).await;
    let mut b = press("buy", ("qty", "2"), 0.05);
    b["exit"] = pct("2", "");
    went(&e.w.post(PRESS, b).await);
    let b: Value = serde_json::from_str(&placed(&e.w.live, 0)).unwrap();
    let id = b["new_orders"][0]["client_order_id"].as_str().unwrap();
    e.w.live.fill(id, 2.0, 50.0).unwrap();
    e.at(50.0);
    e.looks(12).await;
    assert_eq!(e.open()[0].qty.parse::<f64>().unwrap(), 2.0);
    // The account was last read for a press before that buy went, with no shares in it.
    let n = sent_count(&e.w.live);
    for _ in 0..3 {
        e.w.spy_quote(50.0, 49.99, 50.01, 1);
        went(&e.w.post(PRESS, press("buy", ("qty", "1"), 0.05)).await);
        e.w.later(2);
    }
    assert_eq!(sent_count(&e.w.live) - n, 3, "only the orders were asked");
    let r = &e.open()[0];
    assert_eq!(r.qty.parse::<f64>().unwrap(), 2.0, "{r:?}");
    assert_eq!(r.status, ExitStatus::On, "{r:?}");
}

/// A buy whose only stop is the one to be watched, in the account named.
fn buy_in(account: &str, qty: &str, limit: &str, exit: Value) -> Value {
    json!({"symbol": "SPY", "side": "buy", "order_type": "limit", "qty": qty,
        "limit_price": limit, "account_id": account, "exit": exit})
}

fn sell_in(account: &str, qty: &str) -> Value {
    json!({"symbol": "SPY", "side": "sell", "order_type": "limit", "qty": qty,
        "limit_price": "50.00", "account_id": account})
}

fn all_words(v: &Value) -> String {
    let words = v["exit"]["words"].as_array().unwrap();
    let words: Vec<&str> = words.iter().map(|w| w.as_str().unwrap()).collect();
    words.join(" ")
}

impl Eye {
    async fn over(live: bool) -> Self {
        let w = world();
        if live {
            w.live_ready().await;
        } else {
            w.set_up().await;
            let on = json!({"on": true, "confirm": true});
            let (s, v) = w.post("/api/webull/trading", on).await;
            assert_eq!(s, StatusCode::OK, "{v}");
        }
        w.spy_quote(50.0, 49.99, 50.01, 1);
        let e = Self {
            w,
            live,
            bid: Default::default(),
            age: Default::default(),
            watcher: Watcher::default(),
        };
        e.wire();
        if live {
            e.stops_live(true);
        }
        e
    }

    fn wire(&self) {
        let (bid, off) = (self.bid.clone(), self.w.offset.clone());
        let age = self.age.clone();
        let from = self.w.now() - secs(off.load(Ordering::SeqCst));
        let quotes = move |src, syms: &[String]| {
            let old = age.load(Ordering::SeqCst);
            let t: DateTime<Utc> = from + secs(off.load(Ordering::SeqCst) - old);
            let bid = *bid.lock().unwrap();
            let row = bid
                .filter(|_| src == Source::Sip)
                .map(|b| json!({"latestQuote": {"bp": b, "ap": b + 0.01, "t": t.to_rfc3339()}}));
            let spy = syms.iter().filter(|s| *s == "SPY");
            Ok(spy
                .filter_map(|s| Some((s.clone(), row.clone()?)))
                .collect::<HashMap<_, _>>())
        };
        self.w.app.use_exit_quotes(Arc::new(quotes));
    }

    /// A restart: what only the program's memory held is gone, and its orders are read back.
    async fn restart(&mut self) {
        self.w.restart();
        self.wire();
        self.watcher = Watcher::default();
        web::webull_ticket::recover(&self.w.app).await;
    }

    fn book(&self) -> Book {
        if self.live { Book::Live } else { Book::Paper }
    }

    fn fake(&self) -> &Arc<Fake> {
        if self.live {
            &self.w.live
        } else {
            &self.w.fake
        }
    }

    fn peek(&self) -> &Arc<Peek> {
        if self.live {
            &self.w.live_peek
        } else {
            &self.w.peek
        }
    }

    fn path(&self, last: &str) -> String {
        let live = if self.live { "live/" } else { "" };
        format!("/api/webull/{live}{last}")
    }

    /// The LIVE stops switch, signed on this server as Setup will do it.
    fn stops_live(&self, on: bool) {
        let st = self.w.store.wpaper_exits();
        self.signed_as(st.exit_switch_name(), on);
    }

    fn signed_as(&self, name: &str, on: bool) {
        let at = store::stamp(self.w.now());
        let text = engine::exits::live_switch_text(name, on, "me", &at);
        let sig = engine::seal::sign_row(self.w.dir.path(), &text).unwrap();
        let st = self.w.store.wpaper_exits();
        st.set_exit_switch(on, ("me", &at, &sig), &[], "").unwrap();
    }

    fn at(&self, bid: f64) {
        *self.bid.lock().unwrap() = Some(bid);
    }

    async fn looks(&mut self, n: usize) {
        for _ in 0..n {
            self.w.later(3);
            look_for_tests(&house(&self.w.app), &mut self.watcher).await;
        }
    }

    fn count(&self, table: &str) -> i64 {
        let q = format!("SELECT count(*) AS n FROM {table}");
        let rows = self.w.store.query_json(&q, &[]).unwrap();
        rows[0]["n"].as_i64().unwrap()
    }

    async fn ask(&self, b: Value) -> (StatusCode, Value) {
        self.w.post(&self.path("preview"), b).await
    }

    /// A Preview that is held: its name and its answer.
    async fn shown(&self, b: Value) -> (String, Value) {
        let (s, v) = self.ask(b).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        (v["ref"].as_str().unwrap().to_string(), v)
    }

    async fn refused(&self, b: Value) -> String {
        let (s, v) = self.ask(b).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
        err(&v)
    }

    async fn go(&self, r: &str) -> (StatusCode, Value) {
        if self.live {
            let (s, v) = self.w.arm(r).await;
            assert_eq!(s, StatusCode::OK, "{v}");
        }
        self.w.post(&self.path("send"), json!({ "ref": r })).await
    }

    /// Previewed and sent: its row in the program's order table.
    async fn sent(&self, b: Value) -> store::webull::WebullOrderRow {
        let (r, _) = self.shown(b).await;
        let (s, v) = self.go(&r).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        assert_eq!(v["status"], "sent", "{v}");
        self.order(&r)
    }

    async fn filled(&self, b: Value, price: f64) -> store::webull::WebullOrderRow {
        let qty: f64 = b["qty"].as_str().unwrap().parse().unwrap();
        let o = self.sent(b).await;
        self.fake().fill(&o.client_order_id, qty, price).unwrap();
        o
    }

    fn order(&self, r: &str) -> store::webull::WebullOrderRow {
        let row = self.w.store.wpaper_ref(self.book().into(), r);
        row.unwrap().unwrap()
    }

    /// The ticket as its page reads it.
    async fn ticket(&self) -> Value {
        // Past the time one read of the orders serves.
        self.w.later(11);
        let (s, v) = self.w.get(&self.path("ticket")).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        v
    }

    /// Its row as the page shows it.
    async fn said(&self, id: i64) -> Value {
        let (_, v) = self.w.get(&self.path("ticket")).await;
        let rows = v["exits"].as_array().unwrap_or_else(|| panic!("{v}"));
        rows.iter().find(|r| r["id"] == id).unwrap().clone()
    }

    fn open(&self) -> Vec<ExitRow> {
        let st = self.w.store.wpaper_exits();
        st.exit_rows(self.book(), None).unwrap()
    }

    fn open_in(&self, account: &str) -> ExitRow {
        let mut rows = self.open();
        rows.retain(|r| r.account_key == account);
        assert_eq!(rows.len(), 1, "{rows:?}");
        rows.remove(0)
    }

    fn row(&self, id: i64) -> ExitRow {
        let st = self.w.store.wpaper_exits();
        st.exit_row(id).unwrap().unwrap()
    }

    /// The orders placed at Webull: the account, the side and the size of each.
    fn placed(&self) -> Vec<(String, String, String)> {
        let n = self.w.places(self.fake());
        let word = |v: &Value| v.as_str().unwrap().to_string();
        let one = |i| {
            let b: Value = serde_json::from_str(&placed(self.fake(), i)).unwrap();
            let o = &b["new_orders"][0];
            (
                word(&b["account_id"]),
                word(&o["side"]),
                word(&o["quantity"]),
            )
        };
        (0..n).map(one).collect()
    }

    fn sells(&self) -> Vec<String> {
        let all = self.placed().into_iter().filter(|p| p.1 == "SELL");
        all.map(|p| p.2).collect()
    }

    fn told(&self, words: &str) -> bool {
        self.times_told(words) > 0
    }

    fn times_told(&self, words: &str) -> usize {
        format!("{:?}", self.w.msgs.sent()).matches(words).count()
    }

    /// Ten shares with a stop, and a part of one that joined it, all filled at 50.
    async fn ten_and(&self, part: &str) -> i64 {
        self.filled(buy_in(CASH_ACCOUNT, "10", "50", pct("2", "")), 50.0)
            .await;
        self.ticket().await;
        self.filled(self.part_of_one(part), 50.0).await;
        self.ticket().await;
        let row = self.open_in(CASH_ACCOUNT);
        assert_eq!(row.qty, format!("10{}", &part[1..]));
        row.id
    }

    fn part_of_one(&self, qty: &str) -> Value {
        // A buy at the market has its stop worked out from the price now.
        self.at(50.0);
        self.w.spy_quote(50.0, 49.99, 50.01, 1);
        json!({"symbol": "SPY", "side": "buy", "order_type": "market", "qty": qty,
            "account_id": CASH_ACCOUNT, "exit": pct("2", "")})
    }

    /// Ten shares under a stop at 49.00, read as on.
    async fn ten_in(&mut self, account: &str) -> i64 {
        self.filled(buy_in(account, "10", "50", pct("2", "")), 50.0)
            .await;
        self.at(50.0);
        self.ticket().await;
        self.looks(1).await;
        let row = self.open_in(account);
        assert_eq!(row.status, ExitStatus::On);
        row.id
    }

    /// The same, hit, with its sale at Webull.
    async fn selling_in(&mut self, account: &str) -> i64 {
        let id = self.ten_in(account).await;
        self.at(48.9);
        self.looks(2).await;
        assert_eq!(self.row(id).status, ExitStatus::Selling);
        assert_eq!(self.sells(), ["10"]);
        id
    }

    fn last_sale(&self, id: i64) -> String {
        let row = self.row(id);
        row.sales.last().unwrap().client_order_id.clone()
    }

    /// How the last sale of a row stands at Webull.
    fn at_webull(&self, id: i64) -> String {
        let row = self.row(id);
        let sale = row.sales.last().unwrap();
        let o = self.fake().order(&sale.client_order_id).unwrap();
        o["status"].as_str().unwrap().to_string()
    }

    fn requests(&self) -> usize {
        self.w.fake.sent.lock().unwrap().len() + self.w.live.sent.lock().unwrap().len()
    }
}

#[tokio::test]
async fn a_preview_with_no_stop_is_as_before_and_keeps_none() {
    for live in [false, true] {
        let e = Eye::over(live).await;
        let plain = buy_limit("10", "50");
        let (r, v) = e.shown(plain.clone()).await;
        assert!(v.get("exit").is_none(), "{v}");
        assert!(!v["facts"].to_string().contains("watches"), "{v}");
        // As a page that knows the field sends it, null is none: the same answer and requests.
        let mut null = plain;
        null["exit"] = Value::Null;
        let before = e.requests();
        let (_, mut again) = e.shown(null.clone()).await;
        let asked = e.requests() - before;
        for k in ["ref", "expires_at", "src"] {
            again[k] = v[k].clone();
        }
        assert_eq!(again, v);
        let before = e.requests();
        e.shown(null).await;
        assert_eq!(e.requests() - before, asked);

        assert_eq!(e.go(&r).await.1["status"], "sent");
        let v = e.ticket().await;
        assert_eq!(v["exits"], json!([]), "{v}");
        assert_eq!(v.get("exits_live_on"), live.then_some(&json!(true)), "{v}");
        assert!(v["orders"][0].get("exit").is_none(), "{v}");
        assert_eq!(v["orders"][0]["state"], "SUBMITTED", "{v}");
        assert_eq!(e.count("webull_exit_plans") + e.count("webull_exits"), 0);
    }
}

#[tokio::test]
async fn a_buy_starts_its_stop_which_counts_from_the_real_fill_the_ticket_reads() {
    for live in [false, true] {
        let e = Eye::over(live).await;
        // "Stop required on BUY" is on: the watched stop is the ticket's stop.
        let b = buy_in(CASH_ACCOUNT, "10", "50", pct("2", "4"));
        let (r, v) = e.shown(b).await;
        let x = &v["exit"];
        assert_eq!(
            (&x["on"], &x["stop_about"], &x["target_about"], &x["joins"]),
            (&json!(true), &json!("49.00"), &json!("52.00"), &Value::Null),
            "{v}"
        );
        assert_eq!(x["floor"], "44.10", "{v}");
        let facts = v["facts"].as_array().unwrap();
        for w in x["words"].as_array().unwrap() {
            assert!(facts.contains(w), "{w} is not in the facts: {v}");
        }
        assert!(all_words(&v).contains("If the server is off, nothing sells."));
        assert!(e.open().is_empty(), "a Preview started a stop");

        // The row is there before the order is at Webull.
        let (store, book) = (e.w.store.clone(), e.book());
        let seen = Arc::new(Mutex::new(vec![]));
        let kept = seen.clone();
        let hook: Hook = Box::new(move || {
            let rows = store.wpaper_exits().exit_rows(book, None).unwrap();
            *kept.lock().unwrap() = rows;
        });
        *e.peek().on_call.lock().unwrap() = Some((Call::Place, hook));
        assert_eq!(e.go(&r).await.1["status"], "sent");
        let at_post = std::mem::take(&mut *seen.lock().unwrap());
        assert_eq!(at_post.len(), 1);
        assert_eq!(at_post[0].status, ExitStatus::Waiting);
        assert_eq!(at_post[0].account_key, CASH_ACCOUNT);

        let row = &e.ticket().await["exits"][0];
        assert_eq!(
            (&row["status"], &row["account"], &row["stop"]["price"]),
            (&json!("waiting"), &json!(CASH_ACCOUNT), &json!("49.00")),
            "{row}"
        );
        // Filled in two parts, each read by the ticket's own page.
        let cid = e.order(&r).client_order_id;
        e.fake().fill(&cid, 4.0, 49.5).unwrap();
        let row = e.ticket().await["exits"][0].clone();
        assert_eq!(
            (&row["qty"], &row["entry"]),
            (&json!("4"), &json!("49.5")),
            "{row}"
        );
        e.fake().fill(&cid, 6.0, 49.5).unwrap();
        e.ticket().await;
        let row = e.open_in(CASH_ACCOUNT);
        assert_eq!((row.status, row.qty.as_str()), (ExitStatus::On, "10"));
        // 2% under 49.50, where it filled, and not under the limit.
        assert_eq!(row.prices.stop.as_deref(), Some("48.51"));
        assert_eq!(e.order(&r).state.as_deref(), Some("FILLED"));
    }
}

#[tokio::test]
async fn a_stop_sells_in_its_own_account_and_the_order_list_says_so() {
    for live in [false, true] {
        let mut e = Eye::over(live).await;
        // The first CASH account holds more of it, and is never the one asked or sold in.
        e.fake().hold(CASH_ACCOUNT, "SPY", 100.0, 50.0);
        e.filled(buy_in(MARGIN_ACCOUNT, "10", "50", pct("2", "")), 50.0)
            .await;
        e.at(50.0);
        e.looks(3).await;
        let id = e.open_in(MARGIN_ACCOUNT).id;
        assert_eq!(e.row(id).status, ExitStatus::On);
        let lists = |e: &Eye| {
            let sent = e.fake().sent.lock().unwrap();
            sent.iter()
                .filter(|s| s.url.contains("/accounts/list"))
                .count()
        };
        let before = lists(&e);
        e.at(48.9);
        e.looks(2).await;
        assert_eq!(
            e.row(id).status,
            ExitStatus::Selling,
            "{:?}",
            e.w.msgs.sent()
        );
        let sale = (MARGIN_ACCOUNT.into(), "SELL".into(), "10".into());
        assert_eq!(e.placed().last(), Some(&sale));
        assert_eq!(lists(&e), before, "a sale asked for the account list");
        let cid = e.row(id).sales[0].client_order_id.clone();
        e.fake().fill(&cid, 10.0, 48.9).unwrap();
        e.looks(4).await;
        assert_eq!(e.row(id).status, ExitStatus::Sold, "{:?}", e.w.msgs.sent());
        let v = e.ticket().await;
        assert_eq!(v["exits"][0]["status"], "sold", "{v}");
        let orders = v["orders"].as_array().unwrap();
        let sale = orders.iter().find(|o| o["side"] == "sell").unwrap();
        assert_eq!(sale["exit"], "stop", "{sale}");
        // Its row keeps Webull's own word for the state, as every other row does.
        assert_eq!(sale["state"], "FILLED", "{sale}");
        assert!(sale["words"].as_str().unwrap().ends_with(" · by your stop"));
        let own = orders.iter().find(|o| o["side"] == "buy").unwrap();
        assert!(own.get("exit").is_none(), "{own}");
    }
}

/// A sale by hand rests on some of the shares when the stop is hit. It is cancelled in the stop's
/// own account and read as over first, and what it sold meanwhile is not sold again.
#[tokio::test]
async fn a_sale_by_hand_in_the_way_is_over_before_the_stop_sells() {
    for live in [false, true] {
        for (ends, state, left) in [
            (Cancels::AfterReads(1), "CANCELLED", "10"),
            (Cancels::Fills(48.9), "FILLED", "4"),
        ] {
            let mut e = Eye::over(live).await;
            e.fake().hold(CASH_ACCOUNT, "SPY", 100.0, 50.0);
            e.filled(buy_in(MARGIN_ACCOUNT, "10", "50", pct("2", "")), 50.0)
                .await;
            e.ticket().await;
            let id = e.open_in(MARGIN_ACCOUNT).id;
            let hand = e.sent(sell_in(MARGIN_ACCOUNT, "6")).await;
            e.fake().cancels(ends);
            e.at(48.9);
            e.looks(4).await;
            let said = e.w.msgs.sent();
            assert_eq!(e.sells(), ["6", left], "{ends:?} {said:?}");
            assert_eq!(e.placed().last().unwrap().0, MARGIN_ACCOUNT);
            assert_eq!(e.row(id).status, ExitStatus::Selling);
            assert_eq!(e.order(&hand.preview_ref).state.as_deref(), Some(state));
            assert_eq!(
                e.told("cancelled your sell order for 6 shares at 50"),
                state == "CANCELLED",
                "{said:?}"
            );
            // One cancel, of that order, in that account; the order read alone; then the sale.
            let sent = e.fake().sent.lock().unwrap();
            let at = |part: &str| {
                let all = sent
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| s.url.contains(part));
                all.map(|(i, _)| i).collect::<Vec<_>>()
            };
            let cancels = at("/trading/orders/cancel");
            assert_eq!(cancels.len(), 1);
            let body: Value =
                serde_json::from_str(sent[cancels[0]].body.as_ref().unwrap()).unwrap();
            assert_eq!(body["account_id"], MARGIN_ACCOUNT);
            assert_eq!(body["client_order_id"], json!(hand.client_order_id));
            let sale = *at("/trading/orders/place").last().unwrap();
            let read = at(&hand.client_order_id);
            assert!(
                read.iter().any(|i| (cancels[0]..sale).contains(i)),
                "{cancels:?} {read:?} {sale}"
            );
        }
    }
}

/// Webull only says that a cancel was asked for: until the order reads as over nothing is sold.
#[tokio::test]
async fn a_cancel_that_comes_late_holds_the_sale_until_it_is_over() {
    let mut e = Eye::over(false).await;
    e.filled(buy_in(CASH_ACCOUNT, "10", "50", pct("2", "")), 50.0)
        .await;
    e.ticket().await;
    let hand = e.sent(sell_in(CASH_ACCOUNT, "6")).await;
    e.at(48.9);
    e.looks(2).await;
    assert_eq!(e.sells(), ["6"]);
    e.fake()
        .move_to(&hand.client_order_id, "CANCELLED")
        .unwrap();
    e.looks(3).await;
    assert_eq!(e.sells(), ["6", "10"], "{:?}", e.w.msgs.sent());
}

/// Webull takes a part of a share only alone: the ten go first, whatever the half can do.
#[tokio::test]
async fn ten_and_a_half_shares_sell_the_ten_and_then_the_half() {
    for live in [false, true] {
        let mut e = Eye::over(live).await;
        let id = e.ten_and("0.5").await;
        // Finer than an order's price may be.
        e.at(40.000_05);
        e.looks(2).await;
        assert_eq!(e.sells(), ["10"], "{:?}", e.w.msgs.sent());
        let first = e.row(id).sales[0].client_order_id.clone();
        e.fake().fill(&first, 10.0, 40.0).unwrap();
        e.looks(6).await;
        assert_eq!(e.sells(), ["10", "0.5"], "{:?}", e.w.msgs.sent());
        let rest = e.row(id).sales[1].client_order_id.clone();
        e.fake().fill(&rest, 0.5, 40.0).unwrap();
        e.looks(4).await;
        let row = e.row(id);
        assert_eq!((row.status, row.qty.as_str()), (ExitStatus::Sold, "0"));
    }
}

impl Eye {
    /// Ten shares and a part of one, both bought with a stop and a target at 52.00.
    async fn target_on_ten_and(&self, part: &str) -> i64 {
        let both = pct("2", "4");
        self.filled(buy_in(CASH_ACCOUNT, "10", "50", both.clone()), 50.0)
            .await;
        self.ticket().await;
        let mut b = self.part_of_one(part);
        b["exit"] = both;
        self.filled(b, 50.0).await;
        self.ticket().await;
        let row = self.open_in(CASH_ACCOUNT);
        assert_eq!(row.qty, format!("10{}", &part[1..]));
        assert_eq!(row.prices.target.as_deref(), Some("52.00"));
        row.id
    }
}

/// The target sells the ten. What it sold is said, and that the stop still has the half, which it
/// then sells.
#[tokio::test]
async fn a_target_says_what_it_sold_and_that_the_stop_has_the_part_left() {
    for live in [false, true] {
        let mut e = Eye::over(live).await;
        let id = e.target_on_ten_and("0.5").await;
        e.at(52.1);
        e.looks(2).await;
        assert_eq!(e.sells(), ["10"], "{:?}", e.w.msgs.sent());
        e.fake().fill(&e.last_sale(id), 10.0, 52.1).unwrap();
        e.looks(4).await;
        let row = e.row(id);
        assert_eq!((row.status, row.qty.as_str()), (ExitStatus::On, "0.5"));
        let left =
            "0.5 of a share is left: a target sells whole shares only. Your stop still covers it.";
        let sold = format!("The target sold 10 of 10.5 shares at 52.10. {left}");
        assert_eq!(e.times_told(&sold), 1, "{:?}", e.w.msgs.sent());
        // The price stays over the target: nothing is sent for the half, and its words are its own.
        assert_eq!(e.said(id).await["words"], left);
        for bid in [51.0, 52.1, 51.0, 52.1] {
            e.at(bid);
            e.looks(2).await;
        }
        assert_eq!(e.sells(), ["10"]);
        assert_eq!(
            e.times_told("a target sells whole shares only"),
            1,
            "{:?}",
            e.w.msgs.sent()
        );
        for no in ["did not fill", "9:30"] {
            assert!(!e.told(no), "{no}: {:?}", e.w.msgs.sent());
            assert!(!e.row(id).detail.contains(no), "{}", e.row(id).detail);
        }
        e.at(48.9);
        e.looks(3).await;
        assert_eq!(e.sells(), ["10", "0.5"], "{:?}", e.w.msgs.sent());
    }
}

/// What a target sold is said though the rest of it was cancelled. "Did not fill" is only for one
/// that sold nothing, and is not worth a message.
#[tokio::test]
async fn a_target_that_filled_in_part_says_what_sold_and_what_is_left() {
    for live in [false, true] {
        let mut e = Eye::over(live).await;
        e.filled(buy_in(CASH_ACCOUNT, "10", "50", pct("2", "4")), 50.0)
            .await;
        e.ticket().await;
        let id = e.open_in(CASH_ACCOUNT).id;
        e.fake().cancels(Cancels::AfterReads(1));
        e.at(52.1);
        e.looks(2).await;
        assert_eq!(e.sells(), ["10"], "{:?}", e.w.msgs.sent());
        e.fake().fill(&e.last_sale(id), 4.0, 52.1).unwrap();
        e.at(51.0);
        e.looks(8).await;
        let row = e.row(id);
        assert_eq!((row.status, row.qty.as_str()), (ExitStatus::On, "6"));
        let sold = "The target sold 4 of 10 shares at 52.10. 6 left, still watched.";
        assert_eq!(row.detail, sold);
        assert_eq!(e.times_told(sold), 1, "{:?}", e.w.msgs.sent());
        e.at(52.1);
        e.looks(2).await;
        assert_eq!(e.sells(), ["10", "6"], "{:?}", e.w.msgs.sent());
        e.at(51.0);
        e.looks(8).await;
        let row = e.row(id);
        assert_eq!((row.status, row.qty.as_str()), (ExitStatus::On, "6"));
        assert_eq!(
            row.detail,
            "The target's sale did not fill. Watching again."
        );
        assert_eq!(e.times_told("The target sold"), 1, "{:?}", e.w.msgs.sent());
        assert!(!e.told("did not fill"), "{:?}", e.w.msgs.sent());
    }
}

/// A part that Webull does not take at the stop's price either is not said to be covered.
#[tokio::test]
async fn a_part_left_by_a_target_and_too_small_for_the_stop_says_so() {
    let mut e = Eye::over(false).await;
    let id = e.target_on_ten_and("0.101").await;
    e.at(52.1);
    e.looks(2).await;
    e.fake().fill(&e.last_sale(id), 10.0, 52.1).unwrap();
    e.looks(4).await;
    assert_eq!(e.row(id).status, ExitStatus::On);
    assert!(
        e.told("The target sold 10 of 10.101 shares at 52.10. 0.101 of a share is left: a target sells whole shares only. At your stop it is about $4.94, so it is not sold there either. Webull sells a part of a share only in the regular session, from $5."),
        "{:?}",
        e.w.msgs.sent()
    );
    assert!(!e.told("still covers it"), "{:?}", e.w.msgs.sent());
}

/// Fills at several prices have an average no market quotes: it is said in cents.
#[tokio::test]
async fn an_average_price_is_said_in_cents() {
    let mut e = Eye::over(false).await;
    let id = e.selling_in(CASH_ACCOUNT).await;
    let sale = e.last_sale(id);
    e.fake().fill(&sale, 3.0, 48.91).unwrap();
    e.fake().fill(&sale, 7.0, 48.8).unwrap();
    e.looks(4).await;
    assert_eq!(e.row(id).status, ExitStatus::Sold);
    assert!(
        e.told("Sold 10 shares at 48.83 for $488.33, "),
        "{:?}",
        e.w.msgs.sent()
    );
}

/// Worth under $5, or after hours, the part is left: the stop is over with its whole shares sold.
#[tokio::test]
async fn a_part_of_a_share_webull_does_not_take_is_left_and_said() {
    let after_hours = 6 * 3600 + 1800;
    for (part, later, bid) in [("0.11", 0, 45.0), ("0.5", after_hours, 48.0)] {
        let mut e = Eye::over(false).await;
        let id = e.ten_and(part).await;
        e.w.later(later);
        e.at(bid);
        e.looks(5).await;
        assert_eq!(e.sells(), ["10"], "{:?}", e.w.msgs.sent());
        let first = e.row(id).sales[0].client_order_id.clone();
        e.fake().fill(&first, 10.0, bid).unwrap();
        e.looks(6).await;
        assert_eq!(e.sells(), ["10"]);
        let row = e.row(id);
        assert_eq!((row.status, row.qty.as_str()), (ExitStatus::Sold, part));
        let left = format!(
            "{part} of a share is left and is not watched any more. Webull sells a part of a share only in the regular session, from $5."
        );
        assert!(e.told(&left), "{:?}", e.w.msgs.sent());
    }
    // Alone, and worth too little: told once, and Webull is not asked for it.
    let mut e = Eye::over(false).await;
    e.filled(e.part_of_one("0.101"), 50.0).await;
    e.ticket().await;
    let id = e.open_in(CASH_ACCOUNT).id;
    e.at(48.0);
    e.looks(8).await;
    assert!(e.sells().is_empty());
    assert_eq!(e.row(id).status, ExitStatus::On);
    assert!(
        e.told("0.101 of a share is about $4.84. Webull sells a part of a share only in the regular session, from $5. Not sold."),
        "{:?}",
        e.w.msgs.sent()
    );
}

#[tokio::test]
async fn two_accounts_holding_the_same_stock_keep_a_stop_each() {
    for live in [false, true] {
        let e = Eye::over(live).await;
        e.filled(buy_in(CASH_ACCOUNT, "10", "50", pct("2", "")), 50.0)
            .await;
        e.ticket().await;
        let first = e.open_in(CASH_ACCOUNT);
        // The same stock bought in the other account joins nothing.
        let (_, v) = e
            .shown(buy_in(MARGIN_ACCOUNT, "4", "50", pct("4", "")))
            .await;
        assert_eq!(v["exit"]["joins"], Value::Null, "{v}");
        assert!(!all_words(&v).contains("already"), "{v}");
        e.filled(buy_in(MARGIN_ACCOUNT, "4", "50", pct("4", "")), 50.0)
            .await;
        e.ticket().await;
        let (a, b) = (e.open_in(CASH_ACCOUNT), e.open_in(MARGIN_ACCOUNT));
        assert_eq!(a, first);
        assert_eq!(
            (b.qty.as_str(), b.prices.stop.as_deref()),
            ("4", Some("48.00"))
        );
        // Every account's stops are in the answer, each with its account.
        let v = e.ticket().await;
        let mut said: Vec<_> = v["exits"].as_array().unwrap().iter().collect();
        said.sort_by_key(|r| r["account"].as_str().unwrap().to_string());
        let said: Vec<_> = said.iter().map(|r| (&r["account"], &r["qty"])).collect();
        assert_eq!(
            said,
            [
                (&json!(CASH_ACCOUNT), &json!("10")),
                (&json!(MARGIN_ACCOUNT), &json!("4"))
            ]
        );
        // Sold by hand in one account: only that one's stop covers less.
        e.sent(sell_in(MARGIN_ACCOUNT, "4")).await;
        assert_eq!(e.open_in(MARGIN_ACCOUNT).others.len(), 1);
        assert!(e.open_in(CASH_ACCOUNT).others.is_empty());
        let cid = e.open_in(MARGIN_ACCOUNT).others[0].client_order_id.clone();
        e.fake().fill(&cid, 4.0, 50.0).unwrap();
        e.ticket().await;
        assert_eq!(e.open_in(CASH_ACCOUNT), first);
        assert_eq!(e.row(b.id).qty, "0");
    }
}

/// Two stops on one stock, hit together: each message says whose it is, by the account's name, and
/// by its end where the list of accounts was not read since a start.
#[tokio::test]
async fn what_is_told_of_a_stop_names_its_account() {
    for live in [false, true] {
        let mut e = Eye::over(live).await;
        let (a, b) = (e.ten_in(CASH_ACCOUNT).await, e.ten_in(MARGIN_ACCOUNT).await);
        let v = e.ticket().await;
        let label = |id: &str| {
            let mut all = v["accounts"].as_array().unwrap().iter();
            let it = all.find(|x| x["account_id"] == *id).unwrap();
            it["label"].as_str().unwrap().to_string()
        };
        let mode = if live { "Webull LIVE" } else { "Webull paper" };
        e.at(48.9);
        e.looks(4).await;
        assert_eq!(e.sells(), ["10", "10"], "{:?}", e.w.msgs.sent());
        for (id, end) in [(CASH_ACCOUNT, "…0001"), (MARGIN_ACCOUNT, "…0002")] {
            let who = format!("{mode} {} ({end}), SPY: Stop 49.00 hit", label(id));
            assert_eq!(e.times_told(&who), 1, "{who}: {:?}", e.w.msgs.sent());
        }
        e.restart().await;
        for id in [a, b] {
            e.fake().fill(&e.last_sale(id), 10.0, 48.9).unwrap();
        }
        e.looks(4).await;
        for end in ["…0001", "…0002"] {
            let who = format!("{mode} {end}, SPY: Sold 10 shares");
            assert_eq!(e.times_told(&who), 1, "{who}: {:?}", e.w.msgs.sent());
        }
    }
}

#[tokio::test]
async fn an_option_under_the_stocks_own_symbol_is_no_share() {
    for live in [false, true] {
        let e = Eye::over(live).await;
        let buy = || buy_in(CASH_ACCOUNT, "10", "50", pct("2", ""));
        // Listed before the stock itself, as Webull may.
        e.fake().hold_option(CASH_ACCOUNT, "SPY", 5.0, 3.0);
        let (_, v) = e.shown(buy()).await;
        assert!(!all_words(&v).contains("already held"), "{v}");
        e.fake().hold(CASH_ACCOUNT, "SPY", 20.0, 50.0);
        let (_, v) = e.shown(buy()).await;
        let words = all_words(&v);
        assert!(words.contains("not the 20 you already held"), "{words}");
        e.fake().hold_unsaid(CASH_ACCOUNT, "WXYZ", 1.0, 3.0);
        e.w.later(11);
        let (_, v) = e.w.get(&e.path("ticket")).await;
        let kind = |sym: &str, qty: &str| {
            let rows = v["positions"].as_array().unwrap().iter();
            let mut row = rows.filter(|p| p["symbol"] == sym && p["qty"] == qty);
            row.next().unwrap_or_else(|| panic!("{v}"))["asset"].clone()
        };
        assert_eq!(
            (kind("SPY", "5"), kind("SPY", "20"), kind("WXYZ", "1")),
            (json!("other"), json!("stock"), Value::Null)
        );
        // Twenty with no stop go first when sold by hand, and an option is not one of them.
        e.filled(buy(), 50.0).await;
        e.ticket().await;
        e.sent(sell_in(CASH_ACCOUNT, "22")).await;
        let cid = e.open_in(CASH_ACCOUNT).others[0].client_order_id.clone();
        e.fake().fill(&cid, 22.0, 50.0).unwrap();
        e.ticket().await;
        assert_eq!(e.open_in(CASH_ACCOUNT).qty, "8");
    }
}

/// A row that does not say what it is may be an option's: the shares are not known, which is
/// neither none nor that many.
#[tokio::test]
async fn a_row_with_no_word_of_what_it_is_counts_as_no_shares_and_not_as_none() {
    let mut e = Eye::over(true).await;
    e.filled(buy_in(CASH_ACCOUNT, "10", "50", pct("2", "")), 50.0)
        .await;
    e.ticket().await;
    let id = e.open_in(CASH_ACCOUNT).id;
    e.fake().hold(CASH_ACCOUNT, "SPY", 0.0, 50.0);
    e.fake().hold_unsaid(CASH_ACCOUNT, "SPY", 10.0, 50.0);
    let (_, v) = e.shown(buy_in(CASH_ACCOUNT, "1", "50", pct("2", ""))).await;
    assert_eq!(v["exit"]["joins"], json!(id), "{v}");
    e.at(50.0);
    e.looks(40).await;
    assert_eq!(
        (e.row(id).status, e.row(id).qty),
        (ExitStatus::On, "10".into())
    );
    // Hit, and still not known: nothing is sold on a guess.
    let sales = e.placed().len();
    e.at(48.0);
    e.looks(6).await;
    assert_eq!(e.placed().len(), sales);
    assert!(!matches!(
        e.row(id).status,
        ExitStatus::Ended | ExitStatus::Sold
    ));
    // Said again: it sells.
    e.fake().hold(CASH_ACCOUNT, "SPY", 10.0, 50.0);
    e.looks(12).await;
    let sale = (CASH_ACCOUNT.into(), "SELL".into(), "10".into());
    assert_eq!(e.placed().last(), Some(&sale), "{:?}", e.w.msgs.sent());
}

#[tokio::test]
async fn a_second_buy_joins_and_a_preview_from_before_is_refused() {
    for live in [false, true] {
        let e = Eye::over(live).await;
        let (r, _) = e.shown(buy_in(CASH_ACCOUNT, "4", "50", pct("2", ""))).await;
        // Seen with no stop open, and sent with one open.
        let (late, _) = e.shown(buy_in(CASH_ACCOUNT, "4", "50", pct("2", ""))).await;
        assert_eq!(e.go(&r).await.1["status"], "sent");
        let id = e.open_in(CASH_ACCOUNT).id;
        let (s, v) = e.go(&late).await;
        assert!(s.is_client_error(), "{v}");
        assert_eq!(
            err(&v),
            "The stop on this stock changed after this Preview. Preview again. Nothing was sent."
        );
        assert_eq!((&v["not_sent"], e.placed().len()), (&json!(true), 1), "{v}");
        assert_eq!(e.order(&late).status, "not_sent");
        assert_eq!(e.row(id).buys.len(), 1);

        e.fake()
            .fill(&e.order(&r).client_order_id, 4.0, 50.0)
            .unwrap();
        e.ticket().await;
        let (r, v) = e.shown(buy_in(CASH_ACCOUNT, "4", "52", pct("2", ""))).await;
        // 4 at 50.00 and 4 more at 52.00 are 51.00.
        assert_eq!(
            (&v["exit"]["joins"], &v["exit"]["stop_about"]),
            (&json!(id), &json!("49.98")),
            "{v}"
        );
        assert!(all_words(&v).contains("One stop for these and the 4 it already covers."));
        assert_eq!(e.go(&r).await.1["status"], "sent");
        e.fake()
            .fill(&e.order(&r).client_order_id, 4.0, 52.0)
            .unwrap();
        e.ticket().await;
        let row = e.open_in(CASH_ACCOUNT);
        assert_eq!((row.id, row.qty.as_str(), row.buys.len()), (id, "8", 2));
        assert_eq!(row.prices.stop.as_deref(), Some("49.98"));
        // While it sells, no buy joins it.
        web::exits::sell_now(&house(&e.w.app), id, row.version).unwrap();
        assert_eq!(
            e.refused(buy_in(CASH_ACCOUNT, "4", "52", pct("2", "")))
                .await,
            "Your stop on SPY is selling now: sort that out first, or buy without a stop. Nothing was held."
        );
    }
}

#[tokio::test]
async fn a_sell_by_hand_is_counted_before_it_goes_out() {
    for live in [false, true] {
        let e = Eye::over(live).await;
        e.filled(buy_in(CASH_ACCOUNT, "10", "50", pct("2", "")), 50.0)
            .await;
        e.ticket().await;
        let id = e.open_in(CASH_ACCOUNT).id;
        let (r, _) = e.shown(sell_in(CASH_ACCOUNT, "6")).await;
        assert!(e.row(id).others.is_empty(), "a Preview counted");
        let store = e.w.store.clone();
        let seen = Arc::new(Mutex::new(vec![]));
        let kept = seen.clone();
        let hook: Hook = Box::new(move || {
            let row = store.wpaper_exits().exit_row(id).unwrap().unwrap();
            let refs = row.others.into_iter().map(|o| o.client_order_id);
            *kept.lock().unwrap() = refs.collect();
        });
        *e.peek().on_call.lock().unwrap() = Some((Call::Place, hook));
        assert_eq!(e.go(&r).await.1["status"], "sent");
        let cid = e.order(&r).client_order_id;
        assert_eq!(*seen.lock().unwrap(), std::slice::from_ref(&cid));
        assert_eq!(e.row(id).qty, "10");
        e.fake().fill(&cid, 6.0, 50.0).unwrap();
        e.ticket().await;
        assert_eq!(
            (e.row(id).qty, e.row(id).status),
            ("4".into(), ExitStatus::On)
        );
    }
}

/// Webull kept the buy and its answer was lost, and the program restarts before it knows.
#[tokio::test]
async fn an_answer_lost_and_a_restart_leave_the_stop_with_its_buy() {
    for live in [false, true] {
        let mut e = Eye::over(live).await;
        e.fake()
            .next_place(NextPlace::KeptButLost("timed out".into()));
        e.fake().lose(Call::Order, "no answer");
        let (r, _) = e
            .shown(buy_in(MARGIN_ACCOUNT, "10", "50", pct("2", "")))
            .await;
        let (_, v) = e.go(&r).await;
        assert_eq!(v["status"], "unclear", "{v}");
        let id = e.open_in(MARGIN_ACCOUNT).id;
        assert_eq!(e.row(id).status, ExitStatus::Waiting);
        e.fake()
            .fill(&e.order(&r).client_order_id, 10.0, 49.0)
            .unwrap();
        e.fake().answer_again(Call::Order);
        e.restart().await;
        assert_eq!(e.order(&r).status, "sent");
        let row = e.row(id);
        assert_eq!((row.status, row.qty.as_str()), (ExitStatus::On, "10"));
        assert_eq!(row.prices.stop.as_deref(), Some("48.02"));
    }
}

/// An order whose answer never came is looked for only for a day, but one of a stop's until it
/// is answered: its stop waits for it.
#[tokio::test]
async fn a_stops_order_with_no_answer_is_read_past_a_day() {
    let e = Eye::over(true).await;
    e.fake()
        .next_place(NextPlace::LostBeforeKept("timed out".into()));
    let plain = e.shown(buy_limit("1", "50")).await.0;
    assert_eq!(e.go(&plain).await.1["status"], "unclear");
    e.fake()
        .next_place(NextPlace::KeptButLost("timed out".into()));
    let (r, _) = e.shown(buy_in(CASH_ACCOUNT, "2", "50", pct("2", ""))).await;
    e.fake().lose(Call::Order, "no answer");
    assert_eq!(e.go(&r).await.1["status"], "unclear");
    e.fake().lose(Call::OpenOrders, "no answer");
    e.w.later(2 * 86_400);
    let state = |v: &Value, r: &str| {
        let id = json!(e.order(r).id);
        let orders = v["orders"].as_array().unwrap();
        let o = orders.iter().find(|o| o["id"] == id).unwrap();
        o["state"].as_str().unwrap().to_string()
    };
    let v = e.ticket().await;
    assert!(state(&v, &plain).contains("no longer read"), "{v}");
    assert_eq!(state(&v, &r), "unclear", "{v}");
    e.fake().answer_again(Call::Order);
    e.fake().answer_again(Call::OpenOrders);
    e.fake()
        .fill(&e.order(&r).client_order_id, 2.0, 50.0)
        .unwrap();
    e.ticket().await;
    assert_eq!(e.order(&r).status, "sent");
    assert_eq!(e.open_in(CASH_ACCOUNT).status, ExitStatus::On);
}

#[tokio::test]
async fn real_money_stops_off_at_the_preview_keep_none_and_the_send_is_ordinary() {
    let e = Eye::over(true).await;
    e.stops_live(false);
    let (r, v) = e
        .shown(buy_in(CASH_ACCOUNT, "10", "50", pct("2", "")))
        .await;
    let x = &v["exit"];
    assert_eq!(
        (&x["on"], &x["stop_about"], &x["joins"]),
        (&json!(false), &json!("49.00"), &Value::Null),
        "{v}"
    );
    assert_eq!(x["words"][0], "Planned only: nothing will sell for you.");
    assert!(!all_words(&v).contains("watches"), "{v}");
    assert_eq!(e.ticket().await["exits_live_on"], false);
    // On again after the Preview: what was shown is what is sent, with no stop.
    e.stops_live(true);
    assert_eq!(e.go(&r).await.1["status"], "sent");
    assert_eq!(e.count("webull_exit_plans") + e.count("webull_exits"), 0);
    // Off after the Preview: the stop shown cannot start, so nothing is sent.
    let (r, _) = e
        .shown(buy_in(CASH_ACCOUNT, "10", "50", pct("2", "")))
        .await;
    e.stops_live(false);
    let (s, v) = e.go(&r).await;
    assert!(s.is_client_error(), "{v}");
    assert_eq!(
        err(&v),
        "Stops for real money were turned off after this Preview. Preview again. Nothing was sent."
    );
    assert_eq!((e.placed().len(), e.open().len()), (1, 0));
    assert_eq!(e.order(&r).status, "not_sent");
}

/// Each switch's signature says which one it is.
#[tokio::test]
async fn no_other_switch_turns_webulls_real_money_stops_on() {
    let e = Eye::over(true).await;
    let on = |e: &Eye| web::exits::exits_live_on(&house(&e.w.app));
    assert!(on(&e));
    let own = e.w.store.wpaper_exits().exit_switch_name();
    let alpacas = e.w.store.apaper_exits().exit_switch_name();
    for other in [alpacas, "webull_live_trading", "webull_trading", ""] {
        assert_ne!(other, own);
        e.signed_as(other, true);
        assert!(!on(&e), "{other} turned them on");
    }
    e.stops_live(true);
    assert!(on(&e));
    // And Webull's own signature is no use for Alpaca's.
    let at = store::stamp(e.w.now());
    let text = engine::exits::live_switch_text(own, true, "me", &at);
    let sig = engine::seal::sign_row(e.w.dir.path(), &text).unwrap();
    let st = e.w.store.apaper_exits();
    st.set_exit_switch(true, ("me", &at, &sig), &[], "")
        .unwrap();
    assert!(!web::exits::exits_live_on(&web::alpaca_exits::house(
        &e.w.app
    )));
}

/// With the ticket's trading switch off nothing is asked, for a stop either.
#[tokio::test]
async fn trading_off_asks_webull_nothing_for_a_stop() {
    let mut e = Eye::over(false).await;
    e.filled(buy_in(CASH_ACCOUNT, "10", "50", pct("2", "")), 50.0)
        .await;
    e.ticket().await;
    e.at(48.0);
    // Off with the stop left on, as when it started after the page named what goes with it.
    let off = json!({"on": false, "ids": []});
    let (s, v) = e.w.post("/api/webull/trading", off).await;
    assert_eq!((s, &v["on"]), (StatusCode::OK, &json!(false)), "{v}");
    let before = e.requests();
    e.looks(12).await;
    let v = e.ticket().await;
    assert_eq!(e.requests(), before);
    assert_eq!(e.placed().len(), 1);
    // Its row is still said, so an open stop is never out of sight.
    assert_eq!(v["exits"][0]["account"], CASH_ACCOUNT, "{v}");
}

#[tokio::test]
async fn a_part_of_a_share_is_said_as_webull_sells_it() {
    let e = Eye::over(false).await;
    let market = |qty: &str, exit: Value| {
        e.w.spy_quote(50.0, 49.99, 50.01, 1);
        json!({"symbol": "SPY", "side": "buy", "order_type": "market", "qty": qty,
            "account_id": CASH_ACCOUNT, "exit": exit})
    };
    e.at(50.0);
    // Worth $5 or more at the stop: it all sells in the regular session.
    let (_, v) = e.shown(market("0.5", pct("2", ""))).await;
    assert!(!all_words(&v).contains("a part of a share"), "{v}");
    // Worth $5 now, and less at the stop. It is still bought: this is only said.
    let (r, v) = e.shown(market("0.101", pct("2", ""))).await;
    let words = all_words(&v);
    assert!(
        words.contains("Webull sells a part of a share only from $5. At your stop 0.101 of a share is about $4.94, so it is not sold."),
        "{words}"
    );
    assert_eq!(e.go(&r).await.1["status"], "sent");
    let cid = e.order(&r).client_order_id;
    e.fake().move_to(&cid, "CANCELLED").unwrap();
    e.ticket().await;
    assert!(e.open().is_empty(), "{:?}", e.open());

    e.filled(buy_in(CASH_ACCOUNT, "10", "50", pct("2", "")), 50.0)
        .await;
    e.ticket().await;
    let (_, v) = e.shown(market("0.5", pct("2", ""))).await;
    let words = all_words(&v);
    assert!(
        words.contains("Webull sells a part of a share only in the regular session. After hours your stop sells the whole shares, and 0.5 of a share is left."),
        "{words}"
    );
    assert!(!words.contains("waits for 9:30"), "{words}");

    // With a target: the part it leaves is the stop's, where the stop can sell it.
    let not = "A part of a share left over is not covered then.";
    let (_, v) = e.shown(market("0.5", pct("2", "4"))).await;
    let words = all_words(&v);
    assert!(
        words.contains("The target sells whole shares only. In the regular session your stop still covers the part left over. After hours it is left and no longer watched."),
        "{words}"
    );
    assert!(!words.contains(not), "{words}");
    for (qty, exit) in [("0.101", pct("2", "4")), ("0.5", pct("", "4"))] {
        let mut b = market(qty, exit);
        b["stop_price"] = json!("45");
        let (_, v) = e.shown(b).await;
        let words = all_words(&v);
        assert!(words.contains(not), "{words}");
        assert!(!words.contains("still covers"), "{words}");
    }
}

#[tokio::test]
async fn a_stop_goes_only_with_a_stock_buy_and_a_refused_buy_ends_it() {
    let e = Eye::over(false).await;
    e.fake().hold(CASH_ACCOUNT, "SPY", 10.0, 50.0);
    let mut b = sell_in(CASH_ACCOUNT, "5");
    b["exit"] = pct("2", "");
    let only = "A stop and target go only with a stock BUY that opens or adds. Nothing was held.";
    assert_eq!(e.refused(b).await, only);
    let b = buy_in(CASH_ACCOUNT, "5", "50", json!({}));
    assert!(e.refused(b).await.contains("Set a stop"));
    assert_eq!(e.count("webull_exit_plans"), 0);
    let (r, _) = e.shown(buy_in(CASH_ACCOUNT, "5", "50", pct("2", ""))).await;
    e.fake()
        .next_place(NextPlace::Refuse(400, "not today".into()));
    let (_, v) = e.go(&r).await;
    assert_ne!(v["status"], "sent", "{v}");
    assert!(e.open().is_empty(), "{:?}", e.open());
    assert_eq!(e.ticket().await["exits"][0]["status"], "ended");
}

const ORDERS_LIST: &str = "/trading/orders/open-orders/list";
const POSITIONS_LIST: &str = "/trading/assets/positions/list";
const ONE_ORDER: &str = "/trading/orders/get";

impl Eye {
    fn mode(&self) -> webull::Mode {
        if self.live {
            webull::Mode::Live
        } else {
            webull::Mode::Paper
        }
    }

    /// The program's own pace for Webull from here on, as it is while it runs.
    fn paced(&self) -> webull::TestPace {
        let (mode, pace) = (self.mode(), webull::TestPace::default());
        let (t, kept): (Arc<dyn webull::Transport>, _) = (self.peek().clone(), pace.clone());
        let make: web::webull_ticket::Maker =
            Arc::new(move |k| webull::Client::with_mode_paced(mode, k, t.clone(), &kept));
        match self.live {
            true => self.w.app.webull.use_live_client(make),
            false => self.w.app.webull.use_client(make),
        }
        pace
    }

    fn asked(&self, path: &str) -> usize {
        let sent = self.fake().sent.lock().unwrap();
        sent.iter().filter(|s| s.url.contains(path)).count()
    }
}

#[tokio::test]
async fn with_no_open_stop_webull_is_asked_nothing() {
    for live in [false, true] {
        let mut e = Eye::over(live).await;
        e.fake().hold(CASH_ACCOUNT, "SPY", 10.0, 50.0);
        e.sent(sell_in(CASH_ACCOUNT, "5")).await;
        e.at(10.0);
        let before = e.requests();
        e.looks(50).await;
        assert_eq!(e.requests(), before);
    }
}

/// The account whole once a minute, and between that only the order that works.
#[tokio::test]
async fn a_working_order_is_followed_by_reading_it_alone() {
    for live in [false, true] {
        let mut e = Eye::over(live).await;
        let o = e
            .sent(buy_in(MARGIN_ACCOUNT, "10", "50", pct("2", "")))
            .await;
        e.at(50.0);
        e.looks(1).await;
        let lists = |e: &Eye| (e.asked(ORDERS_LIST), e.asked(POSITIONS_LIST));
        let (before, alone) = (lists(&e), e.asked(ONE_ORDER));
        e.looks(10).await;
        assert_eq!(lists(&e), before);
        let reads = e.asked(ONE_ORDER) - alone;
        assert!((4..=6).contains(&reads), "{reads} in half a minute");
        e.fake().fill(&o.client_order_id, 10.0, 50.0).unwrap();
        e.looks(2).await;
        assert_eq!(e.open_in(MARGIN_ACCOUNT).status, ExitStatus::On);
        // Nothing works now: the account alone, once a minute.
        let alone = e.asked(ONE_ORDER);
        e.looks(40).await;
        assert_eq!(e.asked(ONE_ORDER), alone);
        assert_eq!(lists(&e), (before.0 + 2, before.1 + 2));
    }
}

/// Room used a moment ago makes a sale wait its turn: it does not fail, and is not tried later.
#[tokio::test]
async fn a_stops_sale_waits_for_its_turn_in_the_pace() {
    for (live, by_hand) in [(false, false), (true, true)] {
        let mut e = Eye::over(live).await;
        e.filled(buy_in(CASH_ACCOUNT, "10", "50", pct("2", "")), 50.0)
            .await;
        e.ticket().await;
        let mut sold = vec!["10"];
        if by_hand {
            e.sent(sell_in(CASH_ACCOUNT, "6")).await;
            e.fake().cancels(Cancels::AfterReads(1));
            sold.insert(0, "6");
        }
        let (pace, mode) = (e.paced(), e.mode());
        for call in [
            Call::OpenOrders,
            Call::Positions,
            Call::Order,
            Call::Cancel,
            Call::Place,
        ] {
            pace.main_used(mode, call, 1, Duration::ZERO);
        }
        let started = std::time::Instant::now();
        e.at(48.9);
        e.looks(2).await;
        assert_eq!(e.sells(), sold, "{:?}", e.w.msgs.sent());
        assert!(started.elapsed() >= Duration::from_secs(1));
        assert_eq!(e.open_in(CASH_ACCOUNT).sales.len(), 1);
    }
}

/// The whole minute used up: nothing goes, it is tried again, and it never counts as refused.
#[tokio::test]
async fn a_sale_with_no_room_in_the_minute_is_tried_until_there_is() {
    let mut e = Eye::over(true).await;
    e.filled(buy_in(CASH_ACCOUNT, "10", "50", pct("2", "")), 50.0)
        .await;
    e.ticket().await;
    let id = e.open_in(CASH_ACCOUNT).id;
    let pace = e.paced();
    pace.main_used(e.mode(), Call::Place, 60, Duration::from_secs(5));
    e.at(48.9);
    e.looks(10).await;
    assert!(e.sells().is_empty());
    let row = e.row(id);
    assert_eq!(row.status, ExitStatus::Selling, "{:?}", e.w.msgs.sent());
    assert!(row.sales.len() >= 3, "{:?}", row.sales);
    // The minute is over.
    e.paced();
    e.looks(5).await;
    assert_eq!(e.sells(), ["10"], "{:?}", e.w.msgs.sent());
}
