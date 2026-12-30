//! The halt lines' route, with Alpaca's stream and Nasdaq's halt list made up.

use std::sync::atomic::{AtomicI64, Ordering};

use super::*;

struct Eye {
    w: World,
    secs: Arc<AtomicI64>,
}

fn ny(day: u32, h: u32, m: u32, s: i64) -> DateTime<Utc> {
    calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, day).unwrap(), h, m)
        + chrono::Duration::seconds(s)
}

fn band(sym: &str, up: f64, down: f64, letter: &str, at: DateTime<Utc>) -> Value {
    json!({"T": "l", "S": sym, "u": up, "d": down, "i": letter, "t": at.to_rfc3339(), "z": "C"})
}

impl Eye {
    /// Wednesday 9:29:50, with the full feed carrying three stocks. ABCD closed at $2.50 the day
    /// before, LMNO at $10 and WXYZ, which has not traded today, at $1.
    async fn new() -> Self {
        let secs = Arc::new(AtomicI64::new(ny(23, 9, 29, 50).timestamp()));
        let s = secs.clone();
        let w = world_at(
            Arc::new(move || DateTime::from_timestamp(s.load(Ordering::SeqCst), 0).unwrap()),
            Arc::new(Fake::default()),
        );
        w.set_up().await;
        let (s, v) = w
            .post(
                "/api/setup/vendor",
                json!({
                    "vendor": "alpaca",
                    "key": "PKMADEUPHALTLINES0001",
                    "secret": "made-up-halt-lines-secret-00000001"
                }),
            )
            .await;
        assert_eq!(s, StatusCode::OK, "{v}");
        w.app.alpaca_market.use_snapshots(Arc::new(|_, _| {
            let bar = |day: u32, c: f64| json!({"t": format!("2026-12-{day}T05:00:00Z"), "c": c});
            let row = |now: Value, before: Value| json!({"latestTrade": {"p": 5.0}, "dailyBar": now, "prevDailyBar": before});
            Ok(json!({
                "ABCD": row(bar(23, 9.99), bar(22, 2.5)),
                "LMNO": row(bar(23, 11.0), bar(22, 10.0)),
                "WXYZ": row(bar(22, 1.0), bar(21, 4.0)),
            })
            .to_string()
            .into_bytes())
        }));
        let e = Self { w, secs };
        for sym in ["ABCD", "LMNO", "WXYZ"] {
            e.scanned(sym, "COE");
        }
        let (s, v) = e.w.get("/api/alpaca/quotes?symbols=ABCD,LMNO,WXYZ").await;
        assert_eq!(s, StatusCode::OK, "{v}");
        let quote = |s: &str| json!({"T": "q", "S": s, "bp": 5.0, "ap": 5.01});
        e.hear(json!([quote("ABCD"), quote("LMNO"), quote("WXYZ")]));
        e
    }

    /// The scanner has the stock's kind and nothing else of it.
    fn scanned(&self, sym: &str, kind: &str) {
        let print = web::scanner::feed::Print {
            symbol: sym.into(),
            last: None,
            bid: None,
            ask: None,
            prev_close: None,
            change_pct: None,
            volume: None,
            high: None,
            low: None,
            open: None,
            week52_high: None,
            week52_low: None,
            regular_last: None,
            print_at: None,
            realtime: None,
            exchange: None,
            asset_sub_type: Some(kind.into()),
            source: "Schwab",
            tape: web::scanner::feed::Tape::Whole,
            read_at: self.now(),
        };
        let s = web::scanner::engine::Sym {
            print: Some(print),
            ..Default::default()
        };
        web::haltlines::scanned_for_tests(&self.w.app, sym, s);
    }

    fn now(&self) -> DateTime<Utc> {
        DateTime::from_timestamp(self.secs.load(Ordering::SeqCst), 0).unwrap()
    }

    fn hear(&self, frame: Value) {
        web::haltlines::stream_for_tests(&self.w.app, Some("sip"), &frame);
    }

    /// The feed stays open and quiet until then.
    fn until(&self, to: DateTime<Utc>) {
        while self.now() < to {
            let step = (to - self.now()).num_seconds().min(5);
            self.secs.fetch_add(step, Ordering::SeqCst);
            self.hear(json!([]));
        }
    }

    fn trade(&self, sym: &str, price: f64) {
        self.hear(json!([{"T": "t", "S": sym, "p": price, "s": 100, "c": ["@"], "z": "C", "t": self.now().to_rfc3339()}]));
    }

    async fn all(&self, symbols: &str) -> Value {
        let (s, v) = self
            .w
            .get(&format!("/api/haltlines?symbols={symbols}"))
            .await;
        assert_eq!(s, StatusCode::OK, "{v}");
        v
    }

    /// A stock's line in short, or why it has none.
    async fn line(&self, sym: &str) -> String {
        let v = self.all(sym).await;
        let l = &v["lines"][sym];
        if let Some(why) = v["none"][sym].as_str() {
            assert!(l.is_null(), "{v}");
            return why.to_string();
        }
        format!(
            "{} {} {}{}",
            l["up"].as_str().unwrap(),
            l["down"].as_str().unwrap_or("none"),
            l["src"].as_str().unwrap(),
            if l["halted"] == true { ", halted" } else { "" }
        )
    }

    fn halt(&self, sym: &str, halted: &str, resumes: &str) {
        let feed = news::FEEDS
            .iter()
            .find(|f| f.code == "NASDAQ-HALTS")
            .unwrap();
        let day = if resumes.is_empty() { "" } else { "12/23/2026" };
        let xml = format!(
            "<rss version=\"2.0\" xmlns:ndaq=\"http://www.nasdaqtrader.com/\"><channel>\
             <pubDate>{}</pubDate><ndaq:numItems>1</ndaq:numItems>\
             <item><title>{sym}</title><ndaq:HaltDate>12/23/2026</ndaq:HaltDate>\
             <ndaq:HaltTime>{halted}</ndaq:HaltTime><ndaq:IssueSymbol>{sym}</ndaq:IssueSymbol>\
             <ndaq:IssueName>X</ndaq:IssueName><ndaq:Market>NASDAQ</ndaq:Market>\
             <ndaq:ReasonCode>LUDP</ndaq:ReasonCode><ndaq:ResumptionDate>{day}</ndaq:ResumptionDate>\
             <ndaq:ResumptionQuoteTime>{resumes}</ndaq:ResumptionQuoteTime>\
             <ndaq:ResumptionTradeTime>{resumes}</ndaq:ResumptionTradeTime></item></channel></rss>",
            self.now().to_rfc2822()
        );
        let mut list = news::parse_halts(feed, &xml, false).unwrap();
        list.made_at = self.now();
        web::halts::list_for_tests(&self.w.app, list);
    }
}

#[tokio::test]
async fn outside_regular_hours_the_page_is_told_there_are_no_halt_lines() {
    let e = Eye::new().await;
    for (at, words) in [
        (ny(23, 9, 29, 59), "No halt lines before 9:30 am."),
        (ny(23, 16, 0, 0), "No halt lines after 4:00 pm."),
        (ny(24, 13, 0, 0), "No halt lines after 1:00 pm."),
        (
            ny(25, 11, 0, 0),
            "No halt lines: the market is closed today.",
        ),
    ] {
        e.secs.store(at.timestamp(), Ordering::SeqCst);
        assert_eq!(
            e.all("ABCD").await,
            json!({"open": false, "words": words, "lines": {}, "none": {}})
        );
    }
}

#[tokio::test]
async fn the_route_asks_for_a_login_and_1_to_60_symbols() {
    let e = Eye::new().await;
    e.until(ny(23, 9, 30, 0));
    let many = |n: usize| {
        (0..n)
            .map(|i| format!("A{i}"))
            .collect::<Vec<_>>()
            .join(",")
    };
    for bad in [String::new(), ",".into(), many(61)] {
        let (s, _) = e.w.get(&format!("/api/haltlines?symbols={bad}")).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{bad}");
    }
    e.all(&many(60)).await;
    e.scanned("FUND", "ETF");
    e.scanned("NEWS", "COE");
    let v = e.all("ABCDW,ABCD.WS,BTCUSD,MNQZ6,FUND,NEWS,WHAT").await;
    for (sym, why) in [
        ("ABCDW", "Warrants and rights have no halt lines."),
        ("ABCD.WS", "Warrants and rights have no halt lines."),
        ("BTCUSD", "Only US stocks have halt lines."),
        ("MNQZ6", "Only US stocks have halt lines."),
        ("FUND", "A fund: only the full feed tells its halt lines."),
        ("NEWS", "Yesterday's close is not known yet."),
        (
            "WHAT",
            "Not known yet if it is a fund, whose lines can lie further away.",
        ),
    ] {
        assert_eq!(v["none"][sym], why);
    }
    *e.w.cookie.lock().unwrap() = None;
    let (s, _) = e.w.get("/api/haltlines?symbols=ABCD").await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn lines_are_worked_out_until_an_official_band_comes_and_again_when_it_falls_silent() {
    let e = Eye::new().await;
    e.until(ny(23, 9, 30, 0));
    assert_eq!(e.line("ABCD").await, "No trades since the open.");
    e.trade("ABCD", 5.0);
    // An odd lot sets no last price.
    e.hear(json!([{"T": "t", "S": "ABCD", "p": 9.0, "s": 5, "c": ["@", "I"], "z": "C", "t": e.now().to_rfc3339()}]));
    let v = e.all("ABCD").await;
    assert_eq!(
        v,
        json!({"open": true, "words": null, "none": {}, "lines": {"ABCD": {
            "up": "6.00", "down": "4.00", "src": "worked out", "at": "2026-12-23T14:30:00Z",
            "pct": 20, "halted": false,
        }}})
    );
    // Its newest daily bar is yesterday's: that is its last close.
    assert_eq!(e.line("WXYZ").await, "No trades since the open.");
    e.until(ny(23, 9, 35, 0));
    assert_eq!(e.line("WXYZ").await, "No trades in the last 5 minutes.");
    assert_eq!(
        e.line("ABCD").await,
        "6.00 4.00 worked out",
        "none since the first"
    );

    e.hear(json!([band("ABCD", 6.12, 4.08, "B", e.now())]));
    let v = e.all("ABCD").await;
    assert_eq!(v["lines"]["ABCD"]["src"], "official", "{v}");
    assert_eq!(v["lines"]["ABCD"]["pct"], 20, "{v}");
    e.until(ny(23, 9, 36, 40));
    assert_eq!(e.line("ABCD").await, "6.12 4.08 official");
    e.until(ny(23, 9, 36, 41));
    assert_eq!(
        e.line("ABCD").await,
        "6.12 4.08 worked out",
        "from the price behind the last official band"
    );
    e.hear(json!([band("ABCD", 6.12, 4.08, "C", e.now())]));
    assert_eq!(e.line("ABCD").await, "6.12 4.08 official");

    // The connection ends: at once no band of it is current.
    web::haltlines::stream_for_tests(&e.w.app, None, &json!([]));
    assert_eq!(e.line("ABCD").await, "6.12 4.08 worked out");
    e.secs.fetch_add(11, Ordering::SeqCst);
    assert_eq!(e.line("ABCD").await, "No live trades for it yet.");
}

#[tokio::test]
async fn a_band_of_another_day_or_of_the_night_is_never_shown() {
    let e = Eye::new().await;
    for at in [
        ny(22, 15, 59, 0),
        ny(22, 21, 0, 0),
        ny(23, 4, 0, 0),
        ny(23, 9, 29, 49),
    ] {
        e.hear(json!([band("ABCD", 6.0, 4.0, "A", at)]));
    }
    e.until(ny(23, 9, 30, 0));
    assert_eq!(e.line("ABCD").await, "No trades since the open.");
    e.hear(json!([band("ABCD", 6.0, 4.0, "A", ny(23, 9, 31, 0))]));
    assert_eq!(
        e.line("ABCD").await,
        "No trades since the open.",
        "a time to come"
    );
    // The night's bands as the feed marks them, sent late.
    e.hear(json!([band("ABCD", 6.0, 4.0, "G", e.now())]));
    assert_eq!(
        e.line("ABCD").await,
        "The feed has taken its halt lines away for now."
    );
    e.until(ny(23, 9, 33, 0));
    assert_eq!(e.line("ABCD").await, "No trades since the open.");
}

#[tokio::test]
async fn above_3_dollars_the_line_waits_until_the_tier_is_known() {
    let e = Eye::new().await;
    e.until(ny(23, 9, 30, 0));
    e.trade("LMNO", 10.0);
    assert_eq!(
        e.line("LMNO").await,
        "Not known if its lines are 5% or 10% away."
    );
    e.hear(json!([band("LMNO", 11.0, 9.0, "A", e.now())]));
    assert_eq!(e.line("LMNO").await, "11.00 9.00 official");
    e.until(ny(23, 9, 32, 0));
    assert_eq!(e.line("LMNO").await, "11.00 9.00 worked out");
}

#[tokio::test]
async fn a_halted_stock_keeps_its_last_lines_until_it_trades_again() {
    let e = Eye::new().await;
    e.until(ny(23, 9, 30, 0));
    e.trade("ABCD", 5.0);
    e.trade("WXYZ", 1.0);
    e.until(ny(23, 9, 31, 0));
    // Past the line, and what trading did after the halt is not in it.
    e.halt("ABCD", "09:30:40.000", "");
    e.trade("ABCD", 7.0);
    assert_eq!(e.line("ABCD").await, "6.00 4.00 worked out, halted");
    assert_eq!(e.line("WXYZ").await, "1.20 0.80 worked out");
    e.until(ny(23, 9, 35, 30));
    e.halt("ABCD", "09:30:40.000", "09:35:40");
    e.until(ny(23, 9, 35, 45));
    assert_eq!(
        e.line("ABCD").await,
        "6.00 4.00 worked out, halted",
        "due, and not trading yet"
    );
    e.trade("ABCD", 7.2);
    assert_eq!(e.line("ABCD").await, "8.64 5.76 worked out");

    // The feed tells of a halt before the list does.
    e.hear(json!([band("WXYZ", 1.3, 0.87, "B", e.now())]));
    e.hear(json!([band("WXYZ", 0.0, 0.0, "D", e.now())]));
    assert_eq!(e.line("WXYZ").await, "1.30 0.87 official, halted");
    e.hear(json!([band("WXYZ", 1.5, 1.0, "E", e.now())]));
    assert_eq!(e.line("WXYZ").await, "1.50 1.00 official");

    e.halt("LMNO", "09:29:00.000", "");
    assert_eq!(
        e.line("LMNO").await,
        "Halted. No lines were seen before it."
    );
}

#[tokio::test]
async fn trades_are_read_back_once_for_a_stock_just_opened() {
    let e = Eye::new().await;
    let asked = Arc::new(Mutex::new(vec![]));
    let a = asked.clone();
    e.w.app.alpaca_market.use_trades_page(Arc::new(
        move |sym, from: DateTime<Utc>, _, _, _| {
            a.lock().unwrap().push(sym.to_string());
            let t = |s: i64, p: f64, size: u32| json!({"t": (from + chrono::Duration::seconds(s)).to_rfc3339(), "p": p, "s": size});
            let page = json!({"trades": [t(200, 2.0, 100), t(100, 2.0, 300), t(50, 9.0, 3)]});
            Ok((page.to_string().into_bytes(), None))
        },
    ));
    // The stream was away for over a minute: what it missed is not known.
    e.secs.store(ny(23, 10, 0, 0).timestamp(), Ordering::SeqCst);
    e.hear(json!([]));
    assert_eq!(e.line("ABCD").await, "Watching its trades: lines in 5 min.");
    let mut said = String::new();
    for _ in 0..500 {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        e.hear(json!([]));
        said = e.line("ABCD").await;
        if said.contains("worked out") {
            break;
        }
    }
    assert_eq!(said, "2.40 1.60 worked out");
    assert_eq!(*asked.lock().unwrap(), ["ABCD"]);
}
