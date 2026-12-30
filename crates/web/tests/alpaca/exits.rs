//! The stops and targets this server watches, over the fake Alpaca and made-up prices.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Utc};
use store::alpaca::{AlpacaAnswer, Book, NewAlpacaOrder};
use store::alpaca_exits::ExitStart;
use store::exits::{ExitAsk, ExitLeg, ExitMoved, ExitPlan, ExitRow, ExitStatus, FLOOR_PCT_DEFAULT};
use web::alpaca_exits::house;
use web::exits::{Source, Watcher, look_for_tests};

use super::*;

mod bots;
mod hand;
mod routes;

type Raw = Arc<dyn Fn(i64) -> Value + Send + Sync>;
type Prices = Arc<Mutex<HashMap<(Source, String), Raw>>>;
type Asked = Arc<Mutex<Vec<(Source, Vec<String>)>>>;

/// The app, its prices and its watcher, whose looks are three seconds apart.
struct Eye {
    w: World,
    live: bool,
    prices: Prices,
    asked: Asked,
    watcher: Watcher,
    key: String,
}

fn iso(ms: i64) -> Value {
    json!(
        DateTime::<Utc>::from_timestamp_millis(ms)
            .unwrap()
            .to_rfc3339()
    )
}

/// Alpaca's row: a bid and an ask of `age` seconds ago.
fn quoted(bid: f64, ask: f64, age: i64) -> Raw {
    Arc::new(move |now| json!({"latestQuote": {"bp": bid, "ap": ask, "t": iso(now - age * 1000)}}))
}

/// One trade, made at `at` and never again.
fn traded(price: f64, at: i64) -> Raw {
    Arc::new(move |_| json!({"latestTrade": {"p": price, "t": iso(at)}}))
}

fn leg(kind: &str, value: &str) -> Option<ExitLeg> {
    Some(ExitLeg {
        kind: kind.into(),
        value: value.into(),
    })
}

fn plan(stop: &str, target: &str) -> ExitPlan {
    let price = |p: &str| (!p.is_empty()).then(|| leg("price", p)).flatten();
    ExitPlan {
        stop: price(stop),
        target: price(target),
        sale: "market".into(),
        no_lower: None,
        floor_pct: FLOOR_PCT_DEFAULT,
    }
}

fn at_ny(day: u32, h: u32, m: u32, s: u32) -> DateTime<Utc> {
    calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, day).unwrap(), h, m) + secs(s as i64)
}

impl Eye {
    async fn new() -> Self {
        Self::over(false).await
    }

    async fn over(live: bool) -> Self {
        let w = world();
        w.ready_in(live).await;
        w.peek_of(live).cancels_end.store(true, Ordering::SeqCst);
        // The private key of the account, as a Preview that opens keeps it.
        let r = if live {
            w.live_held(buy_limit("1", "10")).await
        } else {
            w.held(buy_limit("1", "10")).await
        };
        let row = if live { w.live_row(&r) } else { w.row(&r) };
        let key = row["account_key"].as_str().unwrap().to_string();
        let e = Self {
            w,
            live,
            prices: Default::default(),
            asked: Default::default(),
            watcher: Watcher::default(),
            key,
        };
        e.wire();
        if live {
            e.stops_live(true);
        }
        e
    }

    fn wire(&self) {
        let (p, a, o) = (
            self.prices.clone(),
            self.asked.clone(),
            self.w.offset.clone(),
        );
        self.w
            .app
            .use_exit_quotes(Arc::new(move |src, syms: &[String]| {
                a.lock().unwrap().push((src, syms.to_vec()));
                let now = (at_ny(4, 10, 0, 0) + secs(o.load(Ordering::SeqCst))).timestamp_millis();
                let p = p.lock().unwrap();
                Ok(syms
                    .iter()
                    .filter_map(|s| Some((s.clone(), p.get(&(src, s.clone()))?(now))))
                    .collect())
            }));
        let none = Duration::ZERO;
        self.w.app.alpaca.use_cancel_looks(none, none);
    }

    fn restart(&mut self) {
        self.w.restart();
        self.wire();
        self.watcher = Watcher::default();
    }

    fn book(&self) -> Book {
        if self.live { Book::Live } else { Book::Paper }
    }

    fn fake(&self) -> &Arc<Fake> {
        self.w.fake_of(self.live)
    }

    /// The LIVE stops switch, signed on this server as Setup does it.
    fn stops_live(&self, on: bool) {
        let at = store::stamp(self.now());
        let text = engine::exits::live_switch_text("alpaca_exit_live", on, "me", &at);
        let sig = engine::seal::sign_row(self.w.dir.path(), &text).unwrap();
        let st = &self.w.store;
        st.apaper_exits()
            .set_exit_switch(on, ("me", &at, &sig), &[], "")
            .unwrap();
    }

    fn now(&self) -> DateTime<Utc> {
        at_ny(4, 10, 0, 0) + secs(self.w.offset.load(Ordering::SeqCst))
    }

    fn go_to(&self, t: DateTime<Utc>) {
        let from = at_ny(4, 10, 0, 0);
        self.w
            .offset
            .store((t - from).num_seconds(), Ordering::SeqCst);
    }

    fn price(&self, src: Source, sym: &str, raw: Raw) {
        self.prices.lock().unwrap().insert((src, sym.into()), raw);
    }

    /// SPY on every exchange, a cent wide, now and until it is changed.
    fn spy(&self, bid: f64) {
        self.price(Source::Sip, "SPY", quoted(bid, bid + 0.01, 0));
    }

    fn quiet(&self) {
        self.prices.lock().unwrap().clear();
    }

    async fn look(&mut self) {
        self.w.later(3);
        look_for_tests(&house(&self.w.app), &mut self.watcher).await;
    }

    async fn looks(&mut self, n: usize) {
        for _ in 0..n {
            self.look().await;
        }
    }

    /// `qty` shares held at `avg`, with `plan` started on them.
    fn held(&self, sym: &str, qty: &str, avg: f64, plan: &ExitPlan) -> i64 {
        self.fake().hold(sym, qty.parse().unwrap(), avg);
        self.start(sym, qty, avg, plan)
    }

    fn start(&self, sym: &str, qty: &str, avg: f64, plan: &ExitPlan) -> i64 {
        let st = &self.w.store;
        let r = format!("start-{sym}-{}", self.w.offset.load(Ordering::SeqCst));
        let about = format!("{avg}");
        let (now, later) = (
            store::stamp(self.now()),
            store::stamp(self.now() + secs(60)),
        );
        st.apaper_exits()
            .exit_keep(&ExitAsk {
                preview_ref: &r,
                book: self.book(),
                account_key: &self.key,
                symbol: sym,
                plan,
                about: &about,
                protect_qty: Some(qty),
                joins: None,
                created_at: &now,
                expires_at: &later,
            })
            .unwrap();
        let on = |_| true;
        let started = st.apaper_exits().exit_protect(
            self.book(),
            &r,
            &about,
            &now,
            on,
            &engine::exits::prices,
        );
        match started.unwrap() {
            Ok(row) => row.id,
            other => panic!("{other:?}"),
        }
    }

    /// A buy with a plan, sent and working at Alpaca, as the ticket will send it. Its row and its
    /// id at Alpaca.
    async fn bought(&self, qty: &str, limit: &str, plan: &ExitPlan) -> (i64, String) {
        let st = &self.w.store;
        let r = self.w.held(buy_limit(qty, limit)).await;
        let row = self.w.row(&r);
        let now = store::stamp(self.now());
        st.apaper_exits()
            .exit_keep(&ExitAsk {
                preview_ref: &r,
                book: Book::Paper,
                account_key: &self.key,
                symbol: "SPY",
                plan,
                about: limit,
                protect_qty: None,
                joins: None,
                created_at: &now,
                expires_at: row["expires_at"].as_str().unwrap(),
            })
            .unwrap();
        let took = st.apaper_exit_take(
            Book::Paper,
            &r,
            &now,
            |_| true,
            None,
            None,
            None,
            |_| true,
            &engine::exits::prices,
        );
        let ExitStart::Started(order, exit) = took.unwrap() else {
            panic!("the buy was not taken");
        };
        let id = self.outside(&order.client_order_id, "SPY", "buy", qty, Some(limit));
        let a = AlpacaAnswer {
            status: "sent",
            alpaca_id: Some(&id),
            state: Some("accepted"),
            filled_qty: Some("0"),
            filled_avg_price: None,
            answer: "",
        };
        st.apaper_answer(Book::Paper, order.id, &a, &now).unwrap();
        (exit.id, id)
    }

    /// An order put at Alpaca past this program's own way. Its id there.
    fn outside(&self, cid: &str, sym: &str, side: &str, qty: &str, limit: Option<&str>) -> String {
        let b = json!({"client_order_id": cid, "symbol": sym, "side": side, "qty": qty,
            "type": if limit.is_some() { "limit" } else { "market" }, "limit_price": limit,
            "time_in_force": "day"});
        self.fake().put(b);
        self.fake().id_of(cid).unwrap()
    }

    fn row(&self, id: i64) -> ExitRow {
        self.w.store.apaper_exits().exit_row(id).unwrap().unwrap()
    }

    fn status(&self, id: i64) -> ExitStatus {
        self.row(id).status
    }

    fn json(&self, id: i64) -> Value {
        let rows = web::exits::exit_rows_json(&house(&self.w.app), self.book()).unwrap();
        rows.into_iter().find(|r| r["id"] == id).unwrap()
    }

    /// Every order this program has sent, as sent, the oldest first.
    fn sold(&self) -> Vec<Value> {
        let sent = self.fake().sent.lock().unwrap();
        sent.iter()
            .filter(|s| s.method == "POST" && s.url.contains("/v2/orders"))
            .map(|s| serde_json::from_str(s.body.as_deref().unwrap()).unwrap())
            .collect()
    }

    /// The last sale's id at Alpaca, with its size and limit.
    fn last(&self) -> (String, String, Option<String>) {
        let b = self.sold().pop().expect("no sale was sent");
        assert_eq!(b["side"], "sell", "{b}");
        let id = self.fake().id_of(b["client_order_id"].as_str().unwrap());
        (
            id.unwrap(),
            b["qty"].as_str().unwrap().to_string(),
            b["limit_price"].as_str().map(str::to_string),
        )
    }

    /// Waits for the sale number `n`, begun by its owner and not by a look.
    async fn until_sold(&self, n: usize) {
        for _ in 0..200 {
            if self.sold().len() >= n {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("no sale number {n}: {:?}", self.w.msgs.sent());
    }

    /// Looks until the row is over: its sale is a job of its own, and a look that comes before that
    /// job has ended leaves the row alone.
    async fn until_over(&mut self, id: i64) {
        for _ in 0..200 {
            self.look().await;
            if self.status(id) != ExitStatus::Selling {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("still selling: {:?}", self.row(id));
    }

    fn told(&self, part: &str) -> usize {
        let sent = self.w.msgs.sent();
        sent.iter().filter(|t| t.contains(part)).count()
    }

    /// Never more on sale, and possibly on sale, than the account holds.
    fn never_over(&self, sym: &str, held: f64) {
        let mut open = 0.0;
        for o in self.fake().open_now() {
            if o["symbol"] == sym && o["side"] == "sell" {
                let n = |k: &str| o[k].as_str().unwrap().parse::<f64>().unwrap();
                open += n("qty") - n("filled_qty");
            }
        }
        assert!(open <= held + 1e-9, "{open} on sale of {held}");
    }

    fn halts(&self, rows: &[(&str, &str)]) {
        self.halts_from("09:31:00", rows);
    }

    /// The same, of halts that began at `from`.
    fn halts_from(&self, from: &str, rows: &[(&str, &str)]) {
        let feed = news::FEEDS.iter().find(|f| f.code == "NASDAQ-HALTS");
        // An empty list is not read as one, so another stock is always on it.
        let all: String = rows
            .iter()
            .chain(&[("ZZZZ", "")])
            .map(|(sym, trades)| {
                format!(
                    "<item><title>{sym}</title><ndaq:HaltDate>12/04/2026</ndaq:HaltDate>\
                     <ndaq:HaltTime>{from}.000</ndaq:HaltTime><ndaq:IssueSymbol>{sym}</ndaq:IssueSymbol>\
                     <ndaq:IssueName>X</ndaq:IssueName><ndaq:Market>NASDAQ</ndaq:Market>\
                     <ndaq:ReasonCode>LUDP</ndaq:ReasonCode><ndaq:ResumptionDate>12/04/2026</ndaq:ResumptionDate>\
                     <ndaq:ResumptionQuoteTime>{trades}</ndaq:ResumptionQuoteTime>\
                     <ndaq:ResumptionTradeTime>{trades}</ndaq:ResumptionTradeTime></item>"
                )
            })
            .collect();
        let xml = format!(
            "<rss version=\"2.0\" xmlns:ndaq=\"http://www.nasdaqtrader.com/\"><channel>\
             <pubDate>Fri, 04 Dec 2026 14:34:00 GMT</pubDate><ndaq:numItems>{}</ndaq:numItems>{all}</channel></rss>",
            rows.len() + 1
        );
        let mut list = news::parse_halts(feed.unwrap(), &xml, false).unwrap();
        list.made_at = self.now();
        web::halts::list_for_tests(&self.w.app, list);
    }
}

#[tokio::test]
async fn a_stop_that_is_hit_sells_at_the_market_and_says_what_came_of_it() {
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.70", "10.60"));
    e.spy(9.9);
    e.looks(3).await;
    let v = e.json(id);
    assert_eq!(
        (&v["watch"], &v["bid"]),
        (&json!("yes"), &json!("9.90")),
        "{v}"
    );
    assert_eq!(
        v["watch_words"],
        "Watched by your server. The halt list could not be read."
    );
    assert_eq!(v["src"], "Alpaca (all exchanges)");
    e.spy(9.65);
    e.look().await;
    assert!(e.sold().is_empty(), "one reading sold");
    e.look().await;
    assert_eq!(e.status(id), ExitStatus::Selling);
    let b = e.sold().pop().unwrap();
    assert_eq!(
        (&b["type"], &b["qty"], &b["side"]),
        (&json!("market"), &json!("100"), &json!("sell"))
    );
    assert_eq!(b["time_in_force"], "day");
    let v = e.json(id);
    assert_eq!(
        v["selling"],
        json!({"kind": "stop", "qty": "100", "price": null}),
        "{v}"
    );
    assert_eq!(
        e.told("Alpaca paper, SPY: Stop 9.70 hit: 9.65 at 10:00 am. Selling 100 shares."),
        1
    );
    let (order, _, _) = e.last();
    e.fake().fill(&order, 100.0, 9.55).unwrap();
    e.w.later(3);
    e.look().await;
    e.look().await;
    assert_eq!(e.status(id), ExitStatus::Sold);
    let said = "Sold 100 shares at 9.55 for $955.00, $45.00 less than you paid.";
    assert_eq!(e.told(said), 1, "{:?}", e.w.msgs.sent());
    assert!(e.json(id)["words"].as_str().unwrap().contains(said));
    e.looks(3).await;
    assert_eq!(e.sold().len(), 1);
}

#[tokio::test]
async fn nothing_but_two_good_prices_of_now_sells() {
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.70", ""));
    let ms = |e: &Eye| e.now().timestamp_millis();
    // Under for one look only.
    for bid in [9.65, 9.8, 9.65, 9.8] {
        e.spy(bid);
        e.look().await;
    }
    // Too old, by its own time.
    e.price(Source::Sip, "SPY", quoted(9.0, 9.01, 16));
    e.looks(4).await;
    assert_eq!(
        e.told("is under your stop of 9.70, but it is too old to sell by"),
        1
    );
    assert!(
        e.json(id)["words"]
            .as_str()
            .unwrap()
            .contains("use Sell now")
    );
    // A bid far under its ask, with nobody trading there.
    e.price(Source::Sip, "SPY", quoted(5.0, 9.9, 0));
    e.looks(4).await;
    // One exchange alone, and a delayed Schwab.
    e.quiet();
    e.price(Source::Iex, "SPY", quoted(9.0, 9.01, 0));
    let late: Raw = Arc::new(|now| {
        json!({"bid": 9.0, "ask": 9.01, "quote_time": now, "last": 9.0, "trade_time": now,
            "realtime": false})
    });
    e.price(Source::Schwab, "SPY", late);
    e.looks(4).await;
    // One trade, however often it is seen.
    e.quiet();
    e.price(Source::Sip, "SPY", traded(9.6, ms(&e) + 3000));
    e.looks(4).await;
    assert_eq!(
        e.told("Only one trade at 9.60, under your stop. Waiting for a second."),
        1
    );
    assert_eq!(
        e.json(id)["words"],
        "Only one trade at 9.60, under your stop. Waiting for a second."
    );
    assert!(e.sold().is_empty(), "{:?}", e.sold());
    assert_eq!(e.status(id), ExitStatus::On);
    // Webull's price when Alpaca's own feed says nothing.
    e.quiet();
    let webull: Raw =
        Arc::new(|now| json!({"symbol": "SPY", "bid": 9.6, "ask": 9.61, "quote_time_ms": now}));
    e.price(Source::Webull, "SPY", webull);
    e.looks(2).await;
    assert_eq!(e.sold().len(), 1);
}

#[tokio::test]
async fn at_night_only_quotes_of_now_count_and_never_the_late_trades_or_a_day_bid() {
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.70", ""));
    e.go_to(at_ny(23, 21, 30, 0));
    let mixed: Raw = Arc::new(|now| {
        json!({"latestQuote": {"bp": 9.6, "ap": 9.61, "t": iso(now - 61_000)},
            "latestTrade": {"p": 9.5, "t": iso(now)}})
    });
    e.price(Source::Overnight, "SPY", mixed);
    let day: Raw = Arc::new(|now| {
        json!({"symbol": "SPY", "bid": 9.0, "ask": 9.01, "quote_time_ms": now, "last": 9.0,
            "last_trade_ms": now, "overnight_bid": 9.0})
    });
    e.price(Source::Webull, "SPY", day);
    e.looks(25).await;
    assert!(e.sold().is_empty());
    assert_eq!(e.json(id)["watch"], "not_checked");
    assert_eq!(
        e.told("NOT checked since 9:30 pm"),
        1,
        "{:?}",
        e.w.msgs.sent()
    );
    let order: Vec<Source> = e
        .asked
        .lock()
        .unwrap()
        .iter()
        .map(|a| a.0)
        .take(4)
        .collect();
    assert_eq!(
        order,
        [
            Source::Sip,
            Source::Overnight,
            Source::Webull,
            Source::Schwab
        ]
    );
    // Its bid of now sells, at a limit, by an order that goes overnight.
    e.price(Source::Overnight, "SPY", quoted(9.6, 9.61, 5));
    e.look().await;
    assert_eq!(e.told("prices are back after 9:30 pm"), 1);
    e.looks(3).await;
    assert!(
        e.sold().is_empty(),
        "two readings at night are ten seconds apart"
    );
    e.look().await;
    let b = e.sold().pop().unwrap();
    assert_eq!(
        (&b["type"], &b["limit_price"]),
        (&json!("limit"), &json!("9.50")),
        "{b}"
    );
    assert_eq!(b["extended_hours"], true);
}

#[tokio::test]
async fn a_target_sells_at_its_price_and_goes_back_to_being_watched_when_it_does_not_fill() {
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.70", "10.60"));
    e.spy(10.6);
    e.look().await;
    let (order, qty, limit) = e.last();
    assert_eq!((qty.as_str(), limit.as_deref()), ("100", Some("10.60")));
    assert_eq!(e.status(id), ExitStatus::Selling);
    e.fake().fill(&order, 30.0, 10.6).unwrap();
    e.spy(10.4);
    e.looks(5).await;
    let r = e.row(id);
    assert_eq!((r.status, r.qty.as_str()), (ExitStatus::On, "70"), "{r:?}");
    let sold = "The target sold 30 of 100 shares at 10.60. 70 left, still watched.";
    assert_eq!((r.detail.as_str(), e.told(sold)), (sold, 1));
    assert_eq!(e.fake().order(&order).unwrap()["status"], "canceled");
    assert_eq!(e.sold().len(), 1);
    e.spy(10.7);
    e.look().await;
    let (order, qty, _) = e.last();
    assert_eq!(qty, "70");
    e.fake().fill(&order, 70.0, 10.65).unwrap();
    e.looks(3).await;
    assert_eq!(e.status(id), ExitStatus::Sold);
    assert_eq!(
        e.told("Sold 100 shares at 10.64 for $1,063.50, $63.50 more than you paid."),
        1,
        "{:?}",
        e.w.msgs.sent()
    );
}

/// The target's sale rests when the price falls to the stop: it is cancelled, seen over, and what
/// it filled is counted, before the stop sells the rest.
#[tokio::test]
async fn a_resting_target_is_over_and_counted_before_the_stop_sells() {
    for live in [false, true] {
        let mut e = Eye::over(live).await;
        let id = e.held("SPY", "100", 10.0, &plan("9.70", "10.60"));
        e.spy(10.6);
        e.look().await;
        let (target, _, _) = e.last();
        // Alpaca takes the cancel and does not end the order yet.
        e.w.peek_of(live).cancels_end.store(false, Ordering::SeqCst);
        e.spy(9.6);
        e.looks(3).await;
        assert_eq!(e.fake().order(&target).unwrap()["status"], "pending_cancel");
        assert_eq!(e.sold().len(), 1, "the stop sold beside the target");
        let r = e.row(id);
        assert_eq!(r.status, ExitStatus::Selling);
        // It fills some more on its way out.
        e.fake().fill(&target, 40.0, 10.6).unwrap();
        e.fake().move_to(&target, "canceled").unwrap();
        e.looks(2).await;
        assert_eq!(e.sold().len(), 2, "{:?}", e.w.msgs.sent());
        let (stop, qty, limit) = e.last();
        assert_eq!((qty.as_str(), limit), ("60", None));
        e.never_over("SPY", 60.0);
        e.fake().fill(&stop, 60.0, 9.6).unwrap();
        e.looks(3).await;
        assert_eq!(e.status(id), ExitStatus::Sold);
        assert!(e.fake().open_now().is_empty());
        // Both hits are told, each once.
        for said in ["Target 10.60 hit", "Stop 9.70 hit"] {
            let n = e.told(&format!("{said}: "));
            assert!(n >= 1, "{said}: {:?}", e.w.msgs.sent());
        }
        assert_eq!(e.told("Selling 60 shares."), 1, "{:?}", e.w.msgs.sent());
        let sold = "The target sold 40 of 100 shares at 10.60. 60 left.";
        assert_eq!(e.told(sold), 1, "{:?}", e.w.msgs.sent());
        for not in ["did not fill", "Not all sold"] {
            assert_eq!(e.told(not), 0, "{:?}", e.w.msgs.sent());
        }
    }
}

#[tokio::test]
async fn a_target_that_fills_as_it_is_cancelled_leaves_the_stop_nothing_to_sell() {
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.70", "10.60"));
    e.spy(10.6);
    e.look().await;
    let (target, _, _) = e.last();
    let (f, t) = (e.fake().clone(), target.clone());
    let hook: Hook = Box::new(move || f.fill(&t, 100.0, 10.6).unwrap());
    *e.w.peek.on_call.lock().unwrap() = Some(("DELETE", "/v2/orders/", hook));
    e.spy(9.6);
    e.looks(4).await;
    assert_eq!(e.sold().len(), 1);
    assert_eq!(e.status(id), ExitStatus::Sold);
    assert_eq!(e.told("NOT sold"), 0, "{:?}", e.w.msgs.sent());
}

#[tokio::test]
async fn a_buy_part_filled_when_its_stop_is_hit_is_cancelled_first() {
    let mut e = Eye::new().await;
    let (id, buy) = e.bought("100", "10", &plan("9.70", "")).await;
    e.spy(10.0);
    e.looks(3).await;
    assert_eq!(e.status(id), ExitStatus::Waiting);
    e.fake().fill(&buy, 40.0, 10.0).unwrap();
    e.looks(3).await;
    let r = e.row(id);
    assert_eq!((r.status, r.qty.as_str()), (ExitStatus::On, "40"));
    // Ten more fill as the cancel is on its way.
    let (f, b) = (e.fake().clone(), buy.clone());
    let hook: Hook = Box::new(move || f.fill(&b, 10.0, 9.7).unwrap());
    *e.w.peek.on_call.lock().unwrap() = Some(("DELETE", "/v2/orders/", hook));
    e.spy(9.6);
    e.looks(2).await;
    assert_eq!(e.fake().order(&buy).unwrap()["status"], "canceled");
    let (stop, qty, _) = e.last();
    assert_eq!(qty, "50");
    e.fake().fill(&stop, 50.0, 9.6).unwrap();
    e.looks(3).await;
    assert_eq!(e.status(id), ExitStatus::Sold);
    assert!(e.fake().open_now().is_empty());
}

#[tokio::test]
async fn a_buy_that_never_fills_ends_and_one_changed_at_alpaca_needs_its_owner() {
    let mut e = Eye::new().await;
    let (id, buy) = e.bought("100", "10", &plan("9.70", "")).await;
    e.fake().move_to(&buy, "canceled").unwrap();
    e.looks(3).await;
    assert_eq!(e.status(id), ExitStatus::Ended);
    let (id, buy) = e.bought("50", "10", &plan("9.70", "")).await;
    e.fake().move_to(&buy, "replaced").unwrap();
    e.looks(3).await;
    assert_eq!(e.status(id), ExitStatus::NeedsYou);
    assert_eq!(
        e.told("You changed this buy outside JZ Terminal"),
        1,
        "{:?}",
        e.w.msgs.sent()
    );
}

#[tokio::test]
async fn the_owners_resting_sell_makes_way_and_an_outside_one_does_not() {
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.70", ""));
    let rest = json!({"symbol": "SPY", "side": "sell", "order_type": "limit", "qty": "60", "limit_price": "11"});
    let r = e.w.held(rest).await;
    assert_eq!(e.w.send(&r).await.1["status"], "sent");
    let (mine, _, _) = e.last();
    let theirs = e.outside("phone-1", "SPY", "sell", "30", Some("12"));
    // An unsent Preview holds nothing back.
    e.w.preview(sell("10")).await;
    e.spy(9.6);
    e.looks(2).await;
    assert_eq!(e.fake().order(&mine).unwrap()["status"], "canceled");
    assert_eq!(e.fake().order(&theirs).unwrap()["status"], "accepted");
    assert_eq!(
        e.last().1,
        "70",
        "all that is held but the outside order's 30"
    );
    e.never_over("SPY", 100.0);
    assert_eq!(
        e.told("cancelled your sell order for 60 shares at 11"),
        1,
        "{:?}",
        e.w.msgs.sent()
    );
    assert_eq!(
        e.told("30 shares not sold: an order made outside JZ Terminal holds them."),
        1
    );
    assert_eq!(e.status(id), ExitStatus::Selling);
}

#[tokio::test]
async fn a_manual_close_and_a_stop_never_both_sell_the_same_shares() {
    // The Close is on its way when the stop is hit.
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.70", ""));
    e.spy(9.6);
    e.look().await;
    let r = e.w.held(sell("100")).await;
    let (entered, release) = e.w.pause_next("POST", "/v2/orders");
    let app = e.w.app.clone();
    let mut w = std::mem::take(&mut e.watcher);
    e.w.later(3);
    let send = e.w.send(&r);
    let race = async {
        entered.await.unwrap();
        let stop = tokio::spawn(async move {
            look_for_tests(&house(&app), &mut w).await;
            w
        });
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(e.fake().orders_kept(), 0);
        release.send(()).unwrap();
        stop.await.unwrap()
    };
    let ((_, sent), w) = tokio::join!(send, race);
    e.watcher = w;
    assert_eq!(sent["status"], "sent", "{sent}");
    e.never_over("SPY", 100.0);
    let open = e.fake().open_now();
    assert_eq!(open.len(), 1, "{open:?}");
    let left = open[0]["id"].as_str().unwrap();
    e.fake().fill(left, 100.0, 9.6).unwrap();
    e.w.later(60);
    e.looks(6).await;
    e.w.later(60);
    e.looks(3).await;
    assert!(!e.status(id).open(), "{:?}", e.row(id));
    assert!(e.fake().open_now().is_empty());

    // The stop is on its way when Close is pressed.
    let mut e = Eye::new().await;
    e.held("SPY", "100", 10.0, &plan("9.70", ""));
    e.spy(9.6);
    e.looks(2).await;
    assert_eq!(e.sold().len(), 1);
    let (s, v) = e.w.preview(sell("100")).await;
    if s == StatusCode::OK {
        let (_, v) = e.w.send(v["ref"].as_str().unwrap()).await;
        assert_ne!(v["status"], "sent", "{v}");
    }
    assert_eq!(e.sold().len(), 1);
    e.never_over("SPY", 100.0);
}

/// Sold by hand and filled, the positions still showing every share: a stop on half of them is hit
/// and sells only what is really left, one sale at a time, and nothing more once that is filled.
#[tokio::test]
async fn a_stop_hit_before_the_positions_show_a_hand_sale_sells_only_what_is_left() {
    for live in [false, true] {
        for (hand, left) in [
            (vec!["150"], 50.0),
            (vec!["50", "120"], 30.0),
            (vec!["200"], 0.0),
        ] {
            let mut e = Eye::over(live).await;
            e.fake().hold("SPY", 200.0, 10.0);
            e.start("SPY", "100", 10.0, &plan("9.70", ""));
            e.spy(9.9);
            e.look().await;
            e.fake().positions_behind(true);
            for q in &hand {
                let r = e.w.held_in(live, sell(q)).await;
                let (_, v) = e.w.send_in(live, &r).await;
                assert_eq!(v["status"], "sent", "{live} {hand:?}: {v}");
                let (id, ..) = e.last();
                e.fake().fill(&id, q.parse().unwrap(), 9.9).unwrap();
            }
            assert_eq!(e.fake().held_now("SPY"), left, "{live} {hand:?}");
            e.spy(9.6);
            // Unfilled for a while: ended and sent again, never two at once.
            for _ in 0..12 {
                e.look().await;
                let open = e.fake().open_now();
                assert!(open.len() <= 1, "{live} {hand:?}: {open:?}");
            }
            let stops = e.sold().split_off(hand.len());
            let whole = stops
                .iter()
                .all(|b| b["qty"].as_str().unwrap().parse() == Ok(left));
            assert!(whole, "{live} {hand:?}: {stops:?}");
            assert_eq!(stops.is_empty(), left == 0.0, "{live} {hand:?}: {stops:?}");
            for o in e.fake().open_now() {
                e.fake().fill(o["id"].as_str().unwrap(), left, 9.6).unwrap();
            }
            assert_eq!(e.fake().held_now("SPY"), 0.0, "{live} {hand:?}");
            let n = e.sold().len();
            e.looks(12).await;
            assert_eq!(e.sold().len(), n, "{live} {hand:?}: {:?}", e.w.msgs.sent());
        }
    }
}

#[tokio::test]
async fn two_stocks_hit_in_one_look_both_sell() {
    let mut e = Eye::new().await;
    let a = e.held("SPY", "100", 10.0, &plan("9.70", ""));
    let b = e.held("AMD", "20", 50.0, &plan("48", ""));
    e.spy(9.6);
    e.price(Source::Sip, "AMD", quoted(47.0, 47.01, 0));
    e.looks(2).await;
    let of: HashSet<String> = e
        .sold()
        .iter()
        .map(|b| b["symbol"].as_str().unwrap().into())
        .collect();
    assert_eq!(of, HashSet::from(["SPY".into(), "AMD".into()]));
    let asked = e.asked.lock().unwrap().clone();
    assert!(
        asked.iter().all(|(_, s)| s.len() == 2),
        "one read asks for both: {asked:?}"
    );
    assert_eq!(
        (e.status(a), e.status(b)),
        (ExitStatus::Selling, ExitStatus::Selling)
    );
}

#[tokio::test]
async fn two_refusals_need_the_owner_and_one_does_not() {
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.70", ""));
    for why in ["no first", "no second"] {
        e.fake().next_place(NextPlace::Refuse(403, why.into()));
    }
    e.spy(9.6);
    e.looks(2).await;
    assert_eq!((e.status(id), e.sold().len()), (ExitStatus::Selling, 1));
    e.looks(5).await;
    assert_eq!((e.status(id), e.sold().len()), (ExitStatus::NeedsYou, 2));
    let v = e.json(id);
    assert!(v["words"].as_str().unwrap().contains("no second"), "{v}");
    assert_eq!(v["watch"], "not_checked");
    assert_eq!(
        e.told("NEEDS YOU. Alpaca refused the sale twice."),
        1,
        "{:?}",
        e.w.msgs.sent()
    );
    e.looks(5).await;
    e.restart();
    e.looks(5).await;
    assert_eq!(e.sold().len(), 2);
    assert_eq!(e.told("NEEDS YOU"), 0, "told again after a restart");
    // A target too, and one Alpaca took and then turned down counts as a refusal.
    let t = e.held("AMD", "20", 50.0, &plan("", "55"));
    e.price(Source::Sip, "AMD", quoted(55.0, 55.01, 0));
    e.look().await;
    let (order, _, _) = e.last();
    e.fake().move_to(&order, "rejected").unwrap();
    e.fake()
        .next_place(NextPlace::Refuse(403, "no third".into()));
    e.looks(10).await;
    assert_eq!((e.status(t), e.sold().len()), (ExitStatus::NeedsYou, 4));
    e.quiet();
    e.spy(9.6);
    // Put back on by its owner: two new readings, then it sells.
    let row = web::exits::resume(&house(&e.w.app), id, e.row(id).version).unwrap();
    assert_eq!(row.status, ExitStatus::On);
    // The refusals before that are over: one more is not two in a row.
    e.fake()
        .next_place(NextPlace::Refuse(403, "no fifth".into()));
    e.look().await;
    assert_eq!(e.sold().len(), 4);
    e.look().await;
    assert_eq!(e.sold().len(), 5);
    e.look().await;
    assert_eq!(e.status(id), ExitStatus::Selling);
    e.looks(4).await;
    assert_eq!((e.status(id), e.sold().len()), (ExitStatus::Selling, 6));
}

/// A price that comes and goes while a sale rests: each reason is told, whichever came first.
#[tokio::test]
async fn a_look_with_no_price_hides_neither_the_floor_nor_the_late_lines() {
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.60", ""));
    e.go_to(at_ny(4, 17, 0, 0));
    e.spy(9.5);
    e.looks(5).await;
    assert_eq!(e.sold().len(), 1);
    e.quiet();
    e.looks(4).await;
    assert_eq!(e.told("No fresh price"), 1, "{:?}", e.w.msgs.sent());
    assert_eq!(e.told("Not all sold yet"), 1, "{:?}", e.w.msgs.sent());
    e.spy(8.4);
    e.looks(3).await;
    let floor = "SPY is 8.40, under your floor of 8.64. Not sold.";
    assert_eq!(e.told(floor), 1, "{:?}", e.w.msgs.sent());
    // Over it again and still not sold after two minutes.
    e.spy(9.0);
    e.w.later(120);
    e.looks(3).await;
    assert_eq!(
        e.told("Not all sold after 2 minutes"),
        1,
        "{:?}",
        e.w.msgs.sent()
    );
    assert_eq!(e.status(id), ExitStatus::Selling);
}

#[tokio::test]
async fn a_cancel_that_ends_between_two_looks_lets_the_sale_go_in_the_same_try() {
    let mut e = Eye::new().await;
    e.held("SPY", "100", 10.0, &plan("9.70", "10.60"));
    e.spy(10.6);
    e.look().await;
    let (target, _, _) = e.last();
    e.w.peek.cancels_end.store(false, Ordering::SeqCst);
    let ms = Duration::from_millis;
    e.w.app.alpaca.use_cancel_looks(ms(20), ms(3000));
    let f = e.fake().clone();
    let hook: Hook = Box::new(move || {
        std::thread::spawn(move || {
            std::thread::sleep(ms(150));
            f.fill(&target, 10.0, 10.6).unwrap();
            f.move_to(&target, "canceled").unwrap();
        });
    });
    *e.w.peek.on_call.lock().unwrap() = Some(("DELETE", "/v2/orders/", hook));
    e.spy(9.6);
    e.looks(2).await;
    assert_eq!(e.sold().len(), 2, "{:?}", e.w.msgs.sent());
    assert_eq!(e.last().1, "90");
    assert_eq!(e.fake().count("DELETE"), 1);
}

/// A cancel that Alpaca does not end holds nothing else up, and is not asked for with every look.
#[tokio::test]
async fn a_cancel_that_stays_asked_for_is_not_hurried() {
    let mut e = Eye::new().await;
    e.held("SPY", "100", 10.0, &plan("9.70", "10.60"));
    e.spy(10.6);
    e.look().await;
    e.w.peek.cancels_end.store(false, Ordering::SeqCst);
    let ms = Duration::from_millis;
    e.w.app.alpaca.use_cancel_looks(ms(10), ms(50));
    // The target's own, which did not fill.
    e.looks(4).await;
    let (cancels, reads) = (e.fake().count("DELETE"), e.fake().count("GET"));
    e.looks(20).await;
    let more = e.fake().count("DELETE") - cancels;
    assert!((1..=12).contains(&more), "{more} cancels in a minute");
    // And the stop's, which waits for it.
    e.spy(9.6);
    let before = e.fake().count("DELETE");
    e.looks(20).await;
    let more = e.fake().count("DELETE") - before;
    assert!((1..=12).contains(&more), "{more} cancels in a minute");
    assert_eq!(e.sold().len(), 1);
    let reads = e.fake().count("GET") - reads;
    assert!(reads < 400, "{reads} reads in two minutes");
}

/// The owner's order fills as its cancel is asked for: it was not cancelled, and is not said to be.
#[tokio::test]
async fn an_order_that_fills_first_is_not_told_as_cancelled() {
    let mut e = Eye::new().await;
    e.held("SPY", "100", 10.0, &plan("9.70", ""));
    let rest = json!({"symbol": "SPY", "side": "sell", "order_type": "limit", "qty": "60", "limit_price": "11"});
    let r = e.w.held(rest).await;
    assert_eq!(e.w.send(&r).await.1["status"], "sent");
    let (mine, _, _) = e.last();
    let f = e.fake().clone();
    let hook: Hook = Box::new(move || f.fill(&mine, 60.0, 11.0).unwrap());
    *e.w.peek.on_call.lock().unwrap() = Some(("DELETE", "/v2/orders/", hook));
    e.spy(9.6);
    e.looks(2).await;
    assert_eq!(e.last().1, "40", "{:?}", e.w.msgs.sent());
    assert_eq!(e.told("cancelled your"), 0, "{:?}", e.w.msgs.sent());
}

#[tokio::test]
async fn a_sale_alpaca_ends_at_once_is_not_sent_again_with_every_look() {
    let mut e = Eye::new().await;
    e.held("SPY", "100", 10.0, &plan("9.70", ""));
    e.spy(9.6);
    e.look().await;
    for _ in 0..10 {
        e.look().await;
        for o in e.fake().open_now() {
            e.fake()
                .move_to(o["id"].as_str().unwrap(), "canceled")
                .unwrap();
        }
    }
    assert!(
        (2..=4).contains(&e.sold().len()),
        "{} in 30 seconds",
        e.sold().len()
    );
}

/// A sale of the owner's own whose answer was lost counts as sold in full.
#[tokio::test]
async fn shares_that_may_be_sold_already_are_not_sold_again() {
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.70", ""));
    let r = e.w.held(sell("40")).await;
    e.fake()
        .next_place(NextPlace::LostBeforeKept("cut off".into()));
    assert_eq!(e.w.send(&r).await.1["status"], "unclear");
    e.spy(9.6);
    e.looks(2).await;
    assert_eq!((e.sold().len(), e.last().1), (2, "60".into()));
    assert_eq!(e.status(id), ExitStatus::Selling);
    // And all of them.
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.70", ""));
    let r = e.w.held(sell("100")).await;
    e.fake()
        .next_place(NextPlace::LostBeforeKept("cut off".into()));
    assert_eq!(e.w.send(&r).await.1["status"], "unclear");
    e.spy(9.6);
    e.looks(12).await;
    assert_eq!((e.sold().len(), e.status(id)), (1, ExitStatus::On));
    assert_eq!(
        e.told("NOT sold. Every SPY share is in an order"),
        1,
        "{:?}",
        e.w.msgs.sent()
    );
}

#[tokio::test]
async fn a_stop_moved_as_it_fires_is_not_sold_by_its_old_price() {
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.70", ""));
    e.spy(9.6);
    e.look().await;
    e.w.later(60);
    e.look().await;
    let st = e.w.store.clone();
    let hook: Hook = Box::new(move || {
        let r = st.apaper_exits().exit_row(id).unwrap().unwrap();
        let p = plan("9.20", "");
        let to = st
            .apaper_exits()
            .exit_edit(id, r.version, &p, &engine::exits::prices, "moved");
        assert!(matches!(to.unwrap(), ExitMoved::Done(_)));
    });
    *e.w.peek.on_call.lock().unwrap() = Some(("GET", "/v2/positions", hook));
    e.looks(4).await;
    assert!(e.w.peek.on_call.lock().unwrap().is_none());
    assert!(e.sold().is_empty());
    let r = e.row(id);
    assert_eq!(
        (r.status, r.prices.stop.as_deref()),
        (ExitStatus::On, Some("9.20"))
    );
}

/// A market sale would meet the owner's own resting buy, which Alpaca refuses.
#[tokio::test]
async fn a_resting_buy_the_sale_could_meet_is_cancelled_and_one_it_cannot_is_left() {
    for (after_hours, over) in [(false, true), (true, false)] {
        let mut e = Eye::new().await;
        e.held("SPY", "100", 10.0, &plan("9.70", ""));
        let r = e.w.held(buy_limit("10", "9")).await;
        assert_eq!(e.w.send(&r).await.1["status"], "sent");
        let buy = e.fake().open_now()[0]["id"].as_str().unwrap().to_string();
        if after_hours {
            e.go_to(at_ny(4, 17, 0, 0));
        }
        e.spy(9.6);
        e.looks(5).await;
        assert_eq!(e.last().1, "100");
        let left = e.fake().order(&buy).unwrap()["status"] == "canceled";
        assert_eq!(left, over, "after hours: {after_hours}");
    }
}

/// The program stops after each step of a sale: what the last run had done is read, not guessed.
#[tokio::test]
async fn a_restart_between_the_steps_of_a_sale_never_sells_twice() {
    // The target's cancel asked for, and not yet confirmed.
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.70", "10.60"));
    e.spy(10.6);
    e.look().await;
    let (target, _, _) = e.last();
    e.w.peek.cancels_end.store(false, Ordering::SeqCst);
    e.spy(9.6);
    e.looks(2).await;
    e.restart();
    web::alpaca_ticket::recover(&e.w.app).await;
    e.looks(3).await;
    assert_eq!(e.sold().len(), 1);
    e.fake().fill(&target, 30.0, 10.6).unwrap();
    e.fake().move_to(&target, "canceled").unwrap();
    e.looks(3).await;
    assert_eq!(
        (e.sold().len(), e.last().1),
        (2, "70".into()),
        "{:?}",
        e.json(id)
    );
    // The stop's sale at Alpaca and working.
    e.restart();
    web::alpaca_ticket::recover(&e.w.app).await;
    e.fake().fill(&e.last().0, 70.0, 9.6).unwrap();
    e.looks(3).await;
    assert_eq!((e.status(id), e.sold().len()), (ExitStatus::Sold, 2));
}

#[tokio::test]
async fn an_unclear_answer_is_read_back_and_nothing_goes_beside_it() {
    // At Alpaca, its answer lost or garbled: read back at once, and never sent again.
    for how in [
        NextPlace::KeptButLost("cut off".into()),
        NextPlace::KeptThen(500),
        NextPlace::KeptThenGarbled,
    ] {
        let mut e = Eye::new().await;
        let id = e.held("SPY", "100", 10.0, &plan("9.70", ""));
        e.fake().next_place(how.clone());
        e.spy(9.6);
        e.looks(4).await;
        assert_eq!(e.sold().len(), 1, "{how:?}");
        e.fake().fill(&e.last().0, 100.0, 9.6).unwrap();
        e.looks(3).await;
        assert_eq!(e.status(id), ExitStatus::Sold, "{how:?}");
    }
    // Never seen at Alpaca: counted as sold in full, and its owner's to settle after two minutes.
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.70", ""));
    e.fake()
        .next_place(NextPlace::LostBeforeKept("cut off".into()));
    e.spy(9.6);
    e.looks(30).await;
    assert_eq!((e.status(id), e.sold().len()), (ExitStatus::Selling, 1));
    let v = e.json(id);
    assert!(
        v["words"]
            .as_str()
            .unwrap()
            .contains("It counts as sold until it does."),
        "{v}"
    );
    e.looks(15).await;
    assert_eq!((e.status(id), e.sold().len()), (ExitStatus::NeedsYou, 1));
    assert_eq!(
        e.told("Alpaca has not said for 2 minutes"),
        1,
        "{:?}",
        e.w.msgs.sent()
    );
    let reads = e.w.sent("GET", "by_client_order_id");
    e.looks(12).await;
    let more = e.w.sent("GET", "by_client_order_id") - reads;
    assert!(
        (3..=5).contains(&more),
        "still read, every ten seconds: {more}"
    );
}

#[tokio::test]
async fn a_sale_that_does_not_fill_is_sent_again_only_once_the_first_is_over() {
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.70", ""));
    e.spy(9.6);
    e.looks(2).await;
    let (first, _, _) = e.last();
    e.fake().fill(&first, 25.0, 9.6).unwrap();
    e.w.peek.cancels_end.store(false, Ordering::SeqCst);
    e.looks(6).await;
    assert_eq!(e.sold().len(), 1, "sent beside one not over");
    assert_eq!(e.told("Not all sold yet"), 1, "{:?}", e.w.msgs.sent());
    e.fake().move_to(&first, "canceled").unwrap();
    e.w.peek.cancels_end.store(true, Ordering::SeqCst);
    e.looks(2).await;
    let (second, qty, _) = e.last();
    assert_eq!((e.sold().len(), qty.as_str()), (2, "75"));
    assert_ne!(first, second);
    e.w.later(100);
    e.looks(2).await;
    assert_eq!(
        e.told("Not all sold after 2 minutes: 25 sold, 75 left."),
        1,
        "{:?}",
        e.w.msgs.sent()
    );
    // The price is back over the stop: once hit, it still sells.
    e.spy(9.9);
    let n = e.sold().len();
    e.looks(12).await;
    assert_eq!(e.sold().len(), n + 1, "every thirty seconds now");
    e.fake().fill(&e.last().0, 75.0, 9.8).unwrap();
    e.looks(3).await;
    assert_eq!(e.status(id), ExitStatus::Sold);
}

#[tokio::test]
async fn no_sale_while_halted_and_two_new_readings_after() {
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.70", ""));
    e.halts(&[("SPY", "")]);
    e.spy(9.6);
    e.looks(4).await;
    assert!(e.sold().is_empty());
    let v = e.json(id);
    assert_eq!(
        (&v["watch"], &v["watch_words"]),
        (&json!("halted"), &json!("Halted")),
        "{v}"
    );
    assert_eq!(e.told("SPY is halted (volatility pause)"), 1);
    e.halts(&[]);
    e.look().await;
    assert!(e.sold().is_empty(), "one reading after the halt sold");
    e.look().await;
    assert_eq!(e.sold().len(), 1);
    // A list that is read says nothing is wrong with it.
    assert_eq!(e.json(id)["watch_words"], "Watched by your server");
}

#[tokio::test]
async fn a_halt_between_the_hit_and_the_sale_stops_it() {
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.70", ""));
    e.spy(9.6);
    e.look().await;
    // The list comes as the sale reads the account.
    e.w.later(60);
    let app = e.w.app.clone();
    let (feed, now) = (
        news::FEEDS
            .iter()
            .find(|f| f.code == "NASDAQ-HALTS")
            .unwrap(),
        e.now(),
    );
    let hook: Hook = Box::new(move || {
        let xml = "<rss version=\"2.0\" xmlns:ndaq=\"http://www.nasdaqtrader.com/\"><channel>\
             <pubDate>Fri, 04 Dec 2026 14:34:00 GMT</pubDate><ndaq:numItems>1</ndaq:numItems>\
             <item><title>SPY</title><ndaq:HaltDate>12/04/2026</ndaq:HaltDate>\
             <ndaq:HaltTime>09:31:00.000</ndaq:HaltTime><ndaq:IssueSymbol>SPY</ndaq:IssueSymbol>\
             <ndaq:IssueName>X</ndaq:IssueName><ndaq:Market>NASDAQ</ndaq:Market>\
             <ndaq:ReasonCode>T1</ndaq:ReasonCode><ndaq:ResumptionDate /><ndaq:ResumptionQuoteTime />\
             <ndaq:ResumptionTradeTime /></item></channel></rss>";
        let mut list = news::parse_halts(feed, xml, false).unwrap();
        list.made_at = now;
        web::halts::list_for_tests(&app, list);
    });
    e.look().await;
    *e.w.peek.on_call.lock().unwrap() = Some(("GET", "/v2/positions", hook));
    e.look().await;
    assert!(e.sold().is_empty(), "{:?}", e.sold());
    assert_eq!(e.status(id), ExitStatus::On);
}

#[tokio::test]
async fn just_before_the_close_it_goes_as_an_after_hours_limit() {
    let mut e = Eye::new().await;
    e.held("SPY", "100", 10.0, &plan("9.70", ""));
    e.go_to(at_ny(4, 15, 59, 53));
    e.spy(9.6);
    e.looks(2).await;
    let b = e.sold().pop().unwrap();
    assert_eq!(e.now(), at_ny(4, 15, 59, 59));
    assert_eq!(
        (&b["type"], &b["limit_price"]),
        (&json!("limit"), &json!("9.50")),
        "{b}"
    );
    assert_eq!(b["extended_hours"], true);
    // The day before a holiday closes at 1:00 pm.
    let mut e = Eye::new().await;
    e.held("SPY", "100", 10.0, &plan("9.70", ""));
    e.go_to(at_ny(24, 12, 59, 40));
    e.spy(9.6);
    e.looks(2).await;
    assert_eq!(e.sold().pop().unwrap()["extended_hours"], true);
}

#[tokio::test]
async fn the_day_before_a_holiday_ends_at_five_with_no_night_after_it() {
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.70", ""));
    // Closed at 1:00 pm: after hours, so a limit.
    e.go_to(at_ny(24, 13, 5, 0));
    e.spy(9.6);
    e.looks(5).await;
    let b = e.sold().pop().unwrap();
    assert_eq!(
        (&b["type"], &b["limit_price"], &b["extended_hours"]),
        (&json!("limit"), &json!("9.50"), &json!(true)),
        "{b}"
    );
    assert_eq!(e.sold().len(), 1);
    assert_eq!(e.status(id), ExitStatus::Selling);
    // Another, not hit by the end of the day: nothing is read or sold until Sunday night.
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.70", ""));
    for (h, m) in [(17, 5), (20, 5)] {
        e.go_to(at_ny(24, h, m, 0));
        e.spy(9.6);
        e.price(Source::Overnight, "SPY", quoted(9.6, 9.61, 0));
        e.looks(5).await;
        assert!(e.sold().is_empty(), "{h}:{m} {:?}", e.sold());
        let v = e.json(id);
        assert_eq!(v["watch_words"], "Market closed. Watched again Sun 8:00 pm");
    }
    e.go_to(at_ny(27, 20, 0, 5));
    e.quiet();
    e.price(Source::Overnight, "SPY", quoted(9.6, 9.61, 0));
    e.looks(6).await;
    assert_eq!(e.sold().len(), 1, "{:?}", e.json(id));
}

#[tokio::test]
async fn after_hours_a_sale_never_goes_under_the_floor() {
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.60", ""));
    e.go_to(at_ny(4, 17, 0, 0));
    e.spy(8.4);
    e.looks(6).await;
    assert!(e.sold().is_empty());
    assert_eq!(e.status(id), ExitStatus::On);
    let said = "SPY is 8.40, under your floor of 8.64. Not sold.";
    assert!(e.json(id)["words"].as_str().unwrap().starts_with(said));
    assert_eq!(e.told(said), 1, "{:?}", e.w.msgs.sent());
    // Back over it: sold, a limit no lower than the floor.
    e.spy(8.68);
    e.looks(2).await;
    assert_eq!(e.last().2.as_deref(), Some("8.64"));
    // Sell now has no floor.
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.60", ""));
    e.go_to(at_ny(4, 17, 0, 0));
    e.spy(8.4);
    e.looks(2).await;
    web::exits::sell_now(&house(&e.w.app), id, e.row(id).version).unwrap();
    e.until_sold(1).await;
    assert_eq!(e.last().2.as_deref(), Some("8.31"));
}

#[tokio::test]
async fn a_sale_that_ends_with_its_session_goes_on_in_the_next_and_never_twice() {
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.70", ""));
    // Friday, a minute before the day's last session ends.
    e.go_to(at_ny(4, 19, 59, 30));
    e.spy(9.6);
    e.looks(5).await;
    let (day, _, _) = e.last();
    assert_eq!(e.sold().len(), 1);
    e.go_to(at_ny(4, 20, 0, 30));
    e.fake().move_to(&day, "expired").unwrap();
    e.looks(4).await;
    let v = e.json(id);
    assert_eq!(
        (&v["watch"], &v["status"]),
        (&json!("closed"), &json!("selling")),
        "{v}"
    );
    assert_eq!(v["watch_words"], "Market closed. Watched again Sun 8:00 pm");
    assert_eq!(e.sold().len(), 1);
    let reads = e.asked.lock().unwrap().len();
    e.w.later(3600);
    e.looks(2).await;
    assert_eq!(
        e.asked.lock().unwrap().len(),
        reads,
        "no price is read while closed"
    );
    // Sunday night: a night order.
    e.go_to(at_ny(6, 20, 0, 5));
    e.quiet();
    e.price(Source::Overnight, "SPY", quoted(9.5, 9.51, 1));
    e.looks(2).await;
    assert_eq!(e.sold().len(), 2, "{:?}", e.json(id));
    let (night, _, limit) = e.last();
    assert_eq!(limit.as_deref(), Some("9.40"));
    // Still live at 4:00 am: taken down and priced again, one at a time.
    e.go_to(at_ny(7, 4, 0, 5));
    e.quiet();
    e.spy(9.3);
    e.looks(2).await;
    assert_eq!(e.fake().order(&night).unwrap()["status"], "canceled");
    assert_eq!(e.sold().len(), 3);
    assert_eq!(e.last().2.as_deref(), Some("9.20"));
    assert_eq!(e.fake().open_now().len(), 1);
}

#[tokio::test]
async fn part_of_a_share_waits_for_the_day() {
    let mut e = Eye::new().await;
    let id = e.held("SPY", "10.5", 10.0, &plan("9.70", ""));
    e.go_to(at_ny(7, 8, 0, 0));
    e.spy(9.6);
    e.looks(5).await;
    let (whole, qty, _) = e.last();
    assert_eq!(qty, "10");
    e.fake().fill(&whole, 10.0, 9.5).unwrap();
    e.looks(4).await;
    let v = e.json(id);
    assert_eq!(
        (&v["status"], &v["qty"]),
        (&json!("selling"), &json!("0.5")),
        "{v}"
    );
    assert!(
        v["words"].as_str().unwrap().contains("it goes at 9:30 am"),
        "{v}"
    );
    assert_eq!(e.sold().len(), 1);
    e.go_to(at_ny(7, 9, 30, 1));
    e.look().await;
    let (rest, qty, limit) = e.last();
    assert_eq!((qty.as_str(), limit), ("0.5", None));
    e.fake().fill(&rest, 0.5, 9.4).unwrap();
    e.looks(3).await;
    assert_eq!(e.status(id), ExitStatus::Sold);
}

#[tokio::test]
async fn a_sale_no_lower_than_a_price_rests_there_and_keeps_its_place() {
    let mut e = Eye::new().await;
    let p = ExitPlan {
        sale: "no_lower".into(),
        no_lower: Some("9.60".into()),
        ..plan("9.70", "")
    };
    let id = e.held("SPY", "10.5", 10.0, &p);
    e.spy(9.3);
    e.looks(12).await;
    assert_eq!(e.sold().len(), 1, "taken down only to be put back");
    let (order, qty, limit) = e.last();
    assert_eq!((qty.as_str(), limit.as_deref()), ("10", Some("9.60")));
    e.fake().fill(&order, 10.0, 9.6).unwrap();
    e.looks(3).await;
    assert_eq!(e.status(id), ExitStatus::Sold);
    assert_eq!(
        e.told("0.5 of a share is left and is not watched any more."),
        1
    );
}

#[tokio::test]
async fn a_trailing_stop_follows_two_good_readings_up_and_never_down() {
    let mut e = Eye::new().await;
    let p = ExitPlan {
        stop: leg("trail_dollars", "0.30"),
        ..plan("", "")
    };
    let id = e.held("SPY", "100", 10.0, &p);
    for bid in [10.5, 10.6, 10.55, 10.4] {
        e.spy(bid);
        e.look().await;
    }
    let r = e.row(id);
    assert_eq!(
        r.high.as_deref(),
        Some("10.55"),
        "the lower of two in a row"
    );
    assert_eq!(r.prices.stop.as_deref(), Some("10.25"));
    e.restart();
    e.spy(10.2);
    e.looks(2).await;
    assert_eq!(e.sold().len(), 1, "its high was kept");
}

#[tokio::test]
async fn a_restart_with_a_hit_and_nothing_sent_watches_again_with_new_readings() {
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.70", ""));
    e.spy(9.6);
    e.look().await;
    let st = e.w.store.clone();
    let r = e.row(id);
    let fired = st.apaper_exits().exit_fire(
        id,
        r.version,
        store::exits::ExitSide::Stop,
        "hit",
        &store::stamp(e.now()),
        |_| true,
    );
    assert!(matches!(fired.unwrap(), ExitMoved::Done(_)));
    e.restart();
    web::alpaca_ticket::recover(&e.w.app).await;
    e.look().await;
    assert_eq!((e.status(id), e.sold().len()), (ExitStatus::On, 0));
    e.look().await;
    assert_eq!(e.sold().len(), 1);
}

#[tokio::test]
async fn a_restart_with_a_sale_left_sending_reads_it_back_and_never_sends_it_again() {
    for kept in [true, false] {
        let mut e = Eye::new().await;
        let id = e.held("SPY", "100", 10.0, &plan("9.70", ""));
        e.spy(9.6);
        e.look().await;
        let st = e.w.store.clone();
        let at = store::stamp(e.now());
        let side = store::exits::ExitSide::Stop;
        let fired = st
            .apaper_exits()
            .exit_fire(id, e.row(id).version, side, "hit", &at, |_| true);
        let ExitMoved::Done(r) = fired.unwrap() else {
            panic!("not fired")
        };
        let o = NewAlpacaOrder {
            preview_ref: "exit-crash",
            client_order_id: "jz-ap-crash",
            symbol: "SPY",
            side: "sell",
            order_type: "market",
            qty: Some("100"),
            notional: None,
            limit_price: None,
            created_at: &at,
            expires_at: &at,
            session: "regular",
        };
        st.apaper_exit_sale(id, r.version, &o, &at, |_| true)
            .unwrap()
            .unwrap();
        if kept {
            e.outside("jz-ap-crash", "SPY", "sell", "100", None);
        }
        e.restart();
        web::alpaca_ticket::recover(&e.w.app).await;
        e.looks(3).await;
        assert!(e.sold().is_empty(), "sent beside one not settled");
        if kept {
            let order = e.fake().id_of("jz-ap-crash").unwrap();
            e.fake().fill(&order, 100.0, 9.6).unwrap();
            e.looks(3).await;
            assert_eq!(e.status(id), ExitStatus::Sold);
        } else {
            e.looks(45).await;
            assert_eq!(e.status(id), ExitStatus::NeedsYou);
        }
        assert!(e.sold().is_empty());
    }
}

#[tokio::test]
async fn the_time_nobody_watched_is_said_after_a_restart() {
    let mut e = Eye::new().await;
    e.held("SPY", "100", 10.0, &plan("9.70", ""));
    e.spy(9.9);
    e.look().await;
    e.w.later(30);
    e.restart();
    assert!(web::exits::gap_after_restart(&house(&e.w.app)).is_empty());
    e.w.later(20 * 60);
    let said = web::exits::gap_after_restart(&house(&e.w.app));
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].contains("1 stop was not watched from Dec 4 10:00 am to Dec 4 10:20 am"),
        "{said:?}"
    );
    // Down over a weekend's closed hours only.
    e.go_to(at_ny(4, 19, 59, 55));
    e.look().await;
    e.go_to(at_ny(6, 12, 0, 0));
    assert!(web::exits::gap_after_restart(&house(&e.w.app)).is_empty());
}

#[tokio::test]
async fn the_watcher_waits_for_the_read_back_and_a_panic_starts_it_again() {
    let e = Eye::new().await;
    e.held("SPY", "100", 10.0, &plan("9.70", ""));
    // An order the last run left sending.
    let r = e.w.held(buy_limit("1", "10")).await;
    let on = |_: Option<(bool, String, String, String)>| true;
    let now = store::stamp(e.now());
    e.w.store
        .apaper_take_counted(Book::Paper, &r, &now, on, None, None, None)
        .unwrap();
    let panics = Arc::new(AtomicI64::new(1));
    let (p, asked) = (panics.clone(), e.asked.clone());
    e.w.app
        .use_exit_quotes(Arc::new(move |src, syms: &[String]| {
            asked.lock().unwrap().push((src, syms.to_vec()));
            if p.fetch_sub(1, Ordering::SeqCst) > 0 {
                panic!("a test's");
            }
            Ok(HashMap::new())
        }));
    let (entered, release) = e.w.pause_next("GET", "by_client_order_id");
    web::alpaca_ticket::start(&e.w.app);
    entered.await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        e.asked.lock().unwrap().is_empty(),
        "a look came before the read back"
    );
    release.send(()).unwrap();
    for _ in 0..80 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        if panics.load(Ordering::SeqCst) < 0 && e.told("the stop watcher stopped") > 0 {
            break;
        }
    }
    assert!(panics.load(Ordering::SeqCst) < 0, "no look after the panic");
    assert_eq!(e.told("the stop watcher stopped and was started again"), 1);
}

#[tokio::test]
async fn stops_of_another_account_are_not_watched_until_its_keys_are_back() {
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.70", ""));
    e.spy(9.9);
    e.look().await;
    let was = e.fake().number();
    e.fake().set_number("PA3OTHER0001");
    e.spy(9.6);
    e.w.later(60);
    e.looks(4).await;
    assert!(e.sold().is_empty());
    let v = e.json(id);
    assert_eq!(
        (&v["watch"], &v["watch_words"]),
        (&json!("not_checked"), &json!("Not watched")),
        "{v}"
    );
    assert_eq!(
        e.told("keys are for another account now"),
        1,
        "{:?}",
        e.w.msgs.sent()
    );
    e.fake().set_number(&was);
    e.w.later(60);
    e.look().await;
    assert!(e.sold().is_empty(), "one reading after they came back sold");
    e.looks(2).await;
    assert_eq!(e.sold().len(), 1);
    // Changed between the look and the sale.
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.70", ""));
    e.spy(9.6);
    e.look().await;
    e.fake().set_number("PA3OTHER0001");
    e.look().await;
    assert!(e.sold().is_empty());
    assert_eq!(e.status(id), ExitStatus::On);
}

#[tokio::test]
async fn a_split_stops_the_selling_until_its_owner_looks() {
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.70", ""));
    e.spy(9.9);
    e.look().await;
    e.fake().hold("SPY", 400.0, 2.5);
    e.spy(2.47);
    e.w.later(20);
    // The read that would show it fails once: nothing sells by the old price meanwhile.
    *e.w.peek.fail_once.lock().unwrap() = Some(("GET", "/v2/positions"));
    e.looks(2).await;
    assert!(e.w.peek.fail_once.lock().unwrap().is_none());
    assert_eq!((e.status(id), e.sold().len()), (ExitStatus::On, 0));
    let words = e.json(id)["words"].as_str().unwrap().to_string();
    assert!(
        words.starts_with("The account could not be read"),
        "{words}"
    );
    e.looks(4).await;
    assert!(e.sold().is_empty(), "{:?}", e.sold());
    assert_eq!(e.status(id), ExitStatus::NeedsYou);
    assert_eq!(
        e.told("It looks split: 100 shares at about 10.00 became 400 shares at about 2.50."),
        1,
        "{:?}",
        e.w.msgs.sent()
    );
}

/// A reverse split whose part of a share is paid in cash leaves less than was paid for it all.
#[tokio::test]
async fn a_reverse_split_that_pays_a_part_in_cash_stops_the_selling_too() {
    for (had, avg, has, now) in [(1000, 1.0, 33.0, 30.0), (1000, 1.0, 34.0, 30.0)] {
        let mut e = Eye::new().await;
        let id = e.held("SPY", &had.to_string(), avg, &plan("0.70", "1.20"));
        e.spy(1.0);
        e.looks(2).await;
        e.fake().hold("SPY", has, now);
        e.spy(now);
        e.w.later(60);
        e.looks(40).await;
        let at = format!("{had} to {has}: {:?}", e.w.msgs.sent());
        assert!(e.sold().is_empty(), "{at}");
        assert_eq!(e.status(id), ExitStatus::NeedsYou, "{at}");
        let said = format!(
            "It looks split: 1000 shares at about 1.00 became {has} shares at about 30.00."
        );
        assert_eq!(e.told(&said), 1, "{at}");
    }
}

/// A few shares and more bought lower: the average can come to just a half, and it is no split.
#[tokio::test]
async fn averaging_down_from_one_or_two_shares_is_no_split() {
    for (had, has) in [(1, 2.0), (1, 3.0), (2, 4.0), (2, 5.0)] {
        let mut e = Eye::new().await;
        let id = e.held("SPY", &had.to_string(), 10.0, &plan("1.00", ""));
        e.spy(9.0);
        e.looks(2).await;
        // Two for one would leave the same paid in all; a buy always adds to it.
        e.fake().hold("SPY", has, 5.04);
        e.looks(40).await;
        let at = format!("{had} to {has}: {:?}", e.w.msgs.sent());
        assert_eq!(e.told("looks split"), 0, "{at}");
        let r = e.row(id);
        assert_eq!((r.status, r.qty), (ExitStatus::On, had.to_string()), "{at}");
    }
}

#[tokio::test]
async fn shares_sold_elsewhere_bring_the_cover_down_after_two_reads() {
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.70", ""));
    e.spy(9.9);
    e.look().await;
    e.fake().hold("SPY", 30.0, 10.0);
    e.w.later(60);
    e.look().await;
    assert_eq!(e.row(id).qty, "100", "one read is not enough");
    e.look().await;
    assert_eq!(e.row(id).qty, "30");
    assert_eq!(
        e.told("your account holds 30 shares now, so this covers 30 and not 100."),
        1,
        "{:?}",
        e.w.msgs.sent()
    );
    e.fake().hold("SPY", 0.0, 10.0);
    e.w.later(60);
    e.looks(3).await;
    assert_eq!(e.status(id), ExitStatus::Ended);
    assert_eq!(
        e.told("Your account holds none of it now, so its stop is off."),
        1
    );
}

#[tokio::test]
async fn a_new_fill_is_not_taken_for_shares_sold() {
    let mut e = Eye::new().await;
    let (id, buy) = e.bought("100", "10", &plan("9.70", "")).await;
    e.spy(10.0);
    e.look().await;
    // Filled, and not in the positions yet.
    *e.w.peek.positions.lock().unwrap() = Some(json!([]));
    e.fake().fill(&buy, 100.0, 10.0).unwrap();
    e.looks(8).await;
    let r = e.row(id);
    assert_eq!((r.status, r.qty.as_str()), (ExitStatus::On, "100"));
    *e.w.peek.positions.lock().unwrap() = None;
    e.looks(30).await;
    assert_eq!(e.row(id).qty, "100");
}

#[tokio::test]
async fn a_minute_with_no_price_or_no_answer_is_told_and_its_end_too() {
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.70", ""));
    e.spy(9.9);
    e.look().await;
    e.quiet();
    e.looks(15).await;
    assert_eq!(e.told("NOT checked"), 0);
    e.looks(15).await;
    assert_eq!(
        e.told("NOT checked since 10:00 am"),
        1,
        "{:?}",
        e.w.msgs.sent()
    );
    let v = e.json(id);
    assert_eq!(
        (&v["watch"], &v["watch_words"]),
        (
            &json!("not_checked"),
            &json!("Not checked since 10:00 am: no fresh price")
        )
    );
    e.spy(9.9);
    e.looks(2).await;
    assert_eq!(e.told("prices are back after 10:00 am"), 1);
    assert_eq!(e.json(id)["watch"], "yes");
    // Alpaca itself does not answer.
    e.fake().lose("GET", "/v2/account", "down");
    e.looks(65).await;
    assert_eq!(e.told("has not answered since"), 1, "{:?}", e.w.msgs.sent());
    assert_eq!(e.json(id)["watch"], "not_checked");
    e.fake().answer_again("GET", "/v2/account");
    e.looks(25).await;
    assert_eq!(e.told("answers again. Stops can sell again."), 1);
    // This server's own list of stops.
    e.w.app.set_fault("alpaca_exits", true);
    e.looks(3).await;
    assert_eq!(e.told("so NONE is watched now"), 1);
    e.w.app.set_fault("alpaca_exits", false);
    e.look().await;
    assert_eq!(e.told("could be read again after"), 1);
}

#[tokio::test]
async fn trading_switched_off_does_not_stop_a_stop_or_its_cancel() {
    let mut e = Eye::new().await;
    e.held("SPY", "100", 10.0, &plan("9.70", "10.60"));
    e.w.turn(false).await;
    e.spy(10.6);
    e.look().await;
    let (target, _, _) = e.last();
    e.spy(9.6);
    e.looks(2).await;
    assert_eq!(e.fake().order(&target).unwrap()["status"], "canceled");
    assert_eq!((e.sold().len(), e.last().1), (2, "100".into()));
}

#[tokio::test]
async fn the_live_switch_stops_a_new_sale_and_not_sell_now() {
    let mut e = Eye::over(true).await;
    let id = e.held("SPY", "100", 10.0, &plan("9.70", ""));
    // LIVE trading off, for new orders: a stop that is on still sells.
    e.w.live_turn(false).await;
    e.spy(9.6);
    e.looks(2).await;
    let (first, _, _) = e.last();
    assert_eq!(
        e.w.sent("POST", "/v2/orders"),
        0,
        "a LIVE sale went to paper"
    );
    assert_eq!(
        e.told("Alpaca LIVE, SPY: Stop 9.70 hit"),
        1,
        "{:?}",
        e.w.msgs.sent()
    );
    e.stops_live(false);
    e.looks(6).await;
    assert_eq!(
        e.fake().order(&first).unwrap()["status"],
        "accepted",
        "followed to its end"
    );
    assert_eq!(e.status(id), ExitStatus::Selling);
    e.fake().fill(&first, 60.0, 9.6).unwrap();
    e.fake().move_to(&first, "canceled").unwrap();
    e.looks(3).await;
    assert_eq!((e.status(id), e.sold().len()), (ExitStatus::NeedsYou, 1));
    assert_eq!(
        e.told("Stops for real money were turned off while this was selling. 40 shares left"),
        1,
        "{:?}",
        e.w.msgs.sent()
    );
    let v = e.row(id).version;
    let no = web::exits::resume(&house(&e.w.app), id, v).unwrap_err();
    assert!(no.starts_with("Stops for real money are off"), "{no}");
    // On, with the switch off: not watched, and Sell now still sells.
    let id = e.held("AMD", "20", 50.0, &plan("48", ""));
    e.price(Source::Sip, "AMD", quoted(47.0, 47.01, 0));
    e.looks(3).await;
    assert_eq!((e.status(id), e.sold().len()), (ExitStatus::On, 1));
    assert_eq!(e.json(id)["watch"], "not_checked");
    web::exits::sell_now(&house(&e.w.app), id, e.row(id).version).unwrap();
    e.until_sold(2).await;
    assert_eq!(e.last().1, "20");
}

#[tokio::test]
async fn sell_now_and_stop_selling_do_what_they_say() {
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.70", "10.60"));
    e.spy(10.0);
    e.look().await;
    let v = e.row(id).version;
    let lost = web::exits::sell_now(&house(&e.w.app), id, v + 1).unwrap_err();
    assert!(lost.contains("changed a moment ago"), "{lost}");
    web::exits::sell_now(&house(&e.w.app), id, v).unwrap();
    e.until_sold(1).await;
    e.look().await;
    let (order, qty, limit) = e.last();
    assert_eq!((qty.as_str(), limit), ("100", None));
    e.fake().fill(&order, 10.0, 10.0).unwrap();
    // The cancel is taken and not over: nothing more goes, and it is carried on.
    e.w.peek.cancels_end.store(false, Ordering::SeqCst);
    let v = e.row(id).version;
    let r = web::exits::stop_selling(&house(&e.w.app), id, v)
        .await
        .unwrap();
    assert_eq!(r.status, ExitStatus::NeedsYou);
    e.looks(3).await;
    assert_eq!((e.status(id), e.sold().len()), (ExitStatus::NeedsYou, 1));
    e.fake().move_to(&order, "canceled").unwrap();
    e.looks(5).await;
    let r = e.row(id);
    assert_eq!(
        (r.status, r.detail.as_str()),
        (
            ExitStatus::Ended,
            "You stopped the sale. Sold 10 shares at 10.00. 90 shares left, with no stop."
        )
    );
    assert_eq!(e.sold().len(), 1);
    // Closed: said, and nothing begins.
    let id = e.held("AMD", "20", 50.0, &plan("48", ""));
    e.go_to(at_ny(5, 12, 0, 0));
    let no = web::exits::sell_now(&house(&e.w.app), id, e.row(id).version).unwrap_err();
    assert_eq!(
        no,
        "The market is closed: nothing can be sold until trading opens Sun 8:00 pm."
    );
}

/// What one run leaves the next, and its log's words, under the names they have always had.
#[tokio::test]
async fn the_marks_and_the_log_keep_their_names() {
    let mut e = Eye::new().await;
    let id = e.held("SPY", "100", 10.0, &plan("9.70", ""));
    let mark = |e: &Eye, k: &str| e.w.store.mark(k).unwrap();
    e.spy(10.0);
    e.looks(2).await;
    assert!(mark(&e, "alpaca_exits_looked").is_some());
    let held = mark(&e, &format!("alpaca_exits_held.{id}"));
    assert_eq!(held.as_deref(), Some("100 10"));
    let v = e.row(id).version;
    let (s, r) =
        e.w.post(
            "/api/alpaca/exits/sell-now",
            json!({"id": id, "version": v}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{r}");
    e.until_sold(1).await;
    e.look().await;
    e.w.peek.cancels_end.store(false, Ordering::SeqCst);
    let r = web::exits::stop_selling(&house(&e.w.app), id, e.row(id).version)
        .await
        .unwrap();
    assert_eq!(
        r.detail,
        "You stopped the sale. A sale already at Alpaca is being cancelled."
    );
    let told = mark(&e, &format!("alpaca_exits_told.{id}"));
    assert_eq!(told, Some(r.version.to_string()));
    let log = e.w.dir.path().join("logs/paper/screen_log.jsonl");
    let log = std::fs::read_to_string(log).unwrap();
    for path in ["alpaca stop", "/api/alpaca/exits/sell-now"] {
        assert!(
            log.contains(&format!("\"path\":\"{path}\"")),
            "{path}: {log}"
        );
    }
    let name = e.w.store.apaper_exits().exit_switch_name();
    assert_eq!(
        engine::exits::live_switch_text(name, true, "me", "now"),
        "alpaca_exit_live|true|me|now"
    );
}

#[tokio::test]
async fn the_last_known_price_is_the_newest_of_any_age_with_its_source() {
    let e = Eye::new().await;
    e.go_to(at_ny(5, 12, 0, 0));
    let ms = |d: DateTime<Utc>| d.timestamp_millis();
    e.price(Source::Sip, "SPY", traded(9.7, ms(at_ny(4, 19, 58, 0))));
    e.price(
        Source::Overnight,
        "SPY",
        traded(5.0, ms(at_ny(4, 23, 0, 0))),
    );
    let webull = ms(at_ny(4, 19, 59, 0));
    let row: Raw =
        Arc::new(move |_| json!({"symbol": "SPY", "ext_last": 9.75, "ext_trade_ms": webull}));
    e.price(Source::Webull, "SPY", row);
    let p = e.w.app.exit_last_price("SPY").await.unwrap();
    assert_eq!((p.price.as_str(), p.src), ("9.75", "Webull"));
    assert_eq!(p.words(), "the last trade, 9.75 at Dec 4 7:59 pm");
    assert!(e.w.app.exit_last_price("AMD").await.is_none());
}

#[tokio::test]
async fn alpaca_is_asked_little_while_nothing_works() {
    let mut e = Eye::new().await;
    e.held("SPY", "100", 10.0, &plan("9.70", ""));
    e.spy(9.9);
    let n = |e: &Eye| e.fake().sent.lock().unwrap().len();
    let before = n(&e);
    e.looks(100).await;
    let asked = n(&e) - before;
    // Five minutes: the account, its open orders and its positions once a minute.
    assert!((15..=18).contains(&asked), "{asked}");
    // No row open: nothing is asked of anyone.
    let r =
        e.w.store
            .apaper_exits()
            .exit_rows(Book::Paper, None)
            .unwrap()
            .pop()
            .unwrap();
    let words = "off";
    let at = store::stamp(e.now());
    let to = ExitStatus::Ended;
    e.w.store
        .apaper_exits()
        .exit_to(r.id, r.version, to, words, &engine::exits::prices, &at)
        .unwrap();
    let (before, prices) = (n(&e), e.asked.lock().unwrap().len());
    e.looks(50).await;
    assert_eq!((n(&e), e.asked.lock().unwrap().len()), (before, prices));
}
