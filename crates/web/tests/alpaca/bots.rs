//! The typed bots over made-up prices: what one look asks for, and what a rule makes of it.

use store::bots::BotNumbers;
use web::stock_look::StockLook;

use super::*;

mod books;
mod inplay;
mod words;

/// A stock on every exchange, a cent wide, with yesterday's close.
fn stock(bid: f64, close: f64) -> Raw {
    Arc::new(move |now| {
        json!({
            "latestQuote": {"bp": bid, "ap": bid + 0.01, "t": iso(now)},
            "latestTrade": {"p": bid, "t": iso(now)},
            "dailyBar": {"t": "2026-12-04T05:00:00Z", "c": bid},
            "prevDailyBar": {"t": "2026-12-03T05:00:00Z", "c": close}
        })
    })
}

fn names(all: &[&str]) -> Vec<String> {
    all.iter().map(|s| s.to_string()).collect()
}

impl Eye {
    async fn looked(&self, sym: &str) -> StockLook {
        let mut all = self.w.app.stock_looks(&names(&[sym])).await;
        all.remove(sym).unwrap()
    }

    fn asked_and_cleared(&self) -> Vec<(Source, Vec<String>)> {
        std::mem::take(&mut *self.asked.lock().unwrap())
    }
}

#[tokio::test]
async fn one_look_at_five_stocks_is_one_read() {
    let e = Eye::new().await;
    e.halts(&[("BBB", "")]);
    let five = ["AAA", "BBB", "CCC", "DDD", "EEE"];
    for (i, s) in five.iter().enumerate() {
        e.price(Source::Sip, s, stock(5.0 + i as f64, 4.0));
    }
    let all = e.w.app.stock_looks(&names(&five)).await;
    assert_eq!(e.asked_and_cleared(), [(Source::Sip, names(&five))]);
    let now = e.now().timestamp_millis();
    let text = |t: &str| Some(t.to_string());
    let want = StockLook {
        ask: text("5.01"),
        bid: text("5.00"),
        last: text("5.00"),
        last_ms: Some(now),
        at_ms: now,
        src: all["AAA"].src,
        sure: true,
        wide: false,
        offer: text("5.01"),
        answered: true,
        prev_close: text("4.00"),
        halted: None,
        halted_ms: None,
        halts_unread: None,
    };
    assert_eq!(all["AAA"], want);
    let halted = all["BBB"].halted.as_deref().unwrap();
    assert!(halted.contains("volatility pause"), "{halted}");
}

#[tokio::test]
async fn a_look_says_what_it_does_not_know() {
    let e = Eye::new().await;
    // Nothing at all: each source but Schwab once, and no price.
    let none = e.looked("AAA").await;
    assert_eq!((none.ask, none.bid, none.last), (None, None, None));
    assert!(none.halts_unread.is_some());
    let asked: Vec<_> = e.asked_and_cleared().into_iter().map(|(s, _)| s).collect();
    assert_eq!(asked, [Source::Sip, Source::Webull, Source::Iex]);
    // An old quote is no price, and one exchange's trade is one without its bid and ask.
    e.price(Source::Sip, "AAA", quoted(5.0, 5.01, 60));
    e.price(Source::Iex, "AAA", stock(5.1, 4.0));
    let one = e.looked("AAA").await;
    let last = one.last.as_deref();
    assert_eq!((one.ask, one.bid, last), (None, None, Some("5.10")));
    assert_eq!(one.prev_close.as_deref(), Some("4.00"));
    // At night: the overnight feed's quotes, and no trade of its.
    e.quiet();
    e.go_to(at_ny(3, 22, 0, 0));
    e.price(Source::Overnight, "AAA", stock(5.2, 4.0));
    let night = e.looked("AAA").await;
    assert_eq!((night.bid.as_deref(), night.last), (Some("5.20"), None));
    // A closed market is not asked about.
    e.asked_and_cleared();
    e.go_to(at_ny(5, 12, 0, 0));
    assert!(e.w.app.stock_looks(&names(&["AAA"])).await.is_empty());
    assert_eq!(e.asked_and_cleared(), []);
}

#[tokio::test]
async fn a_name_that_one_source_does_not_take_costs_the_others_nothing() {
    let e = Eye::new().await;
    e.price(Source::Sip, "AAA", stock(5.0, 4.0));
    let all = e.w.app.stock_looks(&names(&["AAA", "BRK-B"])).await;
    // Alpaca refuses a whole read for one such name.
    let asked = e.asked_and_cleared();
    let of = |s: Source| asked.iter().filter(move |a| a.0 == s).map(|a| a.1.clone());
    assert_eq!(of(Source::Sip).collect::<Vec<_>>(), [names(&["AAA"])]);
    assert_eq!(of(Source::Webull).collect::<Vec<_>>(), [names(&["BRK-B"])]);
    assert_eq!(of(Source::Iex).count(), 0);
    assert_eq!(all["AAA"].last.as_deref(), Some("5.00"));
}

/// The ten sentences and the answers a model gave to them.
fn recorded() -> Vec<Value> {
    serde_json::from_str(include_str!("bots_said.json")).unwrap()
}

/// A model that gives the recorded answers, one set by hand before them, and plain words to
/// whatever else it is asked.
#[derive(Default)]
struct Recorded {
    by_hand: Mutex<Option<String>>,
    bodies: Mutex<Vec<Value>>,
}

const CHAT_WORDS: &str = "Hey bot, buy QMVR over $5.00 with a stop at $4.80.";

impl web::chat::ChatModel for Recorded {
    fn model(&self) -> String {
        "claude-opus-5-5".into()
    }

    fn call(
        &self,
        body: &Value,
        _betas: &[&str],
        on_text: &mut dyn FnMut(&str),
    ) -> Result<claude::Streamed, claude::StreamError> {
        self.bodies.lock().unwrap().push(body.clone());
        let system = body["system"].as_str().unwrap_or("");
        let asked = body["messages"][0]["content"].as_str().unwrap_or("");
        let text = if system.starts_with("You read one sentence") {
            let by_hand = self.by_hand.lock().unwrap().take();
            by_hand.unwrap_or_else(|| {
                let of = |v: &Value| asked.contains(v["said"].as_str().unwrap());
                let row = recorded().into_iter().find(of).expect("a recorded one");
                let answers = asked.contains("The user's answer:");
                let then = answers.then_some(&row["then"]);
                then.unwrap_or(&row)["answer"].to_string()
            })
        } else {
            CHAT_WORDS.to_string()
        };
        on_text(&text);
        Ok(claude::Streamed {
            content: vec![json!({"type": "text", "text": text})],
            stop_reason: "end_turn".into(),
            model: "claude-opus-5-5".into(),
            ..Default::default()
        })
    }
}

/// The app with its bots, whose looks are three seconds apart.
struct Bots {
    e: Eye,
    watcher: web::bots::Watcher,
    model: Arc<Recorded>,
    halted: Vec<(&'static str, &'static str)>,
    halts_read: bool,
}

impl Bots {
    /// With the four numbers $2,000, $20, $60 and three trades at once.
    async fn new() -> Self {
        let b = Self {
            e: Eye::new().await,
            watcher: Default::default(),
            model: Default::default(),
            halted: vec![],
            halts_read: true,
        };
        b.e.w.app.set_chat_model(b.model.clone());
        b.numbers("60");
        b
    }

    fn numbers(&self, day_loss: &str) {
        let n = BotNumbers {
            money: "2000".into(),
            risk: "20".into(),
            day_loss: day_loss.into(),
            at_once: 3,
        };
        self.e.w.store.set_bot_numbers(&n, "t").unwrap();
    }

    fn restart(&mut self) {
        self.e.restart();
        self.e.w.app.set_chat_model(self.model.clone());
        self.watcher = Default::default();
    }

    async fn typed(&self, text: &str, bot: Option<i64>) -> Value {
        let b = json!({"text": text, "bot_id": bot});
        let (s, v) = self.e.w.post("/api/bots/words", b).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        v
    }

    /// One of the ten sentences.
    async fn sentence(&self, n: i64) -> Value {
        let row = recorded().into_iter().find(|r| r["n"] == n).unwrap();
        self.typed(row["said"].as_str().unwrap(), None).await
    }

    /// Words with the model's answer to them given here.
    async fn given(&self, text: &str, answer: &str) -> Value {
        *self.model.by_hand.lock().unwrap() = Some(answer.into());
        self.typed(text, None).await
    }

    async fn go(&self, id: i64, to: &str, version: i64) -> (StatusCode, Value) {
        let b = json!({"to": to, "version": version});
        self.e.w.post(&format!("/api/bots/{id}/move"), b).await
    }

    async fn start(&self, card: &Value) -> i64 {
        assert_eq!(card["kind"], "draft", "{card}");
        let id = card["bot"]["id"].as_i64().unwrap();
        let (s, v) = self.go(id, "on", 1).await;
        assert_eq!(
            (s, &v["bot"]["state"]),
            (StatusCode::OK, &json!("on")),
            "{v}"
        );
        id
    }

    /// "Buy `shares` SYM over `over`, stop at `stop`", started.
    async fn buys(&self, sym: &str, over: &str, stop: &str, shares: Option<i64>) -> i64 {
        let words = format!("Buy {} {sym} over {over}, stop {stop}", shares.unwrap_or(0));
        let rule = json!({"watch": {"stock": sym, "when": {"over": over}},
            "do": {"act": "buy", "stop": {"price": stop}},
            "size": shares.map(|n| json!({"shares": n}))});
        let a = json!({"kind": "rule", "rule": rule}).to_string();
        self.start(&self.given(&words, &a).await).await
    }

    async fn look(&mut self) {
        if self.halts_read {
            self.e.halts(&self.halted);
        }
        self.e.w.later(3);
        let app = self.e.w.app.clone();
        web::bots::look(&app, &mut self.watcher).await.unwrap();
    }

    /// Looks on for four minutes in which the halt list is not read.
    async fn halts_grow_old(&mut self) {
        self.halts_read = false;
        for _ in 0..80 {
            self.look().await;
        }
    }

    /// Two looks with the stock's bid there; its ask is a cent over it.
    async fn at(&mut self, sym: &str, bid: f64) {
        self.e.price(Source::Sip, sym, stock(bid, 4.0));
        self.look().await;
        self.look().await;
    }

    async fn one(&self, id: i64) -> Value {
        let (s, v) = self.e.w.get(&format!("/api/bots/{id}")).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        v
    }

    async fn page(&self) -> Value {
        let (s, v) = self.e.w.get("/api/bots").await;
        assert_eq!(s, StatusCode::OK, "{v}");
        v
    }

    /// What each signal of a bot led to, the oldest first.
    async fn did(&self, id: i64) -> Vec<(String, String)> {
        let v = self.one(id).await;
        let all = v["signals"].as_array().unwrap().iter().rev();
        let t = |s: &Value, k: &str| s[k].as_str().unwrap().to_string();
        all.map(|s| (t(s, "did"), t(s, "words"))).collect()
    }

    async fn state(&self, id: i64) -> String {
        self.one(id).await["bot"]["state"].as_str().unwrap().into()
    }

    async fn now_words(&self, id: i64) -> String {
        let v = self.one(id).await;
        v["bot"]["now_words"].as_str().unwrap().into()
    }

    /// No order was sent to the broker.
    fn no_order(&self) {
        assert_eq!(self.e.sold(), Vec::<Value>::new());
    }
}

fn line(bot: &Value, key: &str) -> String {
    let lines = bot["lines"].as_array().unwrap();
    let l = lines.iter().find(|l| l["key"] == key).unwrap();
    let parts = l["parts"].as_array().unwrap().iter();
    parts.map(|p| p["t"].as_str().unwrap()).collect()
}

fn notes(bot: &Value) -> Vec<&str> {
    let all = bot["notes"].as_array().unwrap();
    all.iter().map(|n| n.as_str().unwrap()).collect()
}

const ONLY: &str = "Watches only, sends no order.";

#[tokio::test]
async fn a_typed_sentence_is_a_card_then_watches_and_ends_with_what_it_would_have_made() {
    let mut b = Bots::new().await;
    b.e.halts(&[]);
    b.e.price(Source::Sip, "QMVR", stock(4.91, 4.0));
    let card = b.sentence(1).await;
    let bot = &card["bot"];
    assert_eq!(bot["name"], "QMVR over $5.00");
    let texts = ["state", "mode", "day", "runs", "now_words"].map(|k| bot[k].as_str().unwrap());
    let runs = "Runs today, until 3:45 PM";
    assert_eq!(texts, ["draft", "watch", "2026-12-04", runs, "Not started"]);
    assert_eq!(line(bot, "watch"), "QMVR trades over $5.00");
    assert_eq!(bot["lines"][0]["side"], "now $4.91");
    let want = "Buy 80 shares once, paying up to $5.05. Stop $4.80";
    assert_eq!(line(bot, "do"), want);
    assert_eq!(
        line(bot, "until"),
        "it trades at $5.60 or 3:45 PM, then sell"
    );
    assert_eq!(line(bot, "size"), "$404, planned risk $20");
    assert_eq!(bot["lines"][3]["side"], "set by your risk per trade");
    let filled = json!(["do.not_over", "do.times", "then", "until.1"]);
    let mut got: Vec<_> = bot["filled_in"].as_array().unwrap().clone();
    got.sort_by_key(|v| v.to_string());
    assert_eq!(json!(got), filled);
    assert_eq!(notes(bot), [ONLY]);
    assert_eq!(b.page().await["bots"][0], *bot);

    // Two taps on Start start it once.
    let id = b.start(&card).await;
    let (s, v) = b.go(id, "on", 1).await;
    assert_eq!((s, &v["bot"]["state"]), (StatusCode::OK, &json!("on")));
    assert_eq!(b.page().await["bots"].as_array().unwrap().len(), 1);

    b.at("QMVR", 4.95).await;
    assert_eq!(b.now_words(id).await, "Waiting, now $4.95");
    b.at("QMVR", 5.02).await;
    let bought = (
        "bought".to_string(),
        "Would have bought 80 at $5.03".to_string(),
    );
    assert_eq!(b.did(id).await, [bought]);
    let v = b.one(id).await;
    assert_eq!(v["signals"][0]["trade"]["in_price"], "5.03");
    assert_eq!(v["signals"][0]["trade"]["result"], "-0.80");
    let words = "Would have bought 80 at $5.03, now $5.02, -$0.80";
    assert_eq!(v["bot"]["now_words"], words);
    let today =
        json!({"in_use": "402.40", "planned_risk": "18.40", "result": "-0.80", "limit_hit": false});
    assert_eq!(b.page().await["today"], today);
    b.at("QMVR", 5.61).await;
    let v = b.one(id).await;
    let t = &v["signals"][0]["trade"];
    assert_eq!(
        (&t["out_price"], &t["state"]),
        (&json!("5.61"), &json!("over"))
    );
    b.look().await;
    let v = b.one(id).await;
    assert_eq!(v["bot"]["state"], "ended");
    let words = "Would have made +$46.40, $5.60 reached";
    assert_eq!(v["bot"]["now_words"], words);
    assert_eq!(v["bot"]["result"], "46.40");
    // Nothing is on any more, so nothing is asked for.
    b.e.asked_and_cleared();
    b.look().await;
    assert_eq!(b.e.asked_and_cleared(), []);
    b.no_order();
}

#[tokio::test]
async fn a_start_asks_for_the_numbers_and_an_old_version_starts_nothing() {
    let e = Eye::new().await;
    let b = Bots {
        e,
        watcher: Default::default(),
        model: Default::default(),
        halted: vec![],
        halts_read: true,
    };
    b.e.w.app.set_chat_model(b.model.clone());
    let card = b.sentence(1).await;
    let id = card["bot"]["id"].as_i64().unwrap();
    let four = json!(["money", "risk", "day_loss", "at_once"]);
    assert_eq!(card["bot"]["need"], four);
    let (s, v) = b.go(id, "on", 1).await;
    assert_eq!((s, &v["need"]), (StatusCode::CONFLICT, &four), "{v}");
    for bad in ["0", "-5", "x", ""] {
        let n = json!({"money": bad, "risk": "20", "day_loss": "60", "at_once": 3});
        let (s, v) = b.e.w.post("/api/bots/numbers", n).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{bad}: {v}");
    }
    let n = json!({"money": "2000", "risk": "20", "day_loss": "60", "at_once": 3});
    let (s, v) = b.e.w.post("/api/bots/numbers", n).await;
    assert_eq!((s, &v["numbers"]["set"]), (StatusCode::OK, &json!(true)));
    // A line changed by hand is a new version, and what was typed is no longer filled in.
    let mut rule = card["bot"]["rule"].clone();
    rule["do"]["not_over"] = json!("5.10");
    let path = format!("/api/bots/{id}/rule");
    let (s, v) = b.e.w.post(&path, json!({"version": 1, "rule": rule})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["bot"]["version"], 2);
    let filled = v["bot"]["filled_in"].as_array().unwrap();
    assert!(!filled.contains(&json!("do.not_over")), "{v}");
    let (s, v) = b.go(id, "on", 1).await;
    assert_eq!(s, StatusCode::CONFLICT, "{v}");
    assert_eq!(b.state(id).await, "draft");
    // An unknown field, a wrong stop, and a bot's mode are refused.
    rule["mode"] = json!("live");
    let (s, _) = b.e.w.post(&path, json!({"version": 2, "rule": rule})).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let mut rule = v_rule(&b.one(id).await);
    rule["do"]["stop"] = json!({"price": "5.20"});
    let (s, v) = b.e.w.post(&path, json!({"version": 2, "rule": rule})).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    let with_mode = json!({"to": "on", "version": 2, "mode": "live"});
    let (s, _) = b.e.w.post(&format!("/api/bots/{id}/move"), with_mode).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, v) = b.go(id, "on", 2).await;
    assert_eq!((s, &v["bot"]["mode"]), (StatusCode::OK, &json!("watch")));
    let (s, _) = b.e.w.post(&path, json!({"version": 2, "rule": rule})).await;
    assert_eq!(s, StatusCode::CONFLICT);
}

fn v_rule(one: &Value) -> Value {
    one["bot"]["rule"].clone()
}

#[tokio::test]
async fn one_crossing_is_one_buy_and_an_odd_print_or_a_gap_is_none() {
    let mut b = Bots::new().await;
    let id = b.buys("QMVR", "5.00", "4.80", None).await;
    // One odd print over the line.
    b.at("QMVR", 4.95).await;
    b.e.price(Source::Sip, "QMVR", stock(5.02, 4.0));
    b.look().await;
    b.at("QMVR", 4.95).await;
    assert_eq!(b.did(id).await, []);
    // 30 seconds without a look between the two sides.
    b.e.w.later(30);
    b.at("QMVR", 5.02).await;
    b.look().await;
    assert_eq!(b.did(id).await, []);
    let words = b.now_words(id).await;
    assert!(words.starts_with("Nothing was seen for a while"), "{words}");
    // Bought, stopped out, and over it once more: its one buy is done.
    b.at("QMVR", 4.95).await;
    b.at("QMVR", 5.02).await;
    b.at("QMVR", 4.79).await;
    b.at("QMVR", 4.95).await;
    b.at("QMVR", 5.02).await;
    let did = b.did(id).await;
    assert_eq!(did.len(), 1, "{did:?}");
    let v = b.one(id).await;
    let t = &v["signals"][0]["trade"];
    assert_eq!(
        (&t["out_price"], &t["stop"]),
        (&json!("4.79"), &json!("4.80"))
    );
    let words = t["words"].as_str().unwrap();
    assert!(words.starts_with("Out at $4.79"), "{words}");
    let words = "Would have lost $19.20, stop $4.80";
    assert_eq!(v["bot"]["now_words"], words);
    b.no_order();
}

#[tokio::test]
async fn a_buy_waits_for_a_clear_price_and_is_over_when_it_ran_past_the_limit() {
    let mut b = Bots::new().await;
    let id = b.buys("QMVR", "5.00", "4.80", None).await;
    b.at("QMVR", 4.95).await;
    // The halt list is not read any more at the crossing.
    b.halts_grow_old().await;
    b.at("QMVR", 5.02).await;
    assert_eq!(b.did(id).await, []);
    let words = b.now_words(id).await;
    assert!(
        words.starts_with("Went off, waits: the halt list"),
        "{words}"
    );
    // No clear price, and two looks later one at $5.03.
    b.e.quiet();
    b.look().await;
    assert!(
        b.now_words(id)
            .await
            .starts_with("Went off, waits: no clear")
    );
    b.halts_read = true;
    b.at("QMVR", 5.02).await;
    assert_eq!(b.did(id).await[0].1, "Would have bought 80 at $5.03");

    // The same with a price past the limit.
    let id = b.buys("ZLTX", "5.00", "4.80", None).await;
    b.at("ZLTX", 4.95).await;
    b.halts_grow_old().await;
    b.at("ZLTX", 5.02).await;
    b.e.price(Source::Sip, "ZLTX", stock(5.08, 4.0));
    b.look().await;
    let words = "No buy: it ran past your limit, $5.09 against $5.05.";
    assert_eq!(b.did(id).await, [("no_buy".into(), words.into())]);
    assert_eq!(b.state(id).await, "on");
}

#[tokio::test]
async fn after_a_halt_over_the_line_it_waits_for_the_next_crossing() {
    let mut b = Bots::new().await;
    let id = b.buys("QMVR", "5.00", "4.80", None).await;
    b.at("QMVR", 4.95).await;
    // Halted: quotes go on, and no trade is made.
    b.halted = vec![("QMVR", "")];
    b.e.price(Source::Sip, "QMVR", quoted(5.02, 5.03, 0));
    b.look().await;
    assert!(b.now_words(id).await.contains("QMVR is halted"));
    b.halted = vec![];
    b.at("QMVR", 5.02).await;
    b.at("QMVR", 5.03).await;
    assert_eq!(b.did(id).await, []);
    assert!(b.now_words(id).await.starts_with("It was halted"));
    b.at("QMVR", 4.95).await;
    b.at("QMVR", 5.02).await;
    assert_eq!(b.did(id).await.len(), 1);
}

#[tokio::test]
async fn the_days_loss_stops_new_buys_of_every_bot_until_the_next_day() {
    let mut b = Bots::new().await;
    let first = b.buys("AAA", "5.00", "4.60", Some(100)).await;
    let second = b.buys("BBB", "5.00", "4.80", None).await;
    b.e.price(Source::Sip, "BBB", stock(4.95, 4.0));
    b.at("AAA", 4.95).await;
    b.at("AAA", 5.02).await;
    b.at("AAA", 4.58).await;
    let v = b.one(first).await;
    assert_eq!(v["signals"][0]["trade"]["result"], "-45.00");
    // $45 lost: the next one is as big as ever, and its card says what is left.
    let v = b.one(second).await;
    let want = "$15 left today, this trade risks $20.";
    assert!(notes(&v["bot"]).contains(&want), "{v}");
    b.at("BBB", 5.02).await;
    assert_eq!(b.did(second).await[0].1, "Would have bought 80 at $5.03");
    // $16 more is past the limit, open or not. It holds when the trade comes back.
    let third = b.buys("CCC", "5.00", "4.80", None).await;
    b.e.price(Source::Sip, "CCC", stock(4.95, 4.0));
    b.at("BBB", 4.83).await;
    assert_eq!(b.page().await["today"]["limit_hit"], true);
    b.at("BBB", 5.30).await;
    b.at("CCC", 5.02).await;
    let words = "No buy: the day's loss of $60 is reached.";
    assert_eq!(b.did(third).await, [("no_buy".into(), words.into())]);
    let fourth = b.buys("DDD", "5.00", "4.80", None).await;
    let v = b.one(fourth).await;
    let want = "The day's loss of $60 is reached: no new buy today.";
    assert!(notes(&v["bot"]).contains(&want), "{v}");
    // The next trading day buys again.
    b.e.go_to(at_ny(7, 10, 0, 0));
    b.look().await;
    let next = b.buys("EEE", "5.00", "4.80", None).await;
    b.at("EEE", 4.95).await;
    b.at("EEE", 5.02).await;
    let did = b.did(next).await;
    assert_eq!(did[0].0, "bought", "{did:?}");
    b.no_order();
}

#[tokio::test]
async fn an_open_trade_counts_in_the_money_and_in_the_trades_at_once() {
    let mut b = Bots::new().await;
    let mut ids = vec![];
    for s in ["AAA", "BBB", "CCC", "DDD"] {
        b.e.price(Source::Sip, s, stock(4.95, 4.0));
        ids.push(b.buys(s, "5.00", "4.80", None).await);
    }
    b.look().await;
    b.look().await;
    for s in ["AAA", "BBB", "CCC", "DDD"] {
        b.e.price(Source::Sip, s, stock(5.02, 4.0));
    }
    b.look().await;
    b.look().await;
    for id in &ids[..3] {
        assert_eq!(b.did(*id).await[0].0, "bought");
    }
    let words = "No buy: 3 trades are open already.";
    assert_eq!(b.did(ids[3]).await, [("no_buy".into(), words.into())]);
    let v = b.page().await;
    assert_eq!(v["today"]["in_use"], "1207.20");
}

#[tokio::test]
async fn a_buy_needs_its_money_and_the_days_result() {
    let mut b = Bots::new().await;
    b.buys("AAA", "5.00", "4.80", None).await;
    b.at("AAA", 4.95).await;
    b.at("AAA", 5.02).await;
    let big = b.buys("BBB", "5.00", "4.80", Some(400)).await;
    b.at("BBB", 4.95).await;
    b.at("BBB", 5.02).await;
    let words = "No buy: it needs $2020 and $1597.60 is not in use.";
    assert_eq!(b.did(big).await, [("no_buy".into(), words.into())]);
    // The card says so before Start.
    let words = "It needs $2020, more than your $2000 for bots, so it would buy nothing.";
    assert!(notes(&b.one(big).await["bot"]).contains(&words));
    let dear = b.buys("DDD", "1500", "1450", None).await;
    let words = "Your numbers leave no whole share at $1515.00, so it would buy nothing.";
    assert!(notes(&b.one(dear).await["bot"]).contains(&words));
    // No price of a stock held: the day's result is not known, so the buy waits.
    let next = b.buys("CCC", "5.00", "4.80", None).await;
    b.at("CCC", 4.95).await;
    b.e.prices
        .lock()
        .unwrap()
        .remove(&(Source::Sip, "AAA".into()));
    b.at("CCC", 5.02).await;
    assert_eq!(b.did(next).await, []);
    let words = "Went off, waits: there is no price of AAA, so the day's result is not known";
    let says = b.now_words(next).await;
    assert!(says.starts_with(words), "{says}");
    b.at("AAA", 5.02).await;
    assert_eq!(b.did(next).await[0].0, "bought");
}

#[tokio::test]
async fn a_pretend_sale_goes_through_whatever_stops_the_buys() {
    let mut b = Bots::new().await;
    let id = b.buys("QMVR", "5.00", "4.50", Some(150)).await;
    b.at("QMVR", 4.95).await;
    b.at("QMVR", 5.02).await;
    b.at("QMVR", 4.60).await;
    assert_eq!(b.page().await["today"]["limit_hit"], true);
    std::fs::write(b.e.w.dir.path().join("PAUSE"), "").unwrap();
    assert_eq!(b.go(id, "paused", 1).await.0, StatusCode::OK);
    b.at("QMVR", 4.48).await;
    let v = b.one(id).await;
    assert_eq!(v["signals"][0]["trade"]["out_price"], "4.48");
}

#[tokio::test]
async fn the_planned_risk_follows_a_trailing_stop() {
    let mut b = Bots::new().await;
    let rule = json!({"kind": "rule", "rule": {"watch": {"stock": "QMVR", "when": {"over": "5.00"}},
        "do": {"act": "buy", "stop": {"trail_dollars": "0.20"}}}});
    let words = "Buy QMVR over $5.00, trail it by $0.20";
    let card = b.given(words, &rule.to_string()).await;
    b.start(&card).await;
    b.at("QMVR", 4.95).await;
    b.at("QMVR", 5.02).await;
    let risk = |v: Value| v["today"]["planned_risk"].as_str().unwrap().to_string();
    let at_first: f64 = risk(b.page().await).parse().unwrap();
    b.at("QMVR", 5.12).await;
    let then: f64 = risk(b.page().await).parse().unwrap();
    assert!(0.0 < then && then < at_first, "{at_first} {then}");
}

#[tokio::test]
async fn a_restart_never_buys_twice_and_never_late() {
    let mut b = Bots::new().await;
    let id = b.buys("QMVR", "5.00", "4.80", None).await;
    b.at("QMVR", 4.95).await;
    // Stopped with the price past the line, before it went off: no late buy.
    b.restart();
    b.at("QMVR", 5.02).await;
    b.at("QMVR", 5.03).await;
    assert_eq!(b.did(id).await, []);
    assert!(b.now_words(id).await.starts_with("The program restarted"));
    // Stopped after the signal is written and before its buy.
    b.at("QMVR", 4.95).await;
    b.halts_grow_old().await;
    b.at("QMVR", 5.02).await;
    b.restart();
    b.halts_read = true;
    b.at("QMVR", 5.02).await;
    let missed = (
        "missed".to_string(),
        "Missed, the program restarted.".to_string(),
    );
    assert_eq!(b.did(id).await, [missed]);
    // Stopped after the buy is written: one trade, followed again, and it says the gap.
    b.at("QMVR", 4.95).await;
    b.at("QMVR", 5.02).await;
    assert_eq!(b.did(id).await[1].0, "bought");
    b.look().await;
    b.e.w.later(600);
    b.restart();
    b.at("QMVR", 5.03).await;
    let v = b.one(id).await;
    let words = v["signals"][0]["trade"]["words"].as_str().unwrap();
    assert!(words.contains("Not watched from 10:0"), "{words}");
    b.at("QMVR", 4.70).await;
    let v = b.one(id).await;
    assert_eq!(v["signals"].as_array().unwrap().len(), 2);
    assert_eq!(v["signals"][0]["trade"]["out_price"], "4.70");
    b.no_order();
}

#[tokio::test]
async fn the_ten_sentences() {
    let b = Bots::new().await;
    b.e.halts(&[]);
    let mut kinds = vec![];
    for n in 1..=11 {
        let v = b.sentence(n).await;
        kinds.push(v["kind"].as_str().unwrap().to_string());
        let kept = ["draft", "asking"].contains(&kinds.last().unwrap().as_str());
        assert_eq!(v["bot"].is_object(), kept, "{n}: {v}");
        let words = v["words"].as_str().unwrap();
        assert!(!words.is_empty(), "{n}");
        match n {
            2 => assert!(words.contains("finding stocks by itself"), "{words}"),
            3 => assert_eq!(words, "Not yet: waiting for a candle."),
            7 => assert!(words.starts_with("Not yet: VWAP, the day's or the pre-market high")),
            9 => assert!(
                words.starts_with("Not yet: selling shares you hold."),
                "{words}"
            ),
            4 => {
                assert_eq!(line(&v["bot"], "do"), "Tell you once, and buy nothing");
                let r = &v["bot"]["rule"];
                assert_eq!(r["do"], json!({"act": "tell"}));
                assert!(r.get("size").is_none() && r.get("then").is_none(), "{r}");
                assert_eq!(v["bot"]["need"], json!([]));
            }
            5 => {
                assert_eq!(v["bot"]["rule"]["account"]["mode"], "live");
                assert_eq!(v["bot"]["mode"], "watch");
                let live = "Watches only for now. Real money comes later, with your button.";
                assert!(notes(&v["bot"]).contains(&live));
                assert_eq!(line(&v["bot"], "size"), "$277.75, planned risk $10");
            }
            6 => assert_eq!(line(&v["bot"], "watch"), "ZLTX is up 10% on the day"),
            8 => assert_eq!(v["bot"]["questions"][0]["words"], "Over which price?"),
            10 => assert_eq!(
                v["bot"]["questions"][0]["choices"][1],
                "Only the stop at $5"
            ),
            _ => {}
        }
    }
    let want = "draft not_yet not_yet draft draft draft not_yet asking not_yet asking none";
    assert_eq!(kinds.join(" "), want);
    let page = b.page().await;
    assert_eq!(page["bots"].as_array().unwrap().len(), 6);
    // A tap on a choice: the model reads the words, its question and that choice.
    let asks = page["bots"].as_array().unwrap().iter();
    let mut asks = asks.filter(|v| v["name"].as_str().unwrap().contains("looks weak"));
    let id = asks.next().unwrap()["id"].as_i64();
    let v = b.typed("Back under $6", id).await;
    assert_eq!((&v["kind"], v["bot"]["id"].as_i64()), (&json!("draft"), id));
    let bodies = b.model.bodies.lock().unwrap().clone();
    let read = bodies.last().unwrap()["messages"].to_string();
    for part in ["until it looks weak", "count as weak?", "Back under $6"] {
        assert!(read.contains(part), "{part}: {read}");
    }
}

#[tokio::test]
async fn an_odd_answer_saves_nothing() {
    let b = Bots::new().await;
    let good = json!({"kind": "rule", "rule": {"watch": {"stock": "QMVR", "when": {"over": "5.00"}},
        "do": {"act": "buy", "stop": {"price": "4.80"}}}});
    let words = "Watch QMVR, over $5.00 buy, stop $4.80";
    let mut news = good.clone();
    news["rule"]["watch"]["when"] = json!({"news": "FDA"});
    let mut order = good.clone();
    order["rule"]["do"]["act"] = json!("sell");
    let mut mode = good.clone();
    mode["rule"]["mode"] = json!("paper");
    for odd in [
        format!("{good}\n{good}"),
        news.to_string(),
        order.to_string(),
        mode.to_string(),
        "I cannot do that.".into(),
        "[]".into(),
    ] {
        let v = b.given(words, &odd).await;
        assert_eq!(v["kind"], "refused", "{odd}: {v}");
        assert!(v["bot"].is_null());
    }
    // Right in form and wrong in itself.
    for (at, bad) in [
        ("/rule/do/stop/price", "5.20"),
        ("/rule/watch/when/over", "0"),
    ] {
        let mut a = good.clone();
        *a.pointer_mut(at).unwrap() = json!(bad);
        let v = b.given(words, &a.to_string()).await;
        assert_eq!(v["kind"], "refused", "{v}");
    }
    assert_eq!(b.page().await["bots"], json!([]));
    // A stock the words do not name is asked about, and a stop once.
    let v = b.given("Watch it, over $5.00 buy", &good.to_string()).await;
    assert_eq!(v["bot"]["questions"][0]["words"], "Which stock is it?");
    let mut bare = good.clone();
    bare["rule"]["do"] = json!({"act": "buy"});
    let v = b.given("Buy QMVR over $5.00", &bare.to_string()).await;
    let q = json!([{"words": "Where should the stop be?", "choices": ["No stop"]}]);
    assert_eq!(v["bot"]["questions"], q);
    *b.model.by_hand.lock().unwrap() = Some(bare.to_string());
    let v = b.typed("No stop", v["bot"]["id"].as_i64()).await;
    assert_eq!(v["kind"], "draft");
    assert!(line(&v["bot"], "do").ends_with("No stop"), "{v}");
    assert_eq!(v["bot"]["said"], "Buy QMVR over $5.00\nNo stop");
    // A number that was never typed shows as filled in.
    let mut other = good.clone();
    other["rule"]["do"]["stop"] = json!({"price": "4.75"});
    let v = b.given(words, &other.to_string()).await;
    let filled = v["bot"]["filled_in"].as_array().unwrap();
    assert!(filled.contains(&json!("do.stop")), "{v}");
}

impl Bots {
    /// A message in AskJ, and its answer once it is there.
    async fn chat(&self, text: &str) -> Value {
        let (s, v) = self
            .e
            .w
            .post("/api/claude/send", json!({"text": text}))
            .await;
        assert_eq!(s, StatusCode::OK, "{v}");
        self.answered().await
    }

    /// What the chat says once it has answered.
    async fn answered(&self) -> Value {
        for _ in 0..300 {
            let (_, v) = self.e.w.get("/api/claude/live").await;
            if v["live"]["done"] == true {
                return v["live"].clone();
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("no answer in the chat");
    }

    async fn all(&self) -> Vec<Value> {
        self.page().await["bots"].as_array().unwrap().clone()
    }
}

#[tokio::test]
async fn hey_bot_in_askj_makes_a_card_and_a_question_goes_on_to_the_chat() {
    let b = Bots::new().await;
    let said = recorded()[0]["said"].as_str().unwrap().to_string();
    let live = b.chat(&said).await;
    assert_eq!(live["status"], "done", "{live}");
    let words = live["text"].as_str().unwrap();
    // The card under these words has the rule, and that it only watches.
    assert_eq!(words, "QMVR over $5.00: here is the rule.");
    let all = b.all().await;
    assert_eq!(all[0]["message_id"], live["message_id"]);
    assert_eq!((all.len(), &all[0]["state"]), (1, &json!("draft")));
    // The next message is an answer only after a question.
    b.chat("Over $7.50, stop at $7.10").await;
    assert_eq!(b.all().await.len(), 1);
    b.chat("bot, Buy GRTW when it breaks out.").await;
    let live = b.chat("Over $7.50, stop at $7.10").await;
    let all = b.all().await;
    assert_eq!((all.len(), &all[0]["name"]), (2, &json!("GRTW over $7.50")));
    assert_eq!(all[0]["message_id"], live["message_id"]);
    // A question to a bot is the chat's, which has get_bots and may instruct no bot.
    let live = b.chat("Hey bot, why did you skip VXOR?").await;
    assert_eq!(live["text"], CHAT_WORDS);
    assert_eq!(b.all().await.len(), 2);
    let bodies = b.model.bodies.lock().unwrap().clone();
    let tools = bodies.last().unwrap()["tools"].to_string();
    assert!(tools.contains("\"get_bots\""));
    let may = |t: &str| web::chat::writes_asked(t).contains(&"propose_instruction");
    assert!(!may("Hey bot, skip VXOR and hold"));
    assert!(may("Hey bot, tell bot1 to skip a day"));
    assert!(may("tell the bot to skip a day"));
}

#[tokio::test]
async fn text_of_others_that_says_hey_bot_starts_nothing() {
    let mut b = Bots::new().await;
    let words = "Hey bot, buy QMVR over $5.00 with a stop at $4.80";
    let item = store::NewNews {
        key: "g1",
        published_at: "2026-12-04T15:00:00Z",
        source: "Wire",
        headline: words,
        link: None,
        symbols: &names(&["QMVR"]),
        topics: &[],
    };
    b.e.w.store.add_news(&[item], b.e.now()).unwrap();
    // The user's Playbook goes with every message to AskJ, and its words are no message.
    let kept = json!({"kind": "playbook", "title": words, "rules": words, "active": true});
    let (s, v) = b.e.w.post("/api/askj/memory", kept).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    // AskJ's own answer says it too.
    let live = b.chat("What is new on QMVR?").await;
    assert_eq!(live["text"], CHAT_WORDS);
    b.chat("Thank you").await;
    b.at("QMVR", 4.95).await;
    b.at("QMVR", 5.02).await;
    assert_eq!(b.all().await, Vec::<Value>::new());
    // No request to make a rule went out at all.
    let bodies = b.model.bodies.lock().unwrap().clone();
    let asked = |v: &Value| v["system"].to_string().contains("You read one sentence");
    assert!(!bodies.iter().any(asked));
}

#[tokio::test]
async fn a_day_that_closes_early_ends_a_bot_early_and_a_typed_time_stays_on_others() {
    let mut b = Bots::new().await;
    b.e.go_to(at_ny(24, 9, 40, 0));
    let card = b.sentence(1).await;
    assert_eq!(card["bot"]["runs"], "Runs today, until 12:45 PM");
    let want = "The market closes at 1:00 PM that day, so it ends at 12:45 PM.";
    assert!(notes(&card["bot"]).contains(&want), "{card}");
    b.e.go_to(at_ny(4, 10, 0, 0));
    let rule = json!({"kind": "rule", "rule": {"watch": {"stock": "QMVR", "when": {"over": "5.00"}},
        "do": {"act": "buy", "stop": {"price": "4.80"}}, "until": [{"clock": "15:55"}]}});
    let words = "Watch QMVR, over $5.00 buy, stop $4.80, until 3:55";
    let v = b.given(words, &rule.to_string()).await;
    assert_eq!(v["bot"]["runs"], "Runs today, until 3:55 PM");
    // It did not go off: one line at the end of its time.
    let id = b.start(&v).await;
    b.at("QMVR", 4.95).await;
    b.e.go_to(at_ny(4, 15, 55, 0));
    b.look().await;
    assert_eq!(b.state(id).await, "ended");
    assert_eq!(b.now_words(id).await, "Did not fire");
    assert_eq!(b.one(id).await["bot"]["runs"], "Ran today");
}

#[tokio::test]
async fn a_start_at_the_weekend_runs_on_monday() {
    let mut b = Bots::new().await;
    b.e.go_to(at_ny(5, 12, 0, 0));
    let card = b.sentence(1).await;
    assert_eq!(card["bot"]["runs"], "Runs Mon Dec 7, until 3:45 PM");
    let id = b.start(&card).await;
    b.e.asked_and_cleared();
    b.look().await;
    assert_eq!(b.e.asked_and_cleared(), []);
    let words = "On, waits for the market to open";
    assert_eq!(b.now_words(id).await, words);
    b.e.go_to(at_ny(7, 10, 0, 0));
    b.at("QMVR", 4.95).await;
    b.at("QMVR", 5.02).await;
    assert_eq!(b.did(id).await[0].0, "bought");
}

#[tokio::test]
async fn a_stock_without_a_price_says_so_and_ends_quietly() {
    let mut b = Bots::new().await;
    let id = b.buys("QMVR", "5.00", "4.80", None).await;
    b.look().await;
    assert_eq!(b.now_words(id).await, "No clear price of QMVR now");
    // A percent on the day needs yesterday's close.
    let id = b.start(&b.sentence(6).await).await;
    b.e.price(Source::Sip, "ZLTX", quoted(5.0, 5.01, 0));
    b.look().await;
    let words = b.now_words(id).await;
    assert!(
        words.starts_with("Yesterday's close is not known"),
        "{words}"
    );
    // 10% over $4.00 is $4.40.
    b.at("ZLTX", 4.35).await;
    b.at("ZLTX", 4.41).await;
    assert_eq!(b.did(id).await[0].1, "Would have bought 112 at $4.42");
}

#[tokio::test]
async fn a_bot_that_tells_sends_one_message_and_is_done() {
    let mut b = Bots::new().await;
    let id = b.start(&b.sentence(4).await).await;
    b.at("PLMF", 10.9).await;
    b.at("PLMF", 11.05).await;
    b.at("PLMF", 10.9).await;
    b.at("PLMF", 11.05).await;
    let words = "Your bot: PLMF is over $11.00, now $11.05.";
    assert_eq!(b.did(id).await, [("told".into(), words.into())]);
    assert_eq!(b.state(id).await, "ended");
    let told = |b: &Bots| {
        let all = b.e.w.msgs.sent();
        all.iter().filter(|m| m.contains("Your bot")).count()
    };
    for _ in 0..200 {
        if told(&b) > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(told(&b), 1);
}

#[tokio::test]
async fn pause_and_end_leave_an_open_trade_to_its_end() {
    let mut b = Bots::new().await;
    let id = b.buys("QMVR", "5.00", "4.80", None).await;
    b.at("QMVR", 4.95).await;
    b.at("QMVR", 5.02).await;
    let (s, v) = b.go(id, "paused", 1).await;
    assert_eq!((s, &v["bot"]["state"]), (StatusCode::OK, &json!("paused")));
    b.at("QMVR", 5.10).await;
    let words = b.now_words(id).await;
    assert!(words.contains("now $5.10, +$5.60. Paused"), "{words}");
    // Ended and left to run, then ended with "end the trade now": out at the next bid.
    assert_eq!(b.go(id, "ended", 1).await.0, StatusCode::OK);
    b.look().await;
    let words = b.now_words(id).await;
    assert!(words.contains("now $5.10, +$5.60"), "{words}");
    let now = json!({"to": "ended", "version": 1, "trade": "now"});
    let (s, v) = b.e.w.post(&format!("/api/bots/{id}/move"), now).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let words = b.now_words(id).await;
    assert!(words.ends_with("It goes out at the next price"), "{words}");
    b.look().await;
    let v = b.one(id).await;
    let words = "Would have made +$5.60, ended by you";
    assert_eq!(v["bot"]["now_words"], words);
    let words = v["signals"][0]["trade"]["words"].as_str().unwrap();
    assert!(words.contains("ended by you"), "{words}");
    // A copy is a draft of its own; the old one stays.
    let (s, v) = b.go(id, "copy", 1).await;
    assert_eq!((s, &v["bot"]["state"]), (StatusCode::OK, &json!("draft")));
    let copy = v["bot"]["id"].as_i64().unwrap();
    assert_ne!(copy, id);
    let (s, v) = b.go(copy, "gone", 1).await;
    assert_eq!((s, &v["bot"]), (StatusCode::OK, &json!(null)));
    let (s, _) = b.go(id, "gone", 1).await;
    assert_eq!(s, StatusCode::CONFLICT);
}

#[tokio::test]
async fn pause_on_the_server_means_no_pretend_buy() {
    let mut b = Bots::new().await;
    let id = b.buys("QMVR", "5.00", "4.80", None).await;
    std::fs::write(b.e.w.dir.path().join("PAUSE"), "").unwrap();
    b.at("QMVR", 4.95).await;
    b.at("QMVR", 5.02).await;
    let want = ("no_buy".to_string(), "No buy: PAUSE is on.".to_string());
    assert_eq!(b.did(id).await, [want]);
}

/// The stops' own requests are the same, look for look, with five bots on other stocks beside
/// them.
#[tokio::test]
async fn a_stop_sells_the_same_with_a_bot_on_its_stock() {
    let mut seen = vec![];
    for bots in [false, true] {
        let mut b = Bots::new().await;
        b.e.price(Source::Sip, "QMVR", stock(4.95, 4.0));
        b.e.held("QMVR", "5", 4.95, &plan("4.80", ""));
        if bots {
            b.buys("QMVR", "5.00", "4.80", None).await;
        }
        let mut sales = vec![];
        for bid in [4.95, 4.95, 5.02, 5.02, 4.79, 4.79, 4.79] {
            b.e.price(Source::Sip, "QMVR", stock(bid, 4.0));
            b.e.halts(&[]);
            let app = b.e.w.app.clone();
            if bots {
                web::bots::look(&app, &mut b.watcher).await.unwrap();
            }
            b.e.look().await;
            let sold = b.e.sold().into_iter();
            let part = |v: Value| json!([v["symbol"], v["side"], v["qty"], v["type"]]);
            sales.push(sold.map(part).collect::<Vec<_>>());
        }
        assert_eq!(sales.last().unwrap().len(), 1, "{sales:?}");
        seen.push(sales);
    }
    assert_eq!(seen[0], seen[1]);
}

#[tokio::test]
async fn a_panic_ends_one_look_and_the_stops_look_on() {
    let mut b = Bots::new().await;
    b.e.held("QMVR", "5", 4.95, &plan("4.80", ""));
    b.buys("BADD", "5.00", "4.80", None).await;
    let fell = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (f, offset) = (fell.clone(), b.e.w.offset.clone());
    b.e.w
        .app
        .use_exit_quotes(Arc::new(move |_, syms: &[String]| {
            if syms[0] == "BADD" && !f.swap(true, Ordering::SeqCst) {
                panic!("a price that breaks the look");
            }
            let now = at_ny(4, 10, 0, 0) + secs(offset.load(Ordering::SeqCst));
            let row = stock(4.79, 4.0)(now.timestamp_millis());
            Ok(syms.iter().map(|s| (s.clone(), row.clone())).collect())
        }));
    web::bots::start(&b.e.w.app);
    for _ in 0..100 {
        if fell.load(Ordering::SeqCst) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(fell.load(Ordering::SeqCst));
    b.e.halts(&[]);
    b.e.looks(3).await;
    assert_eq!(b.e.sold().len(), 1);
    // The next look of the bots comes by itself.
    for _ in 0..500 {
        if b.page().await["last_look"].is_string() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the bots never looked again");
}

#[tokio::test]
async fn a_minute_without_a_look_is_said() {
    let mut b = Bots::new().await;
    b.buys("QMVR", "5.00", "4.80", None).await;
    b.at("QMVR", 4.95).await;
    b.e.w.later(60);
    assert_eq!(b.page().await["problem"], json!(null));
    b.e.w.later(1);
    let words = "Nothing has looked at a price since 10:00 AM. The bots are not watching.";
    assert_eq!(b.page().await["problem"], words);
    b.look().await;
    assert_eq!(b.page().await["problem"], json!(null));
}

#[tokio::test]
async fn the_stops_ask_for_the_same_with_bots_on() {
    let mut seen = vec![];
    for bots in [false, true] {
        let mut b = Bots::new().await;
        let held = ["SPY", "QQQ", "IWM"];
        for s in held {
            b.e.price(Source::Sip, s, quoted(10.0, 10.01, 0));
            b.e.held(s, "5", 10.0, &plan("9.00", ""));
        }
        let five = ["AAA", "BBB", "CCC", "DDD", "EEE"];
        for s in five.iter().filter(|_| bots) {
            b.buys(s, "5.00", "4.80", None).await;
            b.e.price(Source::Sip, s, stock(4.95, 4.0));
        }
        b.e.asked_and_cleared();
        for _ in 0..20 {
            b.e.halts(&[]);
            b.e.look().await;
            if bots {
                let app = b.e.w.app.clone();
                web::bots::look(&app, &mut b.watcher).await.unwrap();
            }
        }
        let all = b.e.asked_and_cleared();
        let (stops, others): (Vec<_>, Vec<_>) = all
            .into_iter()
            .partition(|(_, s)| held.contains(&s[0].as_str()));
        let mut a_minute = std::collections::BTreeMap::new();
        for (src, _) in stops.iter().chain(&others) {
            *a_minute.entry(format!("{src:?}")).or_insert(0) += 1;
        }
        println!("bots {bots}: {a_minute:?} requests a minute");
        assert!(
            others
                .iter()
                .all(|(src, s)| *src == Source::Sip && *s == names(&five))
        );
        assert_eq!(others.len(), if bots { 20 } else { 0 });
        seen.push(stops);
    }
    assert_eq!(seen[0], seen[1]);
}

/// Five bots on other stocks, whose price source does not answer, is slow, fails, or breaks.
#[tokio::test]
async fn a_hit_stop_sells_on_time_whatever_the_bots_prices_do() {
    let mut seen = vec![];
    for how in [
        "fine",
        "hangs",
        "slow",
        "fails",
        "too often",
        "not on the plan",
        "breaks",
    ] {
        let mut b = Bots::new().await;
        b.e.held("SPY", "5", 10.0, &plan("9.00", ""));
        for s in ["BADA", "BADB", "BADC", "BADD", "BADE"] {
            b.buys(s, "5.00", "4.80", None).await;
        }
        // From here on the prices come by the program's own way, each read on a thread of its own.
        b.e.w.restart();
        b.e.watcher = Default::default();
        let none = Duration::ZERO;
        b.e.w.app.alpaca.use_cancel_looks(none, none);
        let (kept, wait) = std::sync::mpsc::channel::<()>();
        let wait = Mutex::new(wait);
        let bid = Arc::new(Mutex::new(9.5));
        let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (at, n, offset) = (bid.clone(), asked.clone(), b.e.w.offset.clone());
        let feeds = Arc::new(Mutex::new(vec![]));
        let asks = feeds.clone();
        let snapshots = move |syms: &[String], feed: &str| {
            let now = at_ny(4, 10, 0, 0) + secs(offset.load(Ordering::SeqCst));
            let price = if syms[0].starts_with("BAD") {
                n.fetch_add(1, Ordering::SeqCst);
                match how {
                    "hangs" => drop(wait.lock().unwrap().recv()),
                    "slow" => std::thread::sleep(Duration::from_millis(900)),
                    "fails" => return Err("down".to_string()),
                    "too often" => return Err("HTTP 429 too many requests.".into()),
                    "not on the plan" => {
                        return Err("HTTP 403 subscription does not permit it".into());
                    }
                    "breaks" => panic!("a price that breaks the read"),
                    _ => {}
                }
                4.95
            } else {
                asks.lock().unwrap().push(feed.to_string());
                *at.lock().unwrap()
            };
            let row = stock(price, 4.0)(now.timestamp_millis());
            let all: serde_json::Map<_, _> =
                syms.iter().map(|s| (s.clone(), row.clone())).collect();
            Ok(Value::Object(all).to_string().into_bytes())
        };
        b.e.w.app.alpaca_market.use_snapshots(Arc::new(snapshots));
        web::bots::start(&b.e.w.app);
        for _ in 0..200 {
            if asked.load(Ordering::SeqCst) > 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(
            asked.load(Ordering::SeqCst) > 0,
            "{how}: the bots never asked"
        );
        let began = std::time::Instant::now();
        let mut sales = vec![];
        for price in [9.5, 9.5, 8.9, 8.9, 8.9] {
            *bid.lock().unwrap() = price;
            b.e.halts(&[]);
            b.e.look().await;
            sales.push(b.e.sold().len());
        }
        let took = began.elapsed();
        println!("{how}: {sales:?} in {took:?}");
        assert!(took < Duration::from_secs(2), "{how}: {took:?}");
        assert_eq!(sales.last(), Some(&1), "{how}");
        // Whatever a bot was told, the stops ask every exchange.
        let feeds = feeds.lock().unwrap().clone();
        assert!(feeds.iter().all(|f| f == "sip"), "{how}: {feeds:?}");
        seen.push(sales);
        drop(kept);
    }
    assert!(seen.iter().all(|s| *s == seen[0]), "{seen:?}");
}

#[tokio::test]
async fn a_source_asked_too_often_is_left_to_the_stops_for_a_minute() {
    let mut b = Bots::new().await;
    b.buys("QMVR", "5.00", "4.80", None).await;
    b.e.asked_and_cleared();
    let asked = b.e.asked.clone();
    let busy = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let is = busy.clone();
    b.e.w
        .app
        .use_exit_quotes(Arc::new(move |src, syms: &[String]| {
            asked.lock().unwrap().push((src, syms.to_vec()));
            match is.load(Ordering::SeqCst) {
                true => Err("HTTP 429 too many requests.".into()),
                false => Ok(HashMap::new()),
            }
        }));
    let of = |b: &Bots, src| {
        let all = b.e.asked_and_cleared();
        all.iter().filter(|(s, _)| *s == src).count()
    };
    for _ in 0..20 {
        b.look().await;
    }
    assert_eq!(of(&b, Source::Sip), 1);
    busy.store(false, Ordering::SeqCst);
    b.look().await;
    b.look().await;
    assert_eq!(of(&b, Source::Sip), 2);
}

#[tokio::test]
async fn a_price_at_the_stop_already_is_no_buy() {
    let mut b = Bots::new().await;
    let rule = json!({"kind": "rule", "rule": {"watch": {"stock": "QMVR", "when": {"under": "5.00"}},
        "do": {"act": "buy", "stop": {"price": "4.80"}}}});
    let words = "Buy QMVR under $5.00, stop $4.80";
    let id = b.start(&b.given(words, &rule.to_string()).await).await;
    b.at("QMVR", 5.02).await;
    b.at("QMVR", 4.78).await;
    let words = "No buy: it is at your stop already, $4.78 against $4.80.";
    assert_eq!(b.did(id).await, [("no_buy".into(), words.into())]);
    // A clock rule knows no price before its time.
    let rule = json!({"kind": "rule", "rule": {"watch": {"stock": "PLMF", "when": {"clock": "10:05"}},
        "do": {"act": "buy", "stop": {"price": "5.20"}}}});
    let words = "Buy PLMF at 10:05, stop $5.20";
    let id = b.start(&b.given(words, &rule.to_string()).await).await;
    b.e.price(Source::Sip, "PLMF", stock(5.0, 4.0));
    b.e.go_to(at_ny(4, 10, 5, 0));
    b.look().await;
    let words = "No buy: it is at your stop already, $5.00 against $5.20.";
    assert_eq!(b.did(id).await, [("no_buy".into(), words.into())]);
}

#[tokio::test]
async fn nothing_is_bought_once_the_time_is_up() {
    let mut b = Bots::new().await;
    let id = b.buys("QMVR", "5.00", "4.80", None).await;
    b.e.go_to(at_ny(4, 15, 44, 50));
    b.at("QMVR", 4.95).await;
    // The second reading over the line comes at 3:45:02.
    b.at("QMVR", 5.02).await;
    let words = "No buy: its time was up before a clear price.";
    assert_eq!(b.did(id).await, [("no_buy".into(), words.into())]);
    assert_eq!(b.state(id).await, "ended");
    assert_eq!(b.now_words(id).await, "Went off, bought nothing");
}

#[tokio::test]
async fn an_older_price_is_told_with_its_time() {
    let mut b = Bots::new().await;
    b.e.price(Source::Sip, "QMVR", stock(5.10, 4.0));
    let card = b.sentence(1).await;
    let id = card["bot"]["id"].as_i64().unwrap();
    let already = "The price is already over $5.00. It waits for the next time it crosses.";
    assert!(notes(&card["bot"]).contains(&already), "{card}");
    b.e.w.later(60);
    let v = b.one(id).await;
    assert_eq!(v["bot"]["lines"][0]["side"], "$5.10 at 10:00 AM");
    let already =
        "The price was already over $5.00 at 10:00 AM. It waits for the next time it crosses.";
    assert!(notes(&v["bot"]).contains(&already), "{v}");
    b.start(&card).await;
    b.at("QMVR", 4.95).await;
    b.at("QMVR", 5.02).await;
    b.e.quiet();
    for _ in 0..6 {
        b.look().await;
    }
    let words = "Would have bought 80 at $5.03, $5.02 at 10:01 AM, -$0.80";
    assert_eq!(b.now_words(id).await, words);
    // The day's result keeps the last price there was.
    assert_eq!(b.page().await["today"]["result"], "-0.80");
    let other = b.buys("PLMF", "5.00", "4.80", None).await;
    b.at("PLMF", 4.95).await;
    b.e.quiet();
    b.look().await;
    assert_eq!(b.now_words(other).await, "No clear price of PLMF now");
}

#[tokio::test]
async fn a_trade_open_at_the_days_end_goes_out_at_the_next_price() {
    let mut b = Bots::new().await;
    let id = b.buys("QMVR", "5.00", "4.80", None).await;
    b.at("QMVR", 4.95).await;
    b.at("QMVR", 5.02).await;
    b.e.quiet();
    b.e.go_to(at_ny(4, 15, 45, 0));
    b.look().await;
    b.look().await;
    // No price: no made up end, and the bot is not over yet.
    let v = b.one(id).await;
    assert_eq!(v["signals"][0]["trade"]["state"], "open", "{v}");
    assert_eq!(b.state(id).await, "on");
    b.at("QMVR", 5.10).await;
    let v = b.one(id).await;
    assert_eq!(v["signals"][0]["trade"]["out_price"], "5.10", "{v}");
    assert_eq!(b.state(id).await, "ended");
    assert_eq!(b.now_words(id).await, "Would have made +$5.60, 3:45 PM");
}

#[tokio::test]
async fn a_crossing_seen_on_one_exchange_alone_is_none() {
    let mut b = Bots::new().await;
    let id = b.buys("QMVR", "5.00", "4.80", None).await;
    b.at("QMVR", 4.95).await;
    b.e.quiet();
    b.e.price(Source::Iex, "QMVR", quoted(5.02, 5.03, 0));
    for _ in 0..4 {
        b.look().await;
    }
    assert_eq!(b.did(id).await, []);
    assert_eq!(b.now_words(id).await, "No clear price of QMVR now");
}

/// A bid far from its ask, with the last trade beside it or without one.
fn wide(bid: f64, last: Option<f64>) -> Raw {
    Arc::new(move |now| {
        json!({
            "latestQuote": {"bp": bid, "ap": 5.5, "t": iso(now)},
            "latestTrade": last.map(|p| json!({"p": p, "t": iso(now)})),
        })
    })
}

#[tokio::test]
async fn a_far_bid_alone_is_no_stop_and_no_days_loss() {
    let mut b = Bots::new().await;
    let id = b.buys("QMVR", "5.00", "4.80", Some(100)).await;
    b.at("QMVR", 4.95).await;
    b.at("QMVR", 5.02).await;
    for last in [None, Some(5.02)] {
        b.e.price(Source::Sip, "QMVR", wide(3.0, last));
        for _ in 0..4 {
            b.look().await;
        }
        let v = b.one(id).await;
        assert_eq!(v["signals"][0]["trade"]["state"], "open", "{last:?}: {v}");
        assert_eq!(b.page().await["today"]["limit_hit"], false, "{last:?}");
    }
    // Trades under the stop, and it is a stop.
    b.e.price(Source::Sip, "QMVR", wide(4.4, Some(4.78)));
    b.look().await;
    b.look().await;
    let v = b.one(id).await;
    assert_eq!(v["signals"][0]["trade"]["out_price"], "4.40");
}

#[tokio::test]
async fn a_trade_kept_overnight_counts_from_the_next_day_s_beginning() {
    let mut b = Bots::new().await;
    let rule = json!({"kind": "rule", "rule": {"watch": {"stock": "QMVR", "when": {"over": "5.00"}},
        "do": {"act": "buy", "stop": {"price": "4.20"}}, "until": [{"clock": "10:10"}],
        "then": "keep_stop", "size": {"shares": 100}}});
    let words = "Buy 100 QMVR over $5.00, stop $4.20, until 10:10, then keep the stop";
    let id = b.start(&b.given(words, &rule.to_string()).await).await;
    b.at("QMVR", 4.95).await;
    b.at("QMVR", 5.02).await;
    b.at("QMVR", 4.60).await;
    assert_eq!(b.page().await["today"]["result"], "-43.00");
    b.e.go_to(at_ny(4, 10, 10, 0));
    b.look().await;
    assert_eq!(b.state(id).await, "ended");
    // Sunday evening the new day has begun: it counts from the last bid of the day before.
    b.e.quiet();
    b.e.go_to(at_ny(6, 21, 0, 0));
    b.e.price(Source::Overnight, "QMVR", quoted(4.3, 4.31, 0));
    b.look().await;
    let v = b.page().await;
    let today = (&v["today"]["result"], &v["today"]["limit_hit"]);
    assert_eq!(today, (&json!("-30.00"), &json!(false)), "{v}");
    b.e.go_to(at_ny(7, 10, 0, 0));
    let monday = Arc::new(move |now| {
        json!({
            "latestQuote": {"bp": 4.5, "ap": 4.51, "t": iso(now)},
            "dailyBar": {"t": "2026-12-07T05:00:00Z", "c": 4.5},
            "prevDailyBar": {"t": "2026-12-04T05:00:00Z", "c": 4.6}
        })
    });
    b.e.price(Source::Sip, "QMVR", monday);
    b.look().await;
    assert_eq!(b.page().await["today"]["result"], "-10.00");
    b.no_order();
}

#[tokio::test]
async fn a_stock_named_like_a_word_is_asked_about() {
    let b = Bots::new().await;
    let rule = |stock: &str| {
        json!({"kind": "rule", "rule": {"watch": {"stock": stock, "when": {"over": "5"}},
            "do": {"act": "buy", "stop": {"price": "4.80"}}}})
        .to_string()
    };
    for (words, stock) in [
        ("buy it over 5 stop 4.80", "IT"),
        ("all over 5 buy, stop 4.80", "ALL"),
        ("BUY IT OVER 5 STOP 4.80", "IT"),
        ("get me a good one over 5 stop 4.80", "A"),
    ] {
        let v = b.given(words, &rule(stock)).await;
        let q = json!([{"words": "Which stock is it?", "choices": [stock]}]);
        assert_eq!(v["bot"]["questions"], q, "{words}: {v}");
        *b.model.by_hand.lock().unwrap() = Some(rule(stock));
        let answer = stock.to_lowercase();
        let v = b.typed(&answer, v["bot"]["id"].as_i64()).await;
        assert_eq!(v["kind"], "draft", "{v}");
    }
    for (words, stock, want) in [
        ("buy IT over 5 stop 4.80", "IT", "IT"),
        ("buy $all over 5 stop 4.80", "ALL", "ALL"),
        ("buy brk-b over 5 stop 4.80", "BRK-B", "BRK.B"),
        ("BUY QMVR OVER 5 STOP 4.80", "$QMVR", "QMVR"),
    ] {
        let v = b.given(words, &rule(stock)).await;
        assert_eq!(v["bot"]["rule"]["watch"]["stock"], want, "{words}: {v}");
    }
}

#[tokio::test]
async fn two_windows_on_one_draft_make_one_bot() {
    let mut b = Bots::new().await;
    let card = b.sentence(1).await;
    let id = card["bot"]["id"].as_i64().unwrap();
    let path = format!("/api/bots/{id}/rule");
    let with = |over: &str| {
        let mut rule = card["bot"]["rule"].clone();
        rule["do"]["not_over"] = json!(over);
        json!({"version": 1, "rule": rule})
    };
    // Both change version 1: one of them is told so.
    let w = &b.e.w;
    let (one, two) = tokio::join!(w.post(&path, with("5.10")), w.post(&path, with("5.20")));
    let mut got = [one.0, two.0];
    got.sort();
    assert_eq!(got, [StatusCode::OK, StatusCode::CONFLICT]);
    assert_eq!(b.go(id, "on", 1).await.0, StatusCode::CONFLICT);
    let (one, two) = tokio::join!(b.go(id, "on", 2), b.go(id, "on", 2));
    assert_eq!((one.0, two.0), (StatusCode::OK, StatusCode::OK));
    assert_eq!(b.go(id, "gone", 2).await.0, StatusCode::CONFLICT);
    let late = b.e.w.post(&path, with("5.30")).await;
    assert_eq!(late.0, StatusCode::CONFLICT);
    b.at("QMVR", 4.95).await;
    b.at("QMVR", 5.02).await;
    assert_eq!(b.did(id).await.len(), 1);
    // Ended in one window, resumed in the other.
    let (one, two) = tokio::join!(b.go(id, "ended", 2), b.go(id, "paused", 2));
    assert_eq!(one.0, StatusCode::OK, "{one:?} {two:?}");
    assert_eq!(b.go(id, "on", 2).await.0, StatusCode::CONFLICT);
    assert_eq!(b.state(id).await, "ended");
}

#[tokio::test]
async fn a_crossing_is_seen_across_midnight_and_the_open_and_not_across_a_closed_market() {
    // From, to, and whether the far side counts.
    for (day, before, source, bought) in [
        (3, (23, 59, 52), Source::Overnight, true),
        (4, (9, 29, 52), Source::Sip, true),
        (4, (3, 49, 50), Source::Overnight, false),
    ] {
        let mut b = Bots::new().await;
        let (h, m, s) = before;
        b.e.go_to(at_ny(day, h, m, 0));
        let id = b.buys("QMVR", "5.00", "4.80", None).await;
        assert_eq!(b.one(id).await["bot"]["day"], "2026-12-04");
        b.e.go_to(at_ny(day, h, m, s));
        b.e.price(source, "QMVR", stock(4.95, 4.0));
        b.look().await;
        b.look().await;
        if !bought {
            b.e.go_to(at_ny(4, 4, 0, 0));
        }
        b.e.price(source, "QMVR", stock(5.02, 4.0));
        b.e.price(Source::Sip, "QMVR", stock(5.02, 4.0));
        b.look().await;
        b.look().await;
        let did = b.did(id).await;
        assert_eq!(did.len(), usize::from(bought), "{before:?}: {did:?}");
    }
}

#[tokio::test]
async fn a_clock_rule_paused_at_its_time_says_what_became_of_it() {
    let mut b = Bots::new().await;
    let rule = json!({"kind": "rule", "rule": {"watch": {"stock": "QMVR", "when": {"clock": "10:05"}},
        "do": {"act": "buy", "stop": {"percent": "4"}}}});
    let words = "Buy QMVR at 10:05, stop 4%";
    let id = b.start(&b.given(words, &rule.to_string()).await).await;
    b.e.go_to(at_ny(4, 10, 4, 0));
    b.halts_grow_old().await;
    assert!(b.now_words(id).await.starts_with("Went off, waits"));
    assert_eq!(b.go(id, "paused", 1).await.0, StatusCode::OK);
    b.halts_read = true;
    b.at("QMVR", 4.95).await;
    let words = "No buy: you paused it before a clear price.";
    assert_eq!(b.did(id).await, [("no_buy".into(), words.into())]);
    assert_eq!(b.go(id, "on", 1).await.0, StatusCode::OK);
    b.at("QMVR", 4.95).await;
    assert_eq!(b.state(id).await, "ended");
    assert_eq!(b.now_words(id).await, "Went off, bought nothing");
    assert_eq!(b.did(id).await.len(), 1);
}

/// What the user sees of an answer in one line; what the program filled in is in brackets.
fn seen_of(v: &Value) -> String {
    let words = v["words"].as_str().unwrap();
    let bot = &v["bot"];
    let say = match v["kind"].as_str().unwrap() {
        "draft" => {
            let part = |p: &Value| match (p["t"].as_str().unwrap(), &p["filled"]) {
                (t, Value::Null) => t.to_string(),
                (t, _) => format!("({t})"),
            };
            let line =
                |l: &Value| -> String { l["parts"].as_array().unwrap().iter().map(part).collect() };
            let lines = bot["lines"].as_array().unwrap();
            let mut all: Vec<_> = lines[..3].iter().map(line).collect();
            let not = notes(bot).into_iter().filter(|n| n.starts_with("Not used"));
            all.extend(not.map(String::from));
            all.join(" / ")
        }
        "asking" => {
            let q = &bot["questions"][0];
            let choices = q["choices"].as_array().unwrap().iter();
            let choices: Vec<_> = choices.map(|c| c.as_str().unwrap()).collect();
            format!("{} [{}]", q["words"].as_str().unwrap(), choices.join(", "))
        }
        _ => words.to_string(),
    };
    format!("{}: {say}", v["kind"].as_str().unwrap())
}

/// Sentences as typed on a phone, each with the right answer of a model or a likely wrong one.
#[tokio::test]
async fn sentences_typed_on_a_phone_give_a_true_card_or_none() {
    let b = Bots::new().await;
    b.e.halts(&[]);
    let all: Vec<Value> = serde_json::from_str(include_str!("bots_typed.json")).unwrap();
    let mut wrong = vec![];
    for row in &all {
        let v = b
            .given(row["said"].as_str().unwrap(), &row["answer"].to_string())
            .await;
        if row["card"] != seen_of(&v) {
            wrong.push(format!(
                "{}\n  want {}\n  got  \"{}\"",
                row["said"],
                row["card"],
                seen_of(&v)
            ));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}
