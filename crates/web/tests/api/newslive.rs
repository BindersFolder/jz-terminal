//! News on the open windows: how often WireAlpha is asked, what one push takes, and which headline
//! is marked as breaking news.

use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::time::Duration;

use tokio::sync::broadcast::Receiver;
use web::newsfeed::{ALPACA, PRESS_EVERY, PUSHED_MOST, Parts, WIREALPHA, WIREALPHA_VENDOR};

use super::*;

fn ny(day: u32, h: u32, m: u32) -> DateTime<Utc> {
    calendar::ny_time(NaiveDate::from_ymd_opt(2026, 11, day).unwrap(), h, m)
}

fn ago(w: &World, minutes: i64) -> DateTime<Utc> {
    w.app.host.now() - chrono::Duration::minutes(minutes)
}

/// A press release on `sym` as WireAlpha lists it.
fn wire(id: &str, sym: &str, title: &str, at: DateTime<Utc>) -> Value {
    json!({"id": id, "title": title, "body": "", "source": "prnewswire",
           "tickers": [{"exchange": "NASDAQ", "ticker": sym}],
           "url": format!("https://www.prnewswire.com/{id}"),
           "published_at": at.to_rfc3339(), "ingested_at": at.to_rfc3339()})
}

async fn wire_round(w: &World, items: Vec<Value>) -> Duration {
    let page = wa_page(items, 0);
    w.app
        .press_round_with(&WIREALPHA, move |_| Ok(page.clone()))
        .await
}

fn next_push(live: &mut Receiver<Value>) -> Option<Vec<Value>> {
    let push = live.try_recv().ok()?;
    Some(push["items"].as_array().unwrap().clone())
}

#[tokio::test]
async fn wirealpha_is_asked_again_after_15_seconds_and_no_sooner() {
    let (w, secs) = sec_world(ny(30, 10, 0));
    let asked = Arc::new(AtomicUsize::new(0));
    let n = asked.clone();
    let run = tokio::spawn(web::newsfeed::run_with(
        Arc::clone(&w.app),
        Parts {
            fetch: no_feed,
            finnhub: never_ends(),
            sec: never_ends(),
            sec_feed: never_ends(),
            wirealpha: web::newsfeed::round(move |a: TestApp| {
                let n = n.clone();
                async move {
                    let ask = move |_| {
                        n.fetch_add(1, SeqCst);
                        Ok(wa_page(vec![], 0))
                    };
                    a.press_round_with(&WIREALPHA, ask).await
                }
            }),
            marketnews: never_ends(),
            alpaca: never_ends(),
            least: Duration::ZERO,
            look: Duration::from_millis(5),
        },
    ));
    // The round is over once its own wait is kept.
    let round_over = async |rounds: usize, wait: u64| {
        let wait = Duration::from_secs(wait);
        for _ in 0..500 {
            if asked.load(SeqCst) == rounds
                && w.app.first_wait(WIREALPHA_VENDOR, Duration::ZERO) == wait
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("round {rounds}: {} asked", asked.load(SeqCst));
    };
    let not_asked = async |rounds: usize| {
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(asked.load(SeqCst), rounds);
    };
    round_over(1, 15).await;
    secs.fetch_add(14, SeqCst);
    not_asked(1).await;
    secs.fetch_add(1, SeqCst);
    round_over(2, 15).await;
    secs.store(ny(30, 20, 0).timestamp(), SeqCst);
    round_over(3, 60).await;
    secs.fetch_add(59, SeqCst);
    not_asked(3).await;
    secs.fetch_add(1, SeqCst);
    round_over(4, 60).await;
    run.abort();
}

#[tokio::test]
async fn a_failed_ask_of_wirealpha_waits_a_minute_doubling_to_two_hours() {
    let w = world();
    let fails = async |p, why: &'static str| {
        let wait = w.app.press_round_with(p, move |_| Err(why.into())).await;
        wait.as_secs()
    };
    let mut waits = vec![];
    for _ in 0..9 {
        waits.push(fails(&WIREALPHA, "HTTP 500").await);
    }
    assert_eq!(waits, [60, 120, 240, 480, 960, 1920, 3840, 7200, 7200]);
    assert_eq!(wire_round(&w, vec![]).await, Duration::from_secs(15));
    assert_eq!(fails(&WIREALPHA, "no connection").await, 60);
    assert_eq!(wire_round(&w, vec![]).await, Duration::from_secs(15));
    let unread = |_| Ok(b"<html>".to_vec());
    let wait = w.app.press_round_with(&WIREALPHA, unread).await;
    assert_eq!(wait.as_secs(), 60, "an answer that cannot be read");
    assert_eq!(wire_round(&w, vec![]).await, Duration::from_secs(15));
    assert_eq!(fails(&WIREALPHA, "HTTP 429").await, 1200, "slow down");
    assert_eq!(fails(&WIREALPHA, "HTTP 403").await, PRESS_EVERY.as_secs());
    assert_eq!(fails(&ALPACA, "HTTP 500").await, 1200);
    assert_eq!(fails(&ALPACA, "HTTP 500").await, 2400);

    // A key's passing Test ends a wait longer than the usual one.
    for (kept, left) in [(480, web::newsfeed::START_WAIT.as_secs()), (10, 10)] {
        w.app.set_due(WIREALPHA_VENDOR, Duration::from_secs(kept));
        w.app.press_test_passed(WIREALPHA_VENDOR);
        let wait = w.app.first_wait(WIREALPHA_VENDOR, Duration::ZERO);
        assert_eq!(wait.as_secs(), left);
    }
}

#[tokio::test]
async fn the_same_answer_twice_is_not_read_again_until_a_failure() {
    let w = world();
    let story = vec![wire("s-1", "PLMF", "Palm Foods opens a plant", ago(&w, 5))];
    wire_round(&w, story.clone()).await;
    assert_eq!(rows_of(&w, "WIREALPHA").await.len(), 1);
    // With its row gone, a story read again would come back.
    w.store.delete_news_of("WIREALPHA").unwrap();
    let wait = wire_round(&w, story.clone()).await;
    assert_eq!(wait, Duration::from_secs(15));
    assert!(rows_of(&w, "WIREALPHA").await.is_empty());
    let line = source_line(&w, "WIREALPHA");
    assert_eq!(
        (line.state.as_str(), line.detail.as_str()),
        ("ok", "1 asked · nothing new")
    );
    assert_eq!(vendor_calls(&w, "wirealpha"), 2.0);
    w.app
        .press_round_with(&WIREALPHA, |_| Err("HTTP 500".into()))
        .await;
    wire_round(&w, story).await;
    assert_eq!(rows_of(&w, "WIREALPHA").await.len(), 1);

    // Alpaca's rows go with its key, so its answer is read each time.
    let page = ap_page(vec![ap_item(7, "Apple opens a store", 5)], None);
    for _ in 0..2 {
        let page = page.clone();
        w.store.delete_news_of("ALPACA").unwrap();
        w.app
            .press_round_with(&ALPACA, move |_| Ok(page.clone()))
            .await;
        assert_eq!(rows_of(&w, "ALPACA").await.len(), 1);
    }
}

#[tokio::test]
async fn a_release_kept_under_another_id_stays_one_row_in_later_rounds() {
    let w = world();
    let link = |mut v: Value| {
        v["url"] = json!("https://www.prnewswire.com/same");
        v
    };
    let first = link(wire("k-1", "PLMF", "Palm Foods opens a plant", ago(&w, 9)));
    let again = link(wire("k-2", "PLMF", "Palm Foods opens a plant", ago(&w, 8)));
    wire_round(&w, vec![first.clone()]).await;
    wire_round(&w, vec![again, first]).await;
    let rows = rows_of(&w, "WIREALPHA").await;
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(
        source_line(&w, "WIREALPHA")
            .detail
            .contains("0 new, 2 already kept under another id")
    );
}

#[tokio::test]
async fn every_round_brings_its_new_headline_to_the_open_windows() {
    use web::newsfeed::{FinnhubAsk, SecAsk};
    use web::vendors::{AlpacaStreamEnd, AlpacaStreamEvent};
    let start = calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 2).unwrap(), 18, 5);
    let (w, _secs) = sec_world(start);
    sec_on(&w).await;
    let mut live = w.app.news_live.subscribe();
    let mut brought = |by: &str, headline: &str| {
        let items = next_push(&mut live).unwrap_or_else(|| panic!("{by} pushed nothing"));
        let one = items
            .iter()
            .find(|i| i["headline"].as_str().unwrap().contains(headline));
        assert!(one.is_some(), "{by}: {items:?}");
        while live.try_recv().is_ok() {}
    };
    let at = start - chrono::Duration::minutes(3);

    let story = wire("p-1", "PLMF", "Palm Foods opens a plant", at);
    wire_round(&w, vec![story]).await;
    brought("WireAlpha", "Palm Foods opens a plant");

    let filed = at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let sec = move |a| {
        Ok(match a {
            SecAsk::Tickers => {
                json!({"0": {"cik_str": 320193, "ticker": "AAPL", "title": "Apple Inc."}})
            }
            SecAsk::Submissions(_) => json!({"entityType": "operating", "filings": {"recent": {
                "form": ["4"], "accessionNumber": ["0000320193-26-000119"],
                "acceptanceDateTime": [filed], "filingDate": ["2026-12-02"], "items": [""]
            }}}),
        })
    };
    w.app.sec_round_with(sec, Duration::ZERO).await;
    brought("the SEC's company list", "AAPL filed a Form 4");

    w.app.sec_feed_round_with(sec_stand_in).await;
    brought("the SEC's latest filings", "AAPL 8-K");

    let finnhub = move |a| {
        Ok(match a {
            FinnhubAsk::Market => {
                json!([{"id": 1, "datetime": at.timestamp(), "headline": "Stocks drift before the jobs report",
                "source": "Reuters", "summary": "", "url": "https://www.reuters.example/m1"}])
            }
            FinnhubAsk::Company(..) => json!([]),
        })
    };
    w.app.finnhub_round_with(finnhub, Duration::ZERO).await;
    brought("Finnhub", "Stocks drift before the jobs report");

    let mut caught_up = ap_item(8, "Apple opens a store", 0);
    caught_up["created_at"] = json!(at.to_rfc3339());
    let page = ap_page(vec![caught_up.clone()], None);
    w.app
        .press_round_with(&ALPACA, move |_| Ok(page.clone()))
        .await;
    brought("Alpaca's catch-up", "Apple opens a store");

    caught_up["id"] = json!(9);
    caught_up["T"] = json!("n");
    caught_up["headline"] = json!("Apple closes a store");
    caught_up["url"] = json!("https://www.benzinga.com/9");
    for (path, body) in [
        (
            "/api/setup/vendor",
            json!({"vendor": "alpaca", "key": "PKMADEUPSTREAMKEY0001", "secret": "made-up-stream-secret-00000001"}),
        ),
        ("/api/setup/news", json!({"code": "ALPACA", "on": true})),
    ] {
        let (s, r) = w.post(path, body).await;
        assert_eq!(s, StatusCode::OK, "{r}");
    }
    w.app
        .alpaca_stream_step_with(&mut 0, move |_, _, known, _, mut on| {
            let read = news::alpaca::read_stream(&json!([caught_up]), &known()).unwrap();
            let items = read.items;
            on(AlpacaStreamEvent::Subscribed {
                all: true,
                symbols: vec!["*".into()],
            });
            on(AlpacaStreamEvent::News { items, unread: 0 });
            AlpacaStreamEnd::Stopped
        })
        .await;
    brought("Alpaca's stream", "Apple closes a store");
}

#[tokio::test]
async fn a_catch_up_of_many_stories_is_one_push_of_the_newest_40() {
    let w = world();
    wire_round(&w, vec![wire("old", "PLMF", "An old story", ago(&w, 600))]).await;
    let mut live = w.app.news_live.subscribe();
    let now = w.app.host.now();
    w.app
        .press_round_with(&WIREALPHA, move |at| {
            let page = match at {
                Some(web::newsfeed::PageAt::Offset(o)) => o,
                _ => 0,
            };
            // The oldest of a page comes first, so only their times tell the newest.
            let items = (page..page + 50).rev().map(|i| {
                let at = now - chrono::Duration::seconds(i.into());
                wire(&format!("n-{i}"), "PLMF", &format!("Story {i}"), at)
            });
            Ok(wa_page(items.collect(), page))
        })
        .await;
    assert_eq!(rows_of(&w, "WIREALPHA").await.len(), 201, "all are kept");
    let items = next_push(&mut live).unwrap();
    let told: Vec<&str> = (items.iter())
        .map(|i| i["headline"].as_str().unwrap())
        .collect();
    let newest: Vec<String> = (0..PUSHED_MOST).map(|i| format!("Story {i}")).collect();
    assert_eq!(told, newest);
    assert!(next_push(&mut live).is_none(), "one push, not one a page");
}

/// The older story of a stock held is not what a burst is cut by.
#[tokio::test]
async fn a_burst_keeps_the_breaking_story_though_it_is_the_oldest() {
    let w = world();
    w.set_up().await;
    hold(&w, "me", "PLMF", 5.0);
    let mut live = w.app.news_live.subscribe();
    let now = w.app.host.now();
    let at = |secs: i64| now - chrono::Duration::seconds(secs);
    let mut burst: Vec<Value> = (0..45)
        .map(|i| wire(&format!("n-{i}"), "ABCD", &format!("Story {i}"), at(i)))
        .collect();
    burst.push(wire("held", "PLMF", "Palm Foods opens a plant", at(600)));
    wire_round(&w, burst).await;
    let items = next_push(&mut live).unwrap();
    assert_eq!(items.len(), PUSHED_MOST);
    let marked: Vec<&Value> = (items.iter())
        .filter(|i| i.get("breaking").is_some())
        .collect();
    assert_eq!(marked.len(), 1);
    assert_eq!(marked[0]["headline"], "Palm Foods opens a plant");
    assert_eq!(items[0]["headline"], "Story 0", "the newest first");
}

#[tokio::test]
async fn breaking_news_is_told_of_the_stock_the_story_is_on() {
    let w = world();
    w.set_up().await;
    for held in ["ABCD", "AI", "PLMF"] {
        hold(&w, "me", held, 5.0);
    }
    let mut live = w.app.news_live.subscribe();
    let mut told = async |id: &str, title: &str, body: &str, tickers: Value| -> Value {
        let mut story = wire(id, "", title, ago(&w, 1));
        story["body"] = json!(body);
        story["tickers"] = tickers;
        wire_round(&w, vec![story]).await;
        let push = next_push(&mut live).unwrap();
        assert!(push[0]["symbols"].as_array().unwrap().len() > 1, "{push:?}");
        push[0]["breaking"]["symbol"].clone()
    };
    let on = |exchange: &str, ticker: &str| json!({"exchange": exchange, "ticker": ticker});
    let ocean = on("NASDAQ", "OCNS");
    // A bare word, a company only mentioned, and the same letters on another country's exchange.
    let title = "Ocean Snacks Opens an AI Lab";
    let got = told("t-1", title, "", json!([ocean])).await;
    assert_eq!(got, Value::Null);
    let title = "Ocean Snacks Names a Finance Chief";
    let body = "She comes from Palm Foods (NASDAQ: PLMF).";
    let got = told("t-2", title, body, json!([ocean])).await;
    assert_eq!(got, Value::Null);
    let title = "Pulp Mill Fund Reports Its Holdings";
    let got = told("t-3", title, "", json!([on("TSX", "PLMF"), ocean])).await;
    assert_eq!(got, Value::Null);
    // Two stocks held: the one the headline gives, else the first on the source's list.
    let both = json!([on("NYSE", "ABCD"), on("NASDAQ", "PLMF")]);
    let title = "Palm Foods (NASDAQ: PLMF) Buys a Bakery From Abcd Holdings";
    assert_eq!(told("t-4", title, "", both).await, "PLMF");
    let both = json!([on("NASDAQ", "PLMF"), on("NYSE", "ABCD")]);
    let title = "Palm Foods Sues Abcd Holdings Over a Recipe";
    assert_eq!(told("t-5", title, "", both).await, "PLMF");
}

fn alert(w: &World, symbol: &str, kind: &str, minutes_ago: i64, snapshot: Value) {
    let at = ago(w, minutes_ago);
    let added = w.store.scanner_alert_add(&store::NewAlert {
        day: calendar::scanner_day(at).to_string(),
        at,
        symbol: symbol.into(),
        kind: kind.into(),
        price: Some(6.0),
        detail: "made up".into(),
        dedupe: "made up".into(),
        snapshot,
        screen_only: false,
    });
    assert!(added.unwrap());
}

/// One new release on `sym`: why it is breaking news, if it is.
async fn why_breaking(w: &World, id: &str, sym: &str, headline: &str) -> Value {
    let mut live = w.app.news_live.subscribe();
    wire_round(w, vec![wire(id, sym, headline, ago(w, 1))]).await;
    next_push(&mut live).unwrap()[0]["breaking"]["why"].clone()
}

async fn list(w: &World, what: Value) {
    assert_eq!(w.post("/api/inplay", what).await.0, StatusCode::OK);
}

#[tokio::test]
async fn the_news_follows_askjs_list_through_each_tap_until_8_pm() {
    let (w, secs) = sec_world(ny(30, 10, 0));
    w.set_up().await;
    let why = why_breaking(&w, "c-1", "PICK", "Picked Corp. names a finance chief").await;
    assert_eq!(why, Value::Null);
    list(&w, json!({"do": "add", "symbol": "PICK"})).await;
    let why = why_breaking(&w, "c-2", "PICK", "Picked Corp. wins a supply contract").await;
    assert_eq!(why, "list");
    list(&w, json!({"do": "swap", "symbol": "NEXT", "out": "PICK"})).await;
    let why = why_breaking(&w, "c-3", "PICK", "Picked Corp. plans a plant in Ohio").await;
    assert_eq!(why, Value::Null);
    let why = why_breaking(&w, "c-4", "NEXT", "Next Corp. names a finance chief").await;
    assert_eq!(why, "list");
    list(&w, json!({"do": "remove", "symbol": "NEXT"})).await;
    let why = why_breaking(&w, "c-5", "NEXT", "Next Corp. wins a supply contract").await;
    assert_eq!(why, Value::Null);

    list(&w, json!({"do": "add", "symbol": "LAST"})).await;
    secs.fetch_add(10 * 3600 + 60, SeqCst);
    let mut looks = web::bots::Watcher::default();
    web::bots::look(&w.app, &mut looks).await.unwrap();
    let why = why_breaking(&w, "c-6", "LAST", "Last Corp. names a finance chief").await;
    assert_eq!(why, Value::Null, "the list ends at 8 PM");
}

#[tokio::test]
async fn after_a_restart_the_first_look_tells_the_news_of_askjs_list() {
    let (mut w, _) = sec_world(ny(30, 10, 0));
    w.set_up().await;
    list(&w, json!({"do": "add", "symbol": "PICK"})).await;
    w.app = restarted(&w);
    let mut looks = web::bots::Watcher::default();
    web::bots::look(&w.app, &mut looks).await.unwrap();
    let why = why_breaking(&w, "d-1", "PICK", "Picked Corp. names a finance chief").await;
    assert_eq!(why, "list");
}

#[tokio::test]
async fn a_new_headline_on_a_stock_held_listed_or_moving_is_marked_as_breaking_news() {
    let (w, secs) = sec_world(ny(30, 10, 0));
    w.set_up().await;
    let pick = json!({"do": "add", "symbol": "PICK"});
    assert_eq!(w.post("/api/inplay", pick).await.0, StatusCode::OK);
    w.store.set_scanner_setting("on", "true", "test").unwrap();
    hold(&w, "me", "PLMF", 5.0);
    watch(&w, &["WTCH"]).await;
    let feed = Arc::new(GainFeed {
        name: "up-standin",
        news: |_, _| web::scanner::feed::News::NotChecked { why: "w".into() },
        snapshot: not_offered,
    });
    let set = web::scanner::engine::Settings {
        on: true,
        ..Default::default()
    };
    scanner_round(&w, &one_source(&feed), &set, w.app.host.now());
    alert(&w, "ALRT", "new_high", 29, json!({}));
    alert(&w, "GONE", "new_high", 31, json!({}));
    alert(&w, "FILD", "offering", 5, json!({}));
    alert(&w, "SCRN", "new_high", 5, json!({"screen_only": true}));
    let thin = json!({"price": 5.0, "change_pct": 20.0, "relvol": 8.0, "below_floor": true,
        "float": {"state": "known", "shares": 5.0e6}, "news": {"state": "found"}});
    alert(&w, "THIN", "new_high", 5, thin);

    let mut live = w.app.news_live.subscribe();
    let mut marked = async |stories: Vec<Value>| -> Value {
        let n = stories.len();
        wire_round(&w, stories).await;
        let items = next_push(&mut live).unwrap();
        assert_eq!(items.len(), n);
        let of = |i: &Value| {
            (
                i["symbols"][0].as_str().unwrap().to_string(),
                i["breaking"].clone(),
            )
        };
        items
            .iter()
            .map(of)
            .collect::<serde_json::Map<_, _>>()
            .into()
    };
    let at = ago(&w, 1);
    let got = marked(vec![
        wire("b-1", "PLMF", "Palm Foods wins a supply contract", at),
        wire(
            "b-2",
            "GAIN",
            "Gain Corp. reports first quarter revenue",
            at,
        ),
        wire("b-3", "ALRT", "Alert Corp. names a finance chief", at),
        wire("b-4", "GONE", "Gone Corp. names a finance chief", at),
        wire("b-5", "FILD", "Filed Corp. names a finance chief", at),
        wire("b-6", "WTCH", "Watched Corp. names a finance chief", at),
        wire("b-8", "SCRN", "Screen Corp. names a finance chief", at),
        wire("b-9", "THIN", "Thin Corp. names a finance chief", at),
        wire("b-11", "PICK", "Picked Corp. names a finance chief", at),
    ])
    .await;
    assert_eq!(
        got,
        json!({
            "PLMF": {"symbol": "PLMF", "why": "held", "kind": "CONTRACT"},
            "GAIN": {"symbol": "GAIN", "why": "scanner", "kind": "EARNINGS", "change": "+60.0%"},
            "ALRT": {"symbol": "ALRT", "why": "scanner", "kind": "OTHER"},
            "PICK": {"symbol": "PICK", "why": "list", "kind": "OTHER"},
            "GONE": null, "FILD": null, "SCRN": null, "THIN": null, "WTCH": null,
        })
    );

    // Its last trade is old by then, or the scanner stands: a change of before is not told as now's.
    secs.fetch_add(4 * 60, SeqCst);
    let at = ago(&w, 1);
    let got = marked(vec![wire("b-10", "GAIN", "Gain Corp. hires a baker", at)]).await;
    assert_eq!(
        got,
        json!({"GAIN": {"symbol": "GAIN", "why": "scanner", "kind": "OTHER"}})
    );
    secs.fetch_sub(4 * 60, SeqCst);

    // The store brings a time far ahead back to now; the headline's own time counts here.
    let ahead = w.app.host.now() + chrono::Duration::minutes(9);
    let got = marked(vec![wire("b-7", "PLMF", "Palm Foods plans a plant", ahead)]).await;
    assert_eq!(got, json!({"PLMF": null}));

    // Another source, another link, the same story.
    let mut again = ap_item(77, "UPDATE: Palm Foods Wins A Supply Contract", 0);
    again["symbols"] = json!(["PLMF"]);
    let page = ap_page(vec![again], None);
    w.app
        .press_round_with(&ALPACA, move |_| Ok(page.clone()))
        .await;
    let second = next_push(&mut live).unwrap();
    assert_eq!(second[0]["source"], "ALPACA");
    assert!(second[0].get("breaking").is_none(), "{second:?}");

    secs.fetch_add(31 * 60, SeqCst);
    let at = ago(&w, 1);
    let mut marked = async |id: &str, sym: &str, title: &str| -> bool {
        wire_round(&w, vec![wire(id, sym, title, at)]).await;
        next_push(&mut live).unwrap()[0].get("breaking").is_some()
    };
    // At $8 it is outside this range, so the list does not show it.
    let mut under_7 = set.clone();
    under_7.my_own.price_max = 7.0;
    scanner_round(&w, &one_source(&feed), &under_7, w.app.host.now());
    assert!(!marked("c-1", "GAIN", "Gain Corp. opens an office").await);
    assert!(marked("c-2", "PLMF", "Palm Foods opens an office").await);
    alert(&w, "GONE", "vwap_reclaim", 0, json!({}));
    assert!(marked("c-3", "GONE", "Gone Corp. opens an office").await);
    w.store.set_scanner_setting("on", "false", "test").unwrap();
    assert!(!marked("c-4", "GONE", "Gone Corp. opens a plant").await);
}

/// Alpaca posts a press release some 88 minutes after the wire, with its own time and words.
#[tokio::test]
async fn an_old_story_in_new_words_is_not_breaking_and_a_new_one_an_hour_later_is() {
    let (w, secs) = sec_world(ny(30, 10, 0));
    w.set_up().await;
    hold(&w, "me", "PLMF", 5.0);
    hold(&w, "me", "WXYZ", 5.0);
    let mut live = w.app.news_live.subscribe();
    let mut marked = |by: &str| -> Vec<bool> {
        let items = next_push(&mut live).unwrap_or_else(|| panic!("{by} pushed nothing"));
        assert!(items.iter().all(|i| i["source"] == by), "{items:?}");
        items.iter().map(|i| i.get("breaking").is_some()).collect()
    };
    let alpaca = async |id: i64, sym: &str, headline: &str| {
        let mut story = ap_item(id, headline, 0);
        story["symbols"] = json!([sym]);
        story["created_at"] = json!(ago(&w, 1).to_rfc3339());
        story["updated_at"] = story["created_at"].clone();
        let page = ap_page(vec![story], None);
        w.app
            .press_round_with(&ALPACA, move |_| Ok(page.clone()))
            .await;
    };
    let release = "Palm Foods, Inc. Announces Contract to Supply Frozen Meals to the Navy";
    let copy = "Palm Foods Wins Navy Contract for Frozen Meals";

    // Two copies in one answer: the first has the line.
    let at = ago(&w, 1);
    let other_link = "Palm Foods Will Supply Frozen Meals to the Navy Under a New Contract";
    let both = vec![
        wire("o-1", "PLMF", release, at),
        wire("o-2", "PLMF", other_link, at),
    ];
    wire_round(&w, both).await;
    assert_eq!(marked("WIREALPHA"), [true, false]);

    secs.fetch_add(88 * 60, SeqCst);
    alpaca(1, "PLMF", copy).await;
    assert_eq!(marked("ALPACA"), [false], "the wire had it");
    alpaca(2, "WXYZ", copy).await;
    assert_eq!(marked("ALPACA"), [true], "no earlier copy on this stock");

    secs.fetch_add(60 * 60, SeqCst);
    alpaca(3, "PLMF", "Palm Foods Names Its Next Finance Chief").await;
    assert_eq!(marked("ALPACA"), [true], "a new story");

    // The release and its copy are out of the six hours then.
    secs.fetch_add(5 * 3600 + 60, SeqCst);
    alpaca(4, "PLMF", "Palm Foods Signs Navy Contract for Frozen Meals").await;
    assert_eq!(marked("ALPACA"), [true]);
}

#[test]
fn breaking_news_is_read_by_the_push_alone() {
    fn walk(d: &Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                if !p.ends_with("target") && !p.ends_with("tests") {
                    walk(&p, out);
                }
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut files = vec![];
    walk(&crates, &mut files);
    let mut readers: Vec<String> = files
        .iter()
        .filter(|f| {
            let text = std::fs::read_to_string(f).unwrap();
            text.contains("breaking::") || text.contains("[\"breaking\"]")
        })
        .map(|f| f.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    readers.sort();
    assert_eq!(readers, ["newsfeed.rs"]);
}
