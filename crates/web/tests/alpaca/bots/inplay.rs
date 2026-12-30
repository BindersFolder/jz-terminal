//! AskJ's list: who changes it, how long it lasts, what it asks for and what AskJ is given.

use super::*;

/// A model that answers `text` to everything and keeps what it was asked.
struct Says {
    text: &'static str,
    bodies: Mutex<Vec<Value>>,
    /// It thinks as long as this is on.
    slow: std::sync::atomic::AtomicBool,
    /// The connection breaks before the answer.
    breaks: std::sync::atomic::AtomicBool,
}

const FOUR: &str = "Palmfield won an order. It is worth $40.5 million. Buy it now. Do not wait.";

impl web::chat::ChatModel for Says {
    fn model(&self) -> String {
        "claude-haiku-4-5".into()
    }

    fn call(
        &self,
        body: &Value,
        _betas: &[&str],
        _on_text: &mut dyn FnMut(&str),
    ) -> Result<claude::Streamed, claude::StreamError> {
        self.bodies.lock().unwrap().push(body.clone());
        while self.slow.load(std::sync::atomic::Ordering::SeqCst) {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        if self.breaks.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(claude::StreamError {
                message: "the connection broke".into(),
                usage: Default::default(),
                model: String::new(),
            });
        }
        Ok(claude::Streamed {
            content: vec![json!({"type": "text", "text": self.text})],
            stop_reason: "end_turn".into(),
            model: body["model"].as_str().unwrap().into(),
            usage: claude::Usage {
                input: 500,
                output: 60,
                ..Default::default()
            },
            ..Default::default()
        })
    }
}

struct Page {
    b: Bots,
    says: Arc<Says>,
}

impl Page {
    async fn new() -> Self {
        let says = Arc::new(Says {
            text: FOUR,
            bodies: Default::default(),
            slow: Default::default(),
            breaks: Default::default(),
        });
        let p = Self {
            b: Bots::new().await,
            says,
        };
        p.b.e.w.app.set_chat_model(p.says.clone());
        p
    }

    fn restart(&mut self) {
        self.b.restart();
        self.b.e.w.app.set_chat_model(self.says.clone());
    }

    async fn tap(&self, b: Value) -> (StatusCode, Value) {
        self.b.e.w.post("/api/inplay", b).await
    }

    async fn add(&self, sym: &str) -> Value {
        let (s, v) = self.tap(json!({"do": "add", "symbol": sym})).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        v
    }

    async fn page(&self) -> Value {
        let (s, v) = self.b.e.w.get("/api/inplay").await;
        assert_eq!(s, StatusCode::OK, "{v}");
        v
    }

    async fn on(&self) -> Vec<String> {
        listed(&self.page().await)
    }

    async fn stock(&self, sym: &str) -> Value {
        let path = format!("/api/inplay/stock?symbol={sym}");
        let (s, v) = self.b.e.w.get(&path).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        v
    }

    /// Looks on until nothing more is on its way to the model or a broker.
    async fn settled(&mut self) {
        self.b.look().await;
        tokio::time::sleep(Duration::from_millis(80)).await;
    }

    fn asked(&self) -> Vec<String> {
        let all = self.says.bodies.lock().unwrap();
        let text = |b: &Value| b["messages"][0]["content"].as_str().unwrap().to_string();
        all.iter().map(text).collect()
    }

    fn news(&self, source: &str, sym: &str, headline: &str, ago: i64) {
        let at = self.b.e.now() - secs(ago);
        let item = store::NewNews {
            key: &format!("{source}:{sym}:{headline}"),
            published_at: &store::stamp(at),
            source,
            headline,
            link: Some(&format!(
                "https://news.example/{}",
                headline.replace(' ', "-")
            )),
            symbols: &names(&[sym]),
            topics: &[],
        };
        self.b.e.w.store.add_news(&[item], at).unwrap();
    }

    fn feed(&self, frame: Value) {
        self.b.e.w.app.schwab_stream_feed(&frame);
    }

    /// A book a cent wide of thirty prices a side, `age` seconds old, with `wall` shares ten
    /// cents over $5.00.
    fn book(&self, sym: &str, age: i64, wall: i64) {
        self.book_of("NASDAQ_BOOK", sym, age, wall);
    }

    fn book_of(&self, service: &str, sym: &str, age: i64, wall: i64) {
        let at = self.b.e.now().timestamp_millis() - age * 1000;
        let level = |c: i64| {
            let shares = if c == 510 { wall } else { 300 };
            json!({"0": c as f64 / 100.0, "1": shares, "2": 3})
        };
        let bids: Vec<_> = (0..30).map(|i| level(499 - i)).collect();
        let asks: Vec<_> = (0..30).map(|i| level(500 + i)).collect();
        self.feed(json!({"data": [{"service": service, "timestamp": at,
            "content": [{"key": sym, "1": at, "2": bids, "3": asks}]}]}));
    }

    fn quote(&self, sym: &str, last: f64, volume: i64) {
        let at = self.b.e.now().timestamp_millis();
        self.feed(
            json!({"data": [{"service": "LEVELONE_EQUITIES", "timestamp": at, "content": [
            {"key": sym, "1": 4.99, "2": 5.0, "3": last, "8": volume, "9": 100, "12": 4.0,
             "34": at, "35": at}]}]}),
        );
    }
}

fn listed(v: &Value) -> Vec<String> {
    let all = v["list"].as_array().unwrap().iter();
    all.map(|l| l["symbol"].as_str().unwrap().to_string())
        .collect()
}

fn texts(stock: &Value) -> Vec<(&str, &str)> {
    let all = stock["words"].as_array().unwrap().iter();
    all.map(|w| (w["about"].as_str().unwrap(), w["text"].as_str().unwrap()))
        .collect()
}

#[tokio::test]
async fn a_tap_puts_three_on_the_list_and_a_fourth_finds_it_full() {
    let p = Page::new().await;
    let empty = p.page().await;
    assert_eq!((&empty["max"], listed(&empty)), (&json!(3), vec![]));
    let one = p.add(" qmvr ").await;
    let row = &one["list"][0];
    let at = store::stamp(p.b.e.now());
    let want = json!({"symbol": "QMVR", "name": null, "added_at": at, "price": null,
        "change_pct": null, "price_at": null, "state": "Holdings not read"});
    assert_eq!(row, &want);
    p.add("PLMF").await;
    p.add("GRTW").await;
    // One that is there stays as it is.
    p.b.e.w.later(60);
    assert_eq!(p.add("QMVR").await["list"][0], want);
    let full = json!({"full": true, "list": ["QMVR", "PLMF", "GRTW"]});
    let (s, v) = p.tap(json!({"do": "add", "symbol": "ZLTX"})).await;
    assert_eq!((s, v), (StatusCode::CONFLICT, full.clone()));
    assert_eq!(p.on().await, ["QMVR", "PLMF", "GRTW"]);
    // A swap takes the place of the one it names. One that is not there makes no room.
    let swap = |sym: &str, out: &str| json!({"do": "swap", "symbol": sym, "out": out});
    let (s, v) = p.tap(swap("ZLTX", "PLMF")).await;
    assert_eq!(
        (s, listed(&v)),
        (StatusCode::OK, names(&["QMVR", "ZLTX", "GRTW"]))
    );
    let (s, _) = p.tap(swap("AAA", "PLMF")).await;
    assert_eq!(s, StatusCode::CONFLICT);
    let (_, v) = p.tap(swap("GRTW", "QMVR")).await;
    assert_eq!(listed(&v), ["QMVR", "ZLTX", "GRTW"]);
    // Off the list, also one that was not on it.
    for sym in ["ZLTX", "ZLTX"] {
        let (s, v) = p.tap(json!({"do": "remove", "symbol": sym})).await;
        assert_eq!((s, listed(&v)), (StatusCode::OK, names(&["QMVR", "GRTW"])));
    }
    for bad in [
        json!({"do": "add", "symbol": "NOT A STOCK"}),
        json!({"do": "add", "symbol": "SPY   261218C00700000"}),
        json!({"do": "add", "symbol": "BRK-B"}),
        json!({"do": "add", "symbol": "ABCDEFGHIJK"}),
        json!({"do": "swap", "symbol": "AAA"}),
        json!({"do": "clear", "symbol": "AAA"}),
        json!({"do": "add"}),
    ] {
        let (s, v) = p.tap(bad.clone()).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{bad} {v}");
    }
    assert_eq!(p.on().await, ["QMVR", "GRTW"]);
}

#[tokio::test]
async fn only_who_is_signed_in_sees_or_changes_the_list() {
    let p = Page::new().await;
    for (method, path, body) in [
        ("GET", "/api/inplay", None),
        ("GET", "/api/inplay/stock?symbol=QMVR", None),
        (
            "POST",
            "/api/inplay",
            Some(json!({"do": "add", "symbol": "QMVR"})),
        ),
        ("POST", "/api/inplay/read", Some(json!({"symbol": "QMVR"}))),
    ] {
        let (s, _) = p.b.e.w.call(method, path, body, false).await;
        assert_eq!(s, StatusCode::UNAUTHORIZED, "{method} {path}");
    }
    assert_eq!(p.on().await, Vec::<String>::new());
    assert_eq!(p.asked(), Vec::<String>::new());
}

#[tokio::test]
async fn the_list_outlives_a_restart_and_ends_at_eight_of_its_trading_day() {
    let mut p = Page::new().await;
    p.add("QMVR").await;
    p.restart();
    assert_eq!(p.on().await, ["QMVR"]);
    p.b.e.go_to(at_ny(4, 19, 59, 59));
    assert_eq!(p.on().await, ["QMVR"]);
    p.b.e.go_to(at_ny(4, 20, 0, 0));
    assert_eq!(p.on().await, Vec::<String>::new());
    // Friday after 8 PM and on the weekend: until Monday at 8 PM.
    p.add("PLMF").await;
    p.b.e.go_to(at_ny(6, 12, 0, 0));
    p.add("GRTW").await;
    p.b.e.go_to(at_ny(7, 19, 59, 59));
    assert_eq!(p.on().await, ["PLMF", "GRTW"]);
    p.b.e.go_to(at_ny(7, 20, 0, 0));
    assert_eq!(p.on().await, Vec::<String>::new());
}

#[tokio::test]
async fn every_window_hears_of_a_changed_list() {
    let mut p = Page::new().await;
    let mut hears = p.b.e.w.app.news_live.subscribe();
    let mut heard = || std::iter::from_fn(|| hears.try_recv().ok()).collect::<Vec<_>>();
    p.add("QMVR").await;
    assert_eq!(heard(), [json!({"list": ["QMVR"]})]);
    p.add("QMVR").await;
    p.b.look().await;
    assert_eq!(heard(), Vec::<Value>::new());
    p.tap(json!({"do": "swap", "symbol": "PLMF", "out": "QMVR"}))
        .await;
    assert_eq!(heard(), [json!({"list": ["PLMF"]})]);
    // At 8 PM nobody taps: the loop says it, once.
    p.b.e.go_to(at_ny(4, 19, 59, 58));
    p.b.look().await;
    p.b.look().await;
    assert_eq!(heard(), [json!({"list": []})]);
    // On the live connection it is an event of its own.
    let cookie = p.b.e.w.cookie.lock().unwrap().clone();
    let req = common::request("GET", "/api/news/stream", None, cookie);
    let res = web::router(p.b.e.w.app.clone()).oneshot(req).await.unwrap();
    let mut body = res.into_body().into_data_stream();
    p.add("GRTW").await;
    let mut said = String::new();
    while !said.contains("GRTW") {
        use futures_core::Stream as _;
        let next = std::future::poll_fn(|cx| std::pin::Pin::new(&mut body).poll_next(cx));
        let next = tokio::time::timeout(Duration::from_secs(5), next).await;
        said.push_str(&String::from_utf8_lossy(&next.unwrap().unwrap().unwrap()));
    }
    assert!(said.contains("event: inplay\n"), "{said}");
    assert!(said.contains(r#"data: {"list":["GRTW"]}"#), "{said}");
}

#[tokio::test]
async fn listed_stocks_are_priced_in_the_bots_own_read() {
    let mut p = Page::new().await;
    for s in ["QMVR", "PLMF", "AAA"] {
        p.b.e.price(Source::Sip, s, stock(5.0, 4.0));
    }
    // No bot and no list: nothing is asked.
    p.b.look().await;
    assert_eq!(p.b.e.asked_and_cleared(), []);
    p.add("QMVR").await;
    p.b.look().await;
    let one = (Source::Sip, names(&["QMVR"]));
    assert_eq!(p.b.e.asked_and_cleared(), [one]);
    let row = p.page().await["list"][0].clone();
    assert_eq!(
        (&row["price"], &row["change_pct"]),
        (&json!(5.0), &json!(25.0))
    );
    assert_eq!(row["price_at"], store::stamp(p.b.e.now()));
    // A bot's stock and the list's: one read for all, and the bot goes by its own.
    p.b.e.price(Source::Sip, "AAA", stock(4.9, 4.0));
    p.b.e.w.app.set_chat_model(p.b.model.clone());
    let id = p.b.buys("AAA", "5.00", "4.80", Some(10)).await;
    p.add("PLMF").await;
    p.b.e.asked_and_cleared();
    p.b.look().await;
    let all = (Source::Sip, names(&["AAA", "PLMF", "QMVR"]));
    assert_eq!(p.b.e.asked_and_cleared(), [all]);
    assert_eq!(p.b.state(id).await, "on");
    assert_eq!(p.b.did(id).await, []);
    // The last price stays when a read brings none, with its time.
    p.b.e.quiet();
    p.b.look().await;
    assert_eq!(p.page().await["list"][0]["price"], 5.0);
}

#[tokio::test]
async fn the_list_is_looked_at_from_four_in_the_morning_to_eight() {
    let mut p = Page::new().await;
    p.b.e.go_to(at_ny(3, 20, 5, 0));
    p.add("QMVR").await;
    let mut asks = vec![];
    for (d, h, m) in [
        (3, 22, 0),
        (4, 3, 59),
        (4, 4, 0),
        (4, 9, 0),
        (4, 16, 30),
        (4, 19, 59),
        (4, 20, 0),
    ] {
        p.b.e.go_to(at_ny(d, h, m, 0));
        p.b.e.price(Source::Sip, "QMVR", stock(5.0, 4.0));
        p.b.e.asked_and_cleared();
        p.b.look().await;
        asks.push(p.b.e.asked_and_cleared().len());
    }
    assert_eq!(asks, [0, 0, 1, 1, 1, 1, 0]);
}

/// What the stops' watcher reads in some looks, with these on the list and their page open.
async fn stops_reads(list: &[&str]) -> (Vec<(Source, Vec<String>)>, usize) {
    let mut p = Page::new().await;
    p.b.e.price(Source::Sip, "SPY", stock(10.0, 9.0));
    p.b.e.held("SPY", "10", 10.0, &plan("9.00", "12.00"));
    p.b.e.looks(2).await;
    for s in list {
        p.b.e.price(Source::Sip, s, stock(5.0, 4.0));
        p.add(s).await;
        p.b.look().await;
        p.stock(s).await;
    }
    let mut asked = vec![];
    p.b.e.asked_and_cleared();
    for _ in 0..5 {
        p.b.e.look().await;
        asked.extend(p.b.e.asked_and_cleared());
        p.b.look().await;
        p.b.e.asked_and_cleared();
    }
    (asked, p.b.e.sold().len())
}

#[tokio::test]
async fn the_real_stops_read_the_same_with_a_list_and_without() {
    let with = stops_reads(&["QMVR", "PLMF", "GRTW"]).await;
    assert_eq!(with, stops_reads(&[]).await);
    assert_eq!(with.0.len(), 5);
    assert!(with.0.iter().all(|(_, syms)| syms == &["SPY"]));
}

#[tokio::test]
async fn the_line_under_the_book_needs_two_fresh_books() {
    let p = Page::new().await;
    let v = p.stock("QMVR").await;
    let why = json!("Connecting to Schwab");
    assert_eq!((&v["book"], &v["book_why"]), (&json!(null), &why));
    assert_eq!((&v["tape"], &v["tape_why"]), (&json!(null), &why));
    assert_eq!(v["listed"], false);
    p.book("QMVR", 0, 24_000);
    let v = p.stock("QMVR").await;
    assert_eq!(
        (&v["book"]["line"], &v["book_why"]),
        (&json!(null), &json!(null))
    );
    assert_eq!(v["book"]["age_s"], 0);
    assert_eq!(v["book"]["bids"].as_array().unwrap().len(), 10);
    assert_eq!(v["book"]["bids"][0], json!({"price": 4.99, "size": 300.0}));
    assert_eq!(v["book"]["asks"][0], json!({"price": 5.0, "size": 300.0}));
    p.b.e.w.later(5);
    p.book("QMVR", 0, 24_000);
    let v = p.stock("QMVR").await;
    assert_eq!(v["book"]["line"], "Sell wall 24,000 at $5.10");
    // Gone from the next book.
    p.b.e.w.later(1);
    p.book("QMVR", 0, 300);
    let v = p.stock("QMVR").await;
    assert_eq!(v["book"]["line"], "No sell wall up to $5.10");
    // A book over five seconds old is shown with its age and without a line.
    p.b.e.w.later(6);
    let v = p.stock("QMVR").await;
    assert_eq!(
        (&v["book"]["line"], &v["book"]["age_s"]),
        (&json!(null), &json!(6))
    );
    assert_eq!(v["book"]["asks"].as_array().unwrap().len(), 10);
    let (s, _) = (p.b.e.w.post("/api/setup/schwab/signout", json!({}))).await;
    assert_eq!(s, StatusCode::OK);
    // At once, for the stock whose book was just there as well.
    for s in ["QMVR", "PLMF"] {
        let (v, none) = (p.stock(s).await, json!(null));
        let why = json!("Schwab is signed out");
        assert_eq!((&v["book"], &v["tape"]), (&none, &none), "{s}");
        assert_eq!((&v["book_why"], &v["tape_why"]), (&why, &why), "{s}");
    }
}

/// The page shows both services' prices as one book, so it is as old as the older of the two.
#[tokio::test]
async fn a_book_half_of_which_is_old_is_an_old_book() {
    let p = Page::new().await;
    p.stock("QMVR").await;
    p.book_of("NYSE_BOOK", "QMVR", 0, 24_000);
    for _ in 0..2 {
        p.b.e.w.later(3);
        p.book("QMVR", 0, 300);
        p.stock("QMVR").await;
    }
    let book = p.stock("QMVR").await["book"].clone();
    assert_eq!(book["asks"][0]["size"], 600.0);
    assert_eq!((&book["age_s"], &book["line"]), (&json!(6), &json!(null)));
    p.book_of("NYSE_BOOK", "QMVR", 0, 300);
    let book = p.stock("QMVR").await["book"].clone();
    let none = json!("No sell wall up to $5.10");
    assert_eq!((&book["age_s"], &book["line"]), (&json!(0), &none));
}

#[tokio::test]
async fn the_loop_notes_the_books_of_listed_stocks() {
    let mut p = Page::new().await;
    p.add("QMVR").await;
    // Nobody has the page open while the first book comes.
    p.b.e.w.later(3);
    p.book("QMVR", 0, 24_000);
    p.b.e.w.offset.fetch_sub(3, Ordering::SeqCst);
    p.b.look().await;
    p.b.e.w.later(5);
    p.book("QMVR", 0, 24_000);
    let v = p.stock("QMVR").await;
    assert_eq!(v["book"]["line"], "Sell wall 24,000 at $5.10");
}

#[tokio::test]
async fn the_line_under_the_trades_is_of_the_last_minute() {
    let p = Page::new().await;
    p.add("QMVR").await;
    p.stock("QMVR").await;
    p.quote("QMVR", 5.0, 10_000);
    p.b.e.w.later(1);
    p.quote("QMVR", 5.0, 21_224);
    p.b.e.w.later(1);
    p.quote("QMVR", 4.99, 28_400);
    let v = p.stock("QMVR").await;
    assert_eq!(v["tape"]["line"], json!(null));
    assert_eq!(v["tape"]["trades"].as_array().unwrap().len(), 3);
    let newest = &v["tape"]["trades"][0];
    let at = store::stamp(p.b.e.now());
    let want = json!({"at": at, "price": 4.99, "size": 7_176.0, "side": "sell"});
    assert_eq!(newest, &want);
    // The stream's own last trade is the price while the loop has not looked.
    assert_eq!(
        (&v["price"], &v["change_pct"]),
        (&json!(4.99), &json!(24.75))
    );
    p.b.e.w.later(18);
    let v = p.stock("QMVR").await;
    let line = "Last 20 seconds 18,400, 61% at the ask";
    assert_eq!(
        (&v["tape"]["line"], &v["tape"]["age_s"]),
        (&json!(line), &json!(18))
    );
    p.b.e.w.later(40);
    let v = p.stock("QMVR").await;
    assert_eq!(v["tape"]["line"], "Last minute 18,400, 61% at the ask");
}

#[tokio::test]
async fn a_stock_put_on_the_list_has_its_news_told_in_two_sentences() {
    let mut p = Page::new().await;
    p.news(
        "GLOBENEWSWIRE",
        "PLMF",
        "Palmfield Foods wins an order",
        3_600,
    );
    p.news(
        "GLOBENEWSWIRE",
        "PLMF",
        "Palmfield Foods opened a plant",
        90_000,
    );
    p.news("GLOBENEWSWIRE", "GRTW", "Grantwater moves its office", 60);
    p.news("ALPACA", "PLMF", "Planted for the screen only", 60);
    // No news of the last day: nothing is asked.
    p.add("QMVR").await;
    p.settled().await;
    assert_eq!(p.asked(), Vec::<String>::new());
    p.add("PLMF").await;
    p.settled().await;
    let asked = p.asked();
    let want = "PLMF was put on the list. Its news of the last day:\n\
                <headline at=\"Dec 4 9:00 AM\">Palmfield Foods wins an order</headline>\n";
    assert_eq!(asked, [want]);
    let v = p.stock("PLMF").await;
    let two = "Palmfield won an order. It is worth $40.5 million.";
    assert_eq!(texts(&v), [("added", two)]);
    // The screen shows all of its news, and says which goes to no AI.
    let news = v["news"].as_array().unwrap().iter();
    let news: Vec<_> = news
        .map(|n| (n["headline"].as_str().unwrap(), n["screen_only"] == true))
        .collect();
    let want = [
        ("Planted for the screen only", true),
        ("Palmfield Foods wins an order", false),
        ("Palmfield Foods opened a plant", false),
    ];
    assert_eq!(news, want);
    assert_eq!(
        v["news"][1]["link"],
        "https://news.example/Palmfield-Foods-wins-an-order"
    );
    // The model the user chose for live reads, a short answer, no tools and none of the chat.
    let body = p.says.bodies.lock().unwrap()[0].clone();
    let live = web::chat::ChatSettings::from_store(&p.b.e.w.store).live_model;
    assert_eq!(body["model"], live);
    assert_eq!(body["max_tokens"], 240);
    assert!(body.get("tools").is_none(), "{body}");
    // Off and on again: its news was told once already.
    p.tap(json!({"do": "remove", "symbol": "PLMF"})).await;
    p.b.e.w.later(60);
    p.add("PLMF").await;
    p.settled().await;
    assert_eq!(p.asked().len(), 1);
}

#[tokio::test]
async fn at_most_five_headlines_go_to_askj() {
    let mut p = Page::new().await;
    for i in 1..=7 {
        p.news(
            "GLOBENEWSWIRE",
            "PLMF",
            &format!("Palmfield order number {i}"),
            i * 60,
        );
    }
    p.add("PLMF").await;
    p.settled().await;
    p.settled().await;
    let asked = p.asked();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].matches("<headline ").count(), 5, "{}", asked[0]);
    assert!(asked[0].contains("number 1<") && !asked[0].contains("number 6<"));
}

#[tokio::test]
async fn a_new_headline_is_told_once_and_an_hour_without_news_costs_nothing() {
    let mut p = Page::new().await;
    p.add("PLMF").await;
    p.add("QMVR").await;
    p.settled().await;
    p.b.e.w.later(600);
    p.news("GLOBENEWSWIRE", "PLMF", "Palmfield Foods wins an order", 0);
    p.settled().await;
    let want = "PLMF is on the list. New just now:\n\
                <headline at=\"Dec 4 10:10 AM\">Palmfield Foods wins an order</headline>\n";
    assert_eq!(p.asked(), [want]);
    assert_eq!(texts(&p.stock("PLMF").await)[0].0, "news");
    assert_eq!(texts(&p.stock("QMVR").await), []);
    // The same story from another source, sent again, and after a restart.
    p.news(
        "PRNEWSWIRE",
        "PLMF",
        "UPDATE: Palmfield Foods Wins an Order!",
        0,
    );
    p.settled().await;
    p.restart();
    p.news("BUSINESSWIRE", "PLMF", "Palmfield Foods wins an order.", 0);
    p.settled().await;
    // Notices, lists, advertisements, another stock's news and what is for the screen only.
    for (source, sym, headline) in [
        (
            "NASDAQ-HALTS",
            "PLMF",
            "HALT PLMF · Palmfield Foods · NASDAQ · reason code LUDP",
        ),
        (
            "GLOBENEWSWIRE",
            "PLMF",
            "12 Consumer Stocks Moving In Friday's Session",
        ),
        (
            "GLOBENEWSWIRE",
            "PLMF",
            "SHAREHOLDER ALERT: A Firm Reminds Investors of Palmfield",
        ),
        ("GLOBENEWSWIRE", "GRTW", "Grantwater moves its office"),
        ("ALPACA", "PLMF", "Planted for the screen only"),
    ] {
        p.news(source, sym, headline, 0);
    }
    for _ in 0..(3600 / 3) {
        p.b.look().await;
    }
    p.settled().await;
    assert_eq!(p.asked().len(), 1, "{:?}", p.asked());
    // The next one is new.
    p.news(
        "GLOBENEWSWIRE",
        "PLMF",
        "Palmfield Foods names a new chief",
        0,
    );
    p.settled().await;
    assert_eq!(p.asked().len(), 2);
    assert!(!p.asked().concat().contains("Planted"));
}

#[tokio::test]
async fn nothing_of_money_or_the_book_goes_along_with_a_headline() {
    let mut p = Page::new().await;
    p.b.e.price(Source::Sip, "PLMF", stock(5.0, 4.0));
    p.b.e.held("PLMF", "137", 4.31, &plan("4.00", "6.50"));
    p.add("PLMF").await;
    p.book("PLMF", 0, 24_321);
    p.quote("PLMF", 5.0, 10_000);
    p.stock("PLMF").await;
    p.settled().await;
    p.news("GLOBENEWSWIRE", "PLMF", "Palmfield Foods wins an order", 0);
    p.settled().await;
    let all = p.says.bodies.lock().unwrap().clone();
    assert_eq!(all.len(), 1);
    let all = json!(all).to_string();
    for own in ["137", "4.31", "4.00", "6.50", "24321", "10000", "playbook"] {
        assert!(!all.to_lowercase().contains(own), "{own}: {all}");
    }
}

#[tokio::test]
async fn read_it_sends_what_read_live_feed_now_sends() {
    let p = Page::new().await;
    p.book("QMVR", 0, 24_000);
    p.quote("QMVR", 5.0, 10_000);
    let (s, v) =
        p.b.e
            .w
            .post("/api/inplay/read", json!({"symbol": "qmvr"}))
            .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let two = "Palmfield won an order. It is worth $40.5 million.";
    let word = json!({"at": store::stamp(p.b.e.now()), "text": two, "about": "read"});
    assert_eq!(v["word"], word);
    let own = json!({"symbol": "QMVR"});
    let (s, v) = p.b.e.w.post("/api/askj/digest", own).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let bodies = p.says.bodies.lock().unwrap().clone();
    let age = |b: &Value| {
        // The age of the book is told in milliseconds of the moment.
        let text = b.to_string();
        let digits = |c: char| c.is_ascii_digit();
        text.split(digits).collect::<String>()
    };
    assert_eq!(age(&bodies[0]), age(&bodies[1]));
    assert!(bodies[0].to_string().contains("telemetry_data"));
    // It stays with the stock, on the list or not.
    assert_eq!(texts(&p.stock("QMVR").await), [("read", two)]);
}

#[tokio::test]
async fn at_the_days_limit_only_the_words_stop() {
    let mut p = Page::new().await;
    p.news("GLOBENEWSWIRE", "PLMF", "Palmfield Foods wins an order", 60);
    p.add("PLMF").await;
    p.settled().await;
    let cost = p.page().await["cost"].clone();
    let list = cost["list_usd"].as_f64().unwrap();
    assert!(list > 0.0 && cost["askj_usd"] == cost["list_usd"], "{cost}");
    assert_eq!(cost["words_off"], json!(null));
    // The chat's own cost is AskJ's and not the list's.
    let limit = cost["limit_usd"].as_f64().unwrap();
    let day = "2026-12-04";
    let st = p.b.e.w.store.clone();
    st.record_claude_usage(day, "claude-haiku-4-5", [1, 1, 0, 0], limit, 0, "chat")
        .unwrap();
    let cost = p.page().await["cost"].clone();
    assert_eq!(cost["list_usd"], list);
    assert!(cost["askj_usd"].as_f64().unwrap() > limit);
    let off = format!("AskJ's words are off until tomorrow, ${limit:.2} used");
    assert_eq!(cost["words_off"], off);
    let (s, v) =
        p.b.e
            .w
            .post("/api/inplay/read", json!({"symbol": "PLMF"}))
            .await;
    assert_eq!(
        (s, &v["error"]),
        (StatusCode::TOO_MANY_REQUESTS, &json!(off))
    );
    p.news(
        "GLOBENEWSWIRE",
        "PLMF",
        "Palmfield Foods names a new chief",
        0,
    );
    p.b.e.price(Source::Sip, "QMVR", stock(5.0, 4.0));
    p.add("QMVR").await;
    p.settled().await;
    assert_eq!(p.asked().len(), 1);
    let v = p.page().await;
    assert_eq!(
        (listed(&v), &v["list"][1]["price"]),
        (names(&["PLMF", "QMVR"]), &json!(5.0))
    );
}

/// Another request may hold what is left of the limit for a while: that is not the day's end.
#[tokio::test]
async fn a_headline_that_comes_while_another_request_holds_the_room_is_told_after_it() {
    let slow = std::sync::atomic::Ordering::SeqCst;
    let mut p = Page::new().await;
    p.says.slow.store(true, slow);
    p.news("GLOBENEWSWIRE", "PLMF", "Palmfield Foods wins an order", 60);
    p.add("PLMF").await;
    p.settled().await;
    let mut body = p.says.bodies.lock().unwrap()[0].clone();
    let model = body["model"].as_str().unwrap().to_string();
    let held = web::chat::request_bound(&model, &body);
    body["messages"][0]["content"] = json!("");
    let least = web::chat::request_bound(&model, &body);
    // Room for one more call when the first is over, and none before.
    let st = p.b.e.w.store.clone();
    let limit = web::chat::ChatSettings::from_store(&st).daily_limit;
    let spent = limit - held - 0.9 * least;
    st.record_claude_usage("2026-12-04", &model, [1, 1, 0, 0], spent, 0, "chat")
        .unwrap();
    let wait = "AskJ's words wait: another request holds the rest of today's limit";
    assert_eq!(p.page().await["cost"]["words_off"], wait);
    p.news(
        "GLOBENEWSWIRE",
        "PLMF",
        "Palmfield Foods names a new chief",
        0,
    );
    p.news("GLOBENEWSWIRE", "QMVR", "Quillmere opens a plant", 30);
    p.settled().await;
    assert_eq!(p.asked().len(), 1);
    p.says.slow.store(false, slow);
    p.settled().await;
    p.settled().await;
    let asked = p.asked();
    assert_eq!(asked.len(), 2, "{asked:?}");
    assert!(asked[1].contains("names a new chief") && !asked[1].contains("wins an order"));
}

/// A stock put on the list in that while has its newest headlines told after it.
#[tokio::test]
async fn a_stock_added_while_the_room_is_held_has_its_newest_news_told_after_it() {
    let slow = std::sync::atomic::Ordering::SeqCst;
    let mut p = Page::new().await;
    p.says.slow.store(true, slow);
    p.news("GLOBENEWSWIRE", "PLMF", "Palmfield Foods wins an order", 60);
    p.news("GLOBENEWSWIRE", "QMVR", "Quillmere opens a plant", 30);
    p.news("GLOBENEWSWIRE", "QMVR", "Quillmere moves its office", 7_200);
    p.add("PLMF").await;
    p.settled().await;
    let body = p.says.bodies.lock().unwrap()[0].clone();
    let model = body["model"].as_str().unwrap().to_string();
    let st = p.b.e.w.store.clone();
    let limit = web::chat::ChatSettings::from_store(&st).daily_limit;
    let spent = limit - 1.7 * web::chat::request_bound(&model, &body);
    st.record_claude_usage("2026-12-04", &model, [1, 1, 0, 0], spent, 0, "chat")
        .unwrap();
    p.add("QMVR").await;
    p.settled().await;
    assert_eq!(p.asked().len(), 1);
    p.says.slow.store(false, slow);
    p.settled().await;
    p.settled().await;
    let asked = p.asked();
    assert_eq!(asked.len(), 2, "{asked:?}");
    // It is its first telling: all of the last day, and not the newest alone.
    let first = "QMVR was put on the list. Its news of the last day:";
    assert!(asked[1].starts_with(first), "{}", asked[1]);
    assert!(asked[1].contains("opens a plant") && asked[1].contains("moves its office"));
}

/// Of two headlines in one look the first takes the room: the second waits, and is told once.
#[tokio::test]
async fn a_headline_refused_before_it_was_sent_is_sent_later() {
    let slow = std::sync::atomic::Ordering::SeqCst;
    let mut p = Page::new().await;
    p.add("PLMF").await;
    p.add("QMVR").await;
    p.settled().await;
    let model = {
        let set = web::chat::ChatSettings::from_store(&p.b.e.w.store);
        (set.live_model, set.daily_limit)
    };
    let body = json!({"model": model.0, "max_tokens": 240, "system": "x".repeat(700),
        "messages": [{"role": "user", "content": "x".repeat(200)}]});
    let spent = model.1 - 1.7 * web::chat::request_bound(&model.0, &body);
    let st = p.b.e.w.store.clone();
    st.record_claude_usage("2026-12-04", &model.0, [1, 1, 0, 0], spent, 0, "chat")
        .unwrap();
    p.says.slow.store(true, slow);
    p.news("GLOBENEWSWIRE", "PLMF", "Palmfield Foods wins an order", 0);
    p.news("GLOBENEWSWIRE", "QMVR", "Quillmere opens a plant", 0);
    p.settled().await;
    p.settled().await;
    assert_eq!(p.asked().len(), 1, "{:?}", p.asked());
    p.says.slow.store(false, slow);
    for _ in 0..3 {
        p.b.e.w.later(60);
        p.settled().await;
    }
    let mut asked = p.asked();
    asked.sort();
    assert_eq!(asked.len(), 2, "{asked:?}");
    assert!(asked[0].contains("wins an order") && asked[1].contains("opens a plant"));
}

/// The answer that never came may have been paid for: it is not asked for again.
#[tokio::test]
async fn a_headline_that_was_sent_is_never_sent_again() {
    let mut p = Page::new().await;
    p.add("PLMF").await;
    p.settled().await;
    p.says.breaks.store(true, Ordering::SeqCst);
    p.news("GLOBENEWSWIRE", "PLMF", "Palmfield Foods wins an order", 0);
    p.settled().await;
    p.says.breaks.store(false, Ordering::SeqCst);
    for _ in 0..3 {
        p.b.e.w.later(60);
        p.settled().await;
    }
    assert_eq!(p.asked().len(), 1);
}

/// Both taps are answered with the one reading that was paid for.
#[tokio::test]
async fn two_taps_on_read_it_are_one_reading() {
    let p = Page::new().await;
    p.book("QMVR", 0, 24_000);
    p.says.slow.store(true, Ordering::SeqCst);
    let read = || {
        let own = json!({"symbol": "QMVR"});
        p.b.e.w.post("/api/inplay/read", own)
    };
    let both = async { tokio::join!(read(), read()) };
    let go_on = async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        p.says.slow.store(false, Ordering::SeqCst);
    };
    let ((one, two), ()) = tokio::join!(both, go_on);
    assert_eq!(p.asked().len(), 1);
    assert_eq!((one.0, &one.1["word"]), (StatusCode::OK, &two.1["word"]));
    assert_eq!(texts(&p.stock("QMVR").await).len(), 1);
    // The next tap is a reading of its own.
    assert_eq!(read().await.0, StatusCode::OK);
    assert_eq!(p.asked().len(), 2);
}

/// The coach reads on and on: what was said of the news stays.
#[tokio::test]
async fn many_readings_do_not_push_out_what_was_said_of_the_news() {
    let mut p = Page::new().await;
    p.news("GLOBENEWSWIRE", "PLMF", "Palmfield Foods wins an order", 60);
    p.add("PLMF").await;
    p.settled().await;
    for _ in 0..61 {
        let own = json!({"symbol": "PLMF"});
        let (s, v) = p.b.e.w.post("/api/inplay/read", own).await;
        assert_eq!(s, StatusCode::OK, "{v}");
    }
    let v = p.stock("PLMF").await;
    let said = texts(&v);
    assert_eq!((said.len(), said[59].0), (60, "added"));
}

/// The accounts as told, without Moomoo's: whether that is set up is the machine's to say.
fn accounts(v: &Value) -> Vec<Value> {
    let mut all = v["accounts"].as_array().unwrap().clone();
    all.retain(|a| !a["name"].as_str().unwrap().starts_with("Moomoo"));
    all
}

#[tokio::test]
async fn every_account_is_named_and_why_it_was_not_read() {
    let mut p = Page::new().await;
    p.b.look().await;
    p.add("QMVR").await;
    let row = |name: &str, why: &str| json!({"name": name, "read_at": null, "why": why});
    let live = row("Alpaca LIVE", "orders are off, not read");
    let v = p.stock("QMVR").await;
    let yet = vec![
        live,
        row("Schwab LIVE", "not read yet: open Accounts"),
        row("Alpaca PAPER", "not read yet"),
    ];
    assert_eq!((accounts(&v), &v["yours_why"]), (yet, &json!(null)));
    assert_eq!(v["state"], "Holdings not read");
    tokio::time::sleep(Duration::from_millis(200)).await;
    let v = p.stock("QMVR").await;
    let read_at = store::stamp(p.b.e.now());
    let paper = &accounts(&v)[2];
    assert_eq!(
        (&paper["read_at"], &paper["why"]),
        (&json!(read_at), &json!(null))
    );
    assert_eq!(v["state"], "Schwab not read");
    // One that is not signed in is none that is waited for, and is named all the same.
    schwab::keep::save_app(p.b.e.w.dir.path(), "test-id", "test-secret").unwrap();
    let (s, _) = (p.b.e.w.post("/api/setup/schwab/signout", json!({}))).await;
    assert_eq!(s, StatusCode::OK);
    let v = p.stock("QMVR").await;
    assert_eq!(accounts(&v)[1], row("Schwab LIVE", "signed out"));
    assert_eq!(v["state"], "Nothing yet");
    // Without the list of halts nobody knows whether it trades.
    p.b.halts_grow_old().await;
    p.stock("QMVR").await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(p.page().await["list"][0]["state"], "Halts not read");
}

#[tokio::test]
async fn orders_that_were_not_read_are_not_told_as_none() {
    let p = Page::new().await;
    p.b.e.fake().hold("QMVR", 100.0, 4.5);
    let part = Some(("GET", "status=open"));
    *p.b.e.w.peek.fail_once.lock().unwrap() = part;
    p.stock("QMVR").await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let v = p.stock("QMVR").await;
    assert!(p.b.e.w.peek.fail_once.lock().unwrap().is_none());
    let one = &v["yours"][0];
    assert_eq!(
        (&one["shares"], &one["orders"]),
        (&json!(100.0), &json!(null))
    );
    let why = v["yours_why"].as_str().unwrap();
    assert!(
        why.starts_with("Alpaca") && why.contains("PAPER: ") && why.contains("read failed"),
        "{why}"
    );
}

#[tokio::test]
async fn a_stop_that_would_not_sell_is_not_shown_as_a_stop() {
    let mut p = Page::new().await;
    p.b.e.price(Source::Sip, "SPY", stock(10.0, 9.0));
    p.b.e.held("SPY", "100", 10.0, &plan("9.70", "12.00"));
    let seen = async |p: &Page| {
        p.stock("SPY").await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        let one = p.stock("SPY").await["yours"][0].clone();
        json!([one["stop"], one["target"], one["stop_why"]])
    };
    p.b.e.look().await;
    assert_eq!(seen(&p).await, json!([9.7, 12.0, null]));
    // The keys reach another account now.
    p.b.e.fake().set_number("PA3OTHER0001");
    p.b.e.w.later(60);
    p.b.e.looks(2).await;
    let one = seen(&p).await;
    assert_eq!((&one[0], &one[1]), (&json!(null), &json!(null)), "{one}");
    let why = one[2].as_str().unwrap();
    assert!(
        why.starts_with("Stop $9.70: ") && why.contains("NOT watched"),
        "{why}"
    );
}

#[tokio::test]
async fn a_stop_of_a_buy_that_did_not_fill_says_so() {
    let p = Page::new().await;
    p.b.e.bought("10", "10.00", &plan("9.70", "")).await;
    p.stock("SPY").await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let one = p.stock("SPY").await["yours"][0].clone();
    assert_eq!((&one["shares"], &one["stop"]), (&json!(0.0), &json!(null)));
    assert_eq!(one["stop_why"], "Stop $9.70: Starts when your buy fills.");
    assert_eq!(one["orders"][0]["side"], "buy");
}

#[tokio::test]
async fn what_the_user_holds_is_told_with_its_stop_and_read_only_while_somebody_looks() {
    let mut p = Page::new().await;
    p.b.e.price(Source::Sip, "QMVR", stock(5.0, 4.0));
    p.b.e.held("QMVR", "100", 4.5, &plan("4.00", "6.00"));
    p.add("QMVR").await;
    // Nobody looks at a stock: no account is read for the list.
    let sent = |p: &Page| p.b.e.fake().count("GET");
    let before = sent(&p);
    for _ in 0..20 {
        p.b.look().await;
        p.page().await;
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(sent(&p), before);
    // Not read is said, and is never told as nothing held.
    let v = p.stock("QMVR").await;
    assert_eq!(v["yours"], json!([]), "{v}");
    assert_eq!(accounts(&v)[2]["why"], "not read yet");
    tokio::time::sleep(Duration::from_millis(200)).await;
    let one = sent(&p) - before;
    assert!(one > 0);
    for _ in 0..5 {
        p.b.e.w.later(1);
        let v = p.stock("QMVR").await;
        let want = json!([{"broker": "Alpaca", "mode": "PAPER", "account": v["yours"][0]["account"],
            "read_at": v["yours"][0]["read_at"], "shares": 100.0, "average": 4.5, "stop": 4.0,
            "target": 6.0, "stop_why": null, "orders": []}]);
        assert_eq!((&v["yours"], &v["yours_why"]), (&want, &json!(null)));
        assert!(v["yours"][0]["read_at"].is_string());
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(sent(&p) - before, one, "one look is kept ten seconds");
    let state = async |p: &Page| p.page().await["list"][0]["state"].clone();
    assert_eq!(state(&p).await, "You hold 100 on paper");
    // Read more than a minute ago, it is told with its time, until somebody looks again.
    p.b.e.w.later(120);
    let old = state(&p).await.to_string();
    assert!(old.starts_with("\"You held 100 on paper at 10:0"), "{old}");
    p.stock("QMVR").await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(state(&p).await, "You hold 100 on paper");
    // Another stock: read, and nothing is held.
    let v = p.stock("PLMF").await;
    assert_eq!((&v["yours"], &v["yours_why"]), (&json!([]), &json!(null)));
    assert_eq!(p.b.e.sold(), Vec::<Value>::new());
}

#[tokio::test]
async fn a_halted_stock_says_since_when() {
    let mut p = Page::new().await;
    p.b.halted = vec![("QMVR", "")];
    p.add("QMVR").await;
    p.b.look().await;
    assert_eq!(p.page().await["list"][0]["state"], "Halted 9:31");
}
