//! MarketNewsAPI's round: how often it asks and from when, a release whose text is still to come,
//! one story from two sources, and the other news when it is refused, used up or down.

use std::time::Duration;

use web::newsfeed::{
    ALPACA, MARKETNEWS, MARKETNEWS_VENDOR, PageAt, PressItem, WIREALPHA, marketnews_left,
    marketnews_page, marketnews_spread,
};
use web::vendors::{LiveEnd, LiveSaid};

use super::*;

type Asked = Arc<Mutex<Vec<(DateTime<Utc>, Option<PageAt>)>>>;

const PRO: &str = r#"{"data":{"plan":"pro","daily_limit":null,"remaining_today":null}}"#;

fn trial(left: u64) -> String {
    json!({"data": {"plan": "pro", "daily_limit": 250, "remaining_today": left}}).to_string()
}

fn ny(h: u32, m: u32) -> DateTime<Utc> {
    calendar::ny_time(NaiveDate::from_ymd_opt(2026, 11, 30).unwrap(), h, m)
}

fn release(id: &str, title: &str, body: Option<&str>, at: DateTime<Utc>) -> Value {
    json!({"id": id, "title": title, "body": body, "snippet": title, "type": "press_release",
           "source": {"name": "GlobeNewswire", "domain": "globenewswire.com"},
           "url": format!("https://www.globenewswire.com/{id}"),
           "tickers": ["ACCS"], "listings": [{"symbol": "ACCS", "exchange": "AMEX"}],
           "published_at": at.to_rfc3339(), "ingested_at": at.to_rfc3339()})
}

fn page(items: Vec<Value>, next: Option<&str>) -> Vec<u8> {
    let meta =
        json!({"count": items.len(), "next_cursor": next, "plan": "pro", "delayed_minutes": 0});
    json!({"data": items, "meta": meta})
        .to_string()
        .into_bytes()
}

/// One round that is told `limit` and answered by `answer`, and what it asked.
async fn round(
    w: &World,
    limit: Result<String, String>,
    answer: impl Fn(Option<PageAt>) -> Result<Vec<u8>, String> + Send + Sync + 'static,
) -> (Duration, Vec<(DateTime<Utc>, Option<PageAt>)>) {
    let asked: Asked = Arc::default();
    let log = asked.clone();
    let wait = w
        .app
        .marketnews_round_with(
            move || limit.map(String::into_bytes),
            move |from, at| {
                log.lock().unwrap().push((from, at.clone()));
                answer(at)
            },
        )
        .await;
    let asked = asked.lock().unwrap().clone();
    (wait, asked)
}

fn detail(w: &World) -> (String, String) {
    let l = source_line(w, "MARKETNEWS");
    (l.state, l.detail)
}

const DEAL: &str = "Palmfield Foods to be acquired by Oakridge Partners for $7 a share";
const TEXT: &str = "Palmfield Foods, Inc. (Nasdaq: PLMF) today said it agreed to be bought.";

#[tokio::test]
async fn a_release_is_kept_shown_and_told_as_breaking_by_its_own_ticker() {
    let (w, _) = sec_world(ny(8, 0));
    w.set_up().await;
    hold(&w, "me", "PLMF", 5.0);
    hold(&w, "me", "ACCS", 5.0);
    let mut live = w.app.news_live.subscribe();
    let story = page(vec![release("art_1", DEAL, Some(TEXT), ny(7, 59))], None);
    let (wait, asked) = round(&w, Ok(PRO.into()), move |_| Ok(story.clone())).await;
    assert_eq!(wait, Duration::from_secs(15));
    // The first ask of all looks three days back.
    assert_eq!(asked, [(ny(8, 0) - chrono::Duration::days(3), None)]);
    let push = live.try_recv().unwrap();
    assert_eq!(push["items"][0]["breaking"]["symbol"], "PLMF", "{push}");
    let (_, v) = w.get("/api/news?filter=all").await;
    let shown = v["items"].as_array().unwrap();
    assert_eq!(shown[0]["source"], "MARKETNEWS");
    assert_eq!(shown[0]["symbols"], json!(["PLMF"]));
    let id = &shown[0]["id"];
    let (_, v) = w.get(&format!("/api/news/story?id={id}")).await;
    assert_eq!(v["summary"]["text"], TEXT);
    assert_eq!(
        v["summary"]["from"],
        "the release, as MarketNewsAPI gives it (GlobeNewswire; received 0 minutes after it was published)"
    );
    assert_eq!(
        v["from"],
        "MarketNewsAPI's press releases, through your key"
    );
    assert_eq!(
        detail(&w),
        ("ok".into(), "1 asked · 1 listed, 1 read, 1 new".into())
    );
    assert!(w.port.placed.lock().unwrap().is_empty());
}

#[tokio::test]
async fn each_ask_looks_back_past_the_last_good_one_and_further_every_ten_minutes() {
    let (w, secs) = sec_world(ny(8, 0));
    let from = async |answer: Result<Vec<u8>, String>| {
        let (_, asked) = round(&w, Ok(PRO.into()), move |_| answer.clone()).await;
        asked[0].0
    };
    let step = |s: i64| secs.fetch_add(s, std::sync::atomic::Ordering::SeqCst);
    let minutes = |m| chrono::Duration::minutes(m);
    from(Ok(page(vec![], None))).await;
    step(15);
    let last = ny(8, 0);
    assert_eq!(from(Ok(page(vec![], None))).await, last - minutes(5));
    step(600);
    let last = last + chrono::Duration::seconds(15);
    assert_eq!(from(Err("HTTP 500".into())).await, last - minutes(60));
    // Three hours down: from an hour before the last good one.
    step(3 * 3600);
    assert_eq!(
        from(Ok(page(vec![], None))).await,
        last - minutes(60),
        "nothing is skipped"
    );
}

#[tokio::test]
async fn every_page_of_the_window_is_read_and_no_more_than_four() {
    let (w, _) = sec_world(ny(8, 0));
    let full = |of: usize| -> Vec<Value> {
        (0..100)
            .map(|i| {
                let at = ny(7, 50) - chrono::Duration::seconds((of * 100 + i) as i64);
                release(
                    &format!("art_{of}_{i}"),
                    &format!("Story {of} {i}"),
                    Some("x"),
                    at,
                )
            })
            .collect()
    };
    let (_, asked) = round(&w, Ok(PRO.into()), move |at| {
        let n = match at {
            Some(PageAt::Token(t)) => t.parse().unwrap(),
            _ => 0,
        };
        Ok(page(full(n), Some(&(n + 1).to_string())))
    })
    .await;
    let pages: Vec<_> = asked.into_iter().map(|a| a.1).collect();
    let token = |t: &str| Some(PageAt::Token(t.into()));
    assert_eq!(pages, [None, token("1"), token("2"), token("3")]);
    assert_eq!(rows_of(&w, "MARKETNEWS").await.len(), 400);
    assert!(detail(&w).1.contains("more than 4 pages new"));
}

#[tokio::test]
async fn a_release_without_its_text_waits_for_it_ten_minutes_at_most() {
    let (w, secs) = sec_world(ny(8, 0));
    w.set_up().await;
    hold(&w, "me", "PLMF", 5.0);
    let mut live = w.app.news_live.subscribe();
    let once = async |body: Option<&str>| {
        let p = page(vec![release("art_1", DEAL, body, ny(7, 59))], None);
        round(&w, Ok(PRO.into()), move |_| Ok(p.clone())).await.1
    };
    once(None).await;
    assert!(rows_of(&w, "MARKETNEWS").await.is_empty());
    assert!(detail(&w).1.ends_with("0 new, 1 waiting for the text"));
    secs.fetch_add(480, std::sync::atomic::Ordering::SeqCst);
    // The same answer is read again, from the release's own time on.
    assert_eq!(once(None).await[0].0, ny(7, 55));
    assert!(rows_of(&w, "MARKETNEWS").await.is_empty());
    once(Some(TEXT)).await;
    assert_eq!(rows_of(&w, "MARKETNEWS").await.len(), 1);
    let push = live.try_recv().unwrap();
    assert_eq!(push["items"][0]["breaking"]["symbol"], "PLMF", "{push}");

    let p = page(
        vec![release("art_2", "No text comes", None, ny(8, 0))],
        None,
    );
    secs.store(ny(8, 10).timestamp(), std::sync::atomic::Ordering::SeqCst);
    round(&w, Ok(PRO.into()), move |_| Ok(p.clone())).await;
    assert_eq!(rows_of(&w, "MARKETNEWS").await.len(), 2);
}

#[tokio::test]
async fn one_story_from_two_sources_shows_once_and_is_told_once() {
    let (w, _) = sec_world(ny(8, 0));
    w.set_up().await;
    hold(&w, "me", "PLMF", 5.0);
    let mut live = w.app.news_live.subscribe();
    let mut told = async || {
        let mut n = (0, 0);
        while let Ok(p) = live.try_recv() {
            for i in p["items"].as_array().into_iter().flatten() {
                n.0 += 1;
                n.1 += usize::from(i.get("breaking").is_some());
            }
        }
        n
    };
    let shown = async || {
        let (_, v) = w.get("/api/news?filter=all").await;
        v["items"].as_array().unwrap().len()
    };
    let wire = |id: &str, title: &str, tickers: Value, at: DateTime<Utc>| {
        let item = json!({"id": id, "title": title, "body": "", "source": "prnewswire", "tickers": tickers,
            "url": format!("https://www.globenewswire.com/{id}"),
            "published_at": at.to_rfc3339(), "ingested_at": at.to_rfc3339()});
        wa_page(vec![item], 0)
    };
    let plmf = json!([{"exchange": "NASDAQ", "ticker": "PLMF"}]);
    // WireAlpha first, with another time and link.
    let first = wire("w-1", DEAL, plmf, ny(7, 56));
    w.app
        .press_round_with(&WIREALPHA, move |_| Ok(first.clone()))
        .await;
    assert_eq!(told().await, (1, 1));
    let again = page(vec![release("art_1", DEAL, Some(TEXT), ny(7, 59))], None);
    round(&w, Ok(PRO.into()), move |_| Ok(again.clone())).await;
    assert_eq!((told().await, shown().await), ((0, 0), 1));

    // WireAlpha first, but without the ticker: told when MarketNewsAPI brings it, and shown once.
    const RECALL: &str = "Palmfield Foods recalls all of its bread";
    let bare = wire("art_2", RECALL, json!([]), ny(7, 58));
    w.app
        .press_round_with(&WIREALPHA, move |_| Ok(bare.clone()))
        .await;
    assert_eq!(told().await, (1, 0));
    let named = page(vec![release("art_2", RECALL, Some(TEXT), ny(7, 58))], None);
    round(&w, Ok(PRO.into()), move |_| Ok(named.clone())).await;
    assert_eq!((told().await, shown().await), ((1, 1), 2));
}

#[tokio::test]
async fn a_daily_limit_is_spread_over_the_day_and_none_is_asked_past_it() {
    let secs = |h, m, left| marketnews_spread(ny(h, m), left).as_secs();
    // 15 hours from 4 AM to midnight UTC.
    assert_eq!(secs(4, 0, 250), 240);
    assert_eq!(secs(4, 0, 50), 1200);
    assert_eq!(secs(18, 59, 100), 1);
    assert_eq!((secs(19, 0, 250), secs(3, 59, 250)), (1800, 1800));

    let (w, _) = sec_world(ny(9, 0));
    let nothing = |_| Ok(page(vec![], None));
    let (wait, asked) = round(&w, Ok(trial(100)), nothing).await;
    assert_eq!((wait.as_secs(), asked.len()), (400, 1));
    let (wait, asked) = round(&w, Ok(trial(0)), nothing).await;
    assert_eq!((wait, asked.len()), (web::newsfeed::PRESS_EVERY, 0));
    assert_eq!(
        detail(&w),
        (
            "down".into(),
            "today's requests are used; it is asked again after midnight UTC".into()
        )
    );
    // The plan is renewed: the next look at the limit sees it.
    assert_eq!(round(&w, Ok(PRO.into()), nothing).await.0.as_secs(), 15);
    // With no limit known the trial's is taken.
    let (w, _) = sec_world(ny(9, 0));
    let (wait, asked) = round(&w, Err("HTTP 500".into()), nothing).await;
    assert_eq!((wait.as_secs(), asked.len()), (160, 1));

    assert_eq!(marketnews_left(PRO.as_bytes()), Ok(None));
    assert_eq!(marketnews_left(trial(7).as_bytes()), Ok(Some(7)));
    assert!(marketnews_left(b"{}").is_err());
}

#[tokio::test]
async fn an_ended_trial_a_refused_key_and_an_outage_leave_the_other_news_alone() {
    let (w, _) = sec_world(ny(9, 0));
    w.set_up().await;
    let (s, r) = w
        .post(
            "/api/setup/vendor",
            json!({"vendor": "marketnews", "key": "made-up-marketnews-0001"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{r}");
    let others = async |n: i64| {
        let story = wa_page(
            vec![wa_item(
                &format!("o-{n}"),
                "prnewswire",
                &format!("Acme opens plant number {n}"),
                5,
                &format!("https://www.prnewswire.com/o-{n}"),
            )],
            0,
        );
        let wait = w
            .app
            .press_round_with(&WIREALPHA, move |_| Ok(story.clone()))
            .await;
        assert_eq!(wait.as_secs(), 15);
        let story = ap_page(vec![ap_item(n, &format!("Apple opens store {n}"), 5)], None);
        w.app
            .press_round_with(&ALPACA, move |_| Ok(story.clone()))
            .await;
        for (code, rows) in [("WIREALPHA", n), ("ALPACA", n)] {
            assert_eq!(rows_of(&w, code).await.len() as i64, rows, "{code}");
            assert_eq!(source_line_screen(&w, code).state, "ok");
        }
    };

    // A trial that ended answers as the free plan: 50 a day, 15 minutes late, and no refusal.
    let free = json!({"data": {"plan": "free", "daily_limit": 50, "remaining_today": 40}});
    let mut late: Value = serde_json::from_slice(&page(vec![], None)).unwrap();
    late["meta"]["delayed_minutes"] = json!(15);
    let late = late.to_string().into_bytes();
    let (wait, _) = round(&w, Ok(free.to_string()), move |_| Ok(late.clone())).await;
    assert_eq!(wait.as_secs(), 1000);
    let (state, said) = detail(&w);
    assert_eq!(state, "ok");
    assert!(
        said.contains("this plan gives news 15 minutes late"),
        "{said}"
    );
    others(1).await;

    // Never sooner than the daily limit known last allows.
    for (n, why, waits) in [
        (2, "timed out", 1000),
        (3, "HTTP 503", 1000),
        (4, "HTTP 429", 4800),
        (5, "HTTP 401", 600),
    ] {
        let (wait, _) = round(&w, Err(why.into()), move |_| Err(why.into())).await;
        assert_eq!(wait.as_secs(), waits, "{why}");
        let (state, said) = detail(&w);
        assert_eq!(state, "down", "{why}");
        assert!(said.contains(why), "{said}");
        others(n).await;
    }
    assert!(detail(&w).1.contains("refused the key"));
    // A refused key is not asked with again.
    w.store
        .set_news_switch("MARKETNEWS", true, "jeszie")
        .unwrap();
    assert_eq!(w.app.marketnews_round().await, web::newsfeed::PRESS_EVERY);
    assert!(
        detail(&w)
            .1
            .contains("nothing is asked until the key changes")
    );
    w.app.press_test_passed(MARKETNEWS_VENDOR);
    assert!(w.app.first_wait(MARKETNEWS_VENDOR, Duration::ZERO) <= web::newsfeed::START_WAIT);
}

#[test]
fn a_page_says_whose_words_the_summary_is() {
    let v = serde_json::from_slice(&page(
        vec![release("art_1", DEAL, Some(TEXT), ny(8, 0))],
        None,
    ));
    let pg = marketnews_page(&v.unwrap(), &[]);
    let one: &PressItem = &pg.items[0];
    assert_eq!(one.0.source, MARKETNEWS.code);
    assert_eq!(one.1.as_deref(), Some(TEXT));
}

#[tokio::test]
async fn a_story_shows_its_summary_tone_and_publisher_whichever_source_had_it_first() {
    let (w, _) = sec_world(ny(8, 0));
    w.set_up().await;
    let wire = wa_item(
        "w-1",
        "prnewswire",
        DEAL,
        5,
        "https://www.prnewswire.com/w-1",
    );
    let mut wire = wa_page(vec![wire], 0);
    let mut v: Value = serde_json::from_slice(&wire).unwrap();
    v["data"][0]["published_at"] = json!(ny(7, 55).to_rfc3339());
    v["data"][0]["tickers"] = json!([{"exchange": "NASDAQ", "ticker": "PLMF"}]);
    wire = v.to_string().into_bytes();
    w.app
        .press_round_with(&WIREALPHA, move |_| Ok(wire.clone()))
        .await;
    let opened = async || {
        let (_, v) = w.get("/api/news?filter=all").await;
        let shown = v["items"].as_array().unwrap();
        assert_eq!((shown.len(), &shown[0]["source"]), (1, &json!("WIREALPHA")));
        let (s, v) = w
            .get(&format!("/api/news/story?id={}", shown[0]["id"]))
            .await;
        assert_eq!(s, StatusCode::OK, "{v}");
        v
    };
    let v = opened().await;
    assert_eq!((&v["publisher"], &v["tone"]), (&Value::Null, &Value::Null));
    let before = v["summary"].clone();

    // The first copy has neither summary nor tone, a later one has both, and the next leaves them out.
    let mut copy = release("art_1", DEAL, Some(TEXT), ny(7, 53));
    copy["publisher"] = json!("Palmfield Foods, Inc.");
    let bare = page(vec![copy.clone()], None);
    copy["summary"] = json!("Oakridge buys Palmfield for $7 a share.");
    copy["sentiment"] = json!({"headline": {"score": 0.41}, "body": {"score": -0.02}});
    let whole = page(vec![copy], None);
    for (n, answer) in [&bare, &whole, &bare].into_iter().enumerate() {
        let answer = answer.clone();
        round(&w, Ok(PRO.into()), move |_| Ok(answer.clone())).await;
        assert_eq!(rows_of(&w, "MARKETNEWS").await.len(), 1);
        let v = opened().await;
        assert_eq!(v["publisher"], "Palmfield Foods, Inc. (GlobeNewswire)");
        if n == 0 {
            assert_eq!((&v["summary"], &v["tone"]), (&before, &Value::Null));
        } else {
            let said = "Oakridge buys Palmfield for $7 a share.";
            assert_eq!(v["summary"]["text"], said);
            assert_eq!(v["summary"]["from"], "written by MarketNewsAPI's AI");
            assert_eq!(v["tone"], json!({"headline": 0.41, "body": -0.02}));
        }
    }
}

#[tokio::test]
async fn a_story_kept_from_before_is_asked_for_once_and_opens_without_an_answer() {
    let (w, _) = sec_world(ny(8, 0));
    let (plmf, at) = (vec!["PLMF".to_string()], ny(7, 0).to_rfc3339());
    let kept = |key| store::NewNews {
        key,
        published_at: &at,
        source: "MARKETNEWS",
        headline: key,
        link: None,
        symbols: &plmf,
        topics: &[],
    };
    w.store
        .add_news(
            &[kept("MARKETNEWS|art_1"), kept("MARKETNEWS|art_2")],
            ny(8, 0),
        )
        .unwrap();
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let open = async |id: i64, answer: Option<Result<Value, &str>>| {
        let mut v = json!({"summary": "as it was"});
        let log = asked.clone();
        let ask = answer.map(|a| {
            let a = a.map(|v| json!({"data": v}).to_string().into_bytes());
            let a = a.map_err(str::to_string);
            move |id: &str| {
                log.lock().unwrap().push(id.to_string());
                a
            }
        });
        w.app.add_extras_with(id, &mut v, ask).await;
        (v, asked.lock().unwrap().len())
    };
    let as_it_was = json!({"summary": "as it was"});
    // Off or refused: nothing is asked. No answer in time: asked again when it is opened again.
    assert_eq!(open(1, None).await, (as_it_was.clone(), 0));
    for n in 1..=2 {
        assert_eq!(
            open(1, Some(Err("timed out"))).await,
            (as_it_was.clone(), n)
        );
    }
    let mut story = release("art_1", "A release", Some(TEXT), ny(7, 0));
    story["summary"] = json!("In short.");
    let (v, n) = open(1, Some(Ok(story))).await;
    assert_eq!((&v["summary"]["text"], n), (&json!("In short."), 3));
    assert_eq!(v["publisher"], "GlobeNewswire");
    assert_eq!(open(1, Some(Err("not asked"))).await.1, 3);
    // An answer without a summary, or no such article, is an answer too.
    let bare = release("art_2", "A release", None, ny(7, 0));
    assert_eq!(open(2, Some(Ok(bare))).await.0["summary"], "as it was");
    assert_eq!(open(2, Some(Err("not asked"))).await.1, 4);
    assert_eq!(*asked.lock().unwrap(), ["art_1", "art_1", "art_1", "art_2"]);
    assert_eq!(open(999, Some(Err("not asked"))).await, (as_it_was, 4));
}

#[tokio::test]
async fn a_news_watch_judges_a_story_once_when_its_copy_comes_later() {
    let (w, secs) = sec_world(ny(8, 0));
    w.set_up().await;
    let yes = || {
        let said = json!([{"type": "text", "text": "{\"match\": true, \"why\": \"a deal\"}"}]);
        reply(said, "end_turn")
    };
    let m = Scripted::new(vec![yes(), yes(), yes(), yes()]);
    w.app.set_chat_model(m.clone());
    let watch = json!({"kind": "news", "condition": "tell me about any Palmfield news", "days": 2});
    let (s, v) = w.post("/api/watches", watch).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let judged = || m.bodies.lock().unwrap().len();
    // Long enough for the watch to look again after it fired.
    let look = async || {
        secs.fetch_add(7 * 3600, std::sync::atomic::Ordering::SeqCst);
        w.app.check_watches_at(w.app.host.now()).await;
    };
    look().await;
    let plmf = json!([{"exchange": "NASDAQ", "ticker": "PLMF"}]);
    for (n, later) in [(1, 0), (2, 3)] {
        let at = w.app.host.now();
        let title = format!("Palmfield Foods agrees to buy bakery number {n}");
        let item = json!({"id": format!("w-{n}"), "title": title, "body": "", "source": "prnewswire", "tickers": plmf,
            "url": format!("https://www.prnewswire.com/{n}"),
            "published_at": at.to_rfc3339(), "ingested_at": at.to_rfc3339()});
        let first = wa_page(vec![item], 0);
        w.app
            .press_round_with(&WIREALPHA, move |_| Ok(first.clone()))
            .await;
        look().await;
        assert_eq!(judged(), n, "the story is judged");
        let at = at + chrono::Duration::minutes(later);
        let copy = page(
            vec![release(&format!("art_{n}"), &title, Some(TEXT), at)],
            None,
        );
        round(&w, Ok(PRO.into()), move |_| Ok(copy.clone())).await;
        assert_eq!(rows_of(&w, "MARKETNEWS").await.len(), n);
        look().await;
        assert_eq!(judged(), n, "its copy, {later} minutes later, is not");
    }
}

#[tokio::test]
async fn an_archive_search_opens_from_its_own_answer_and_is_never_kept_as_news() {
    let (w, _) = sec_world(ny(8, 0));
    w.set_up().await;
    let mut old = release(
        "art_old",
        "FDA approves Palmfield's drug",
        Some("(Nasdaq: PLMF)"),
        ny(7, 59),
    );
    old["summary"] = json!("It may be sold from May.");
    old["sentiment"] = json!({"headline": {"score": 0.6}});
    let answer = page(vec![old], Some("more"));
    let v = w.app.archive_with(move || Ok(answer)).await.ok().unwrap();
    assert_eq!(v["next"], "more");
    let found = &v["items"][0];
    assert_eq!(found["headline"], "FDA approves Palmfield's drug");
    assert_eq!(found["symbols"], json!(["PLMF"]));
    assert_eq!(found["from"], "GlobeNewswire");
    assert_eq!(found["site"], "globenewswire.com");
    assert_eq!(found["summary"]["text"], "It may be sold from May.");
    assert_eq!(found["tone"], json!({"headline": 0.6, "body": null}));
    assert!(rows_of(&w, "MARKETNEWS").await.is_empty());

    // Its BTC is the coin. The app's BTC is a fund, so the story names no symbol.
    let coin = json!({"id": "art_btc", "title": "Bitcoin slips below $50K", "type": "news", "category": "crypto",
        "tickers": [{"exchange": "NYSEARCA", "ticker": "BTC"}], "published_at": ny(7, 58).to_rfc3339()});
    let answer = page(vec![coin], None);
    let coins = w.app.archive_with(move || Ok(answer)).await.ok().unwrap();
    assert_eq!(coins["items"][0]["headline"], "Bitcoin slips below $50K");
    assert_eq!(coins["items"][0]["symbols"], json!([]));

    // AskJ reads the same, without what only a screen needs.
    let read = web::news_archive::for_askj(&v, 15);
    assert_eq!(read["more"], true);
    assert_eq!(
        read["items"][0],
        json!({
            "time": found["published_at"], "headline": "FDA approves Palmfield's drug",
            "publisher": "GlobeNewswire", "symbols": ["PLMF"], "link": found["link"],
            "summary": "It may be sold from May.", "tone": 0.6,
        })
    );
    assert_eq!(web::news_archive::for_askj(&v, 0)["items"], json!([]));

    let failed = |e: &'static str| w.app.archive_with(move || Err(e.into()));
    assert!(failed("HTTP 429").await.is_err());
    assert!(w.app.archive_with(|| Ok(b"{}".to_vec())).await.is_err());
}

#[tokio::test]
async fn the_most_written_about_are_asked_for_once_in_five_minutes() {
    let (w, clock) = sec_world(ny(8, 0));
    w.set_up().await;
    let asked = Arc::new(Mutex::new(vec![]));
    let look = async |window: &str| {
        let log = asked.clone();
        let read = move |of: &'static str| {
            log.lock().unwrap().push(of);
            let one = json!({"symbol": "PLMF", "kind": "ticker", "articles": 12});
            Ok(json!({ "data": [one] }).to_string().into_bytes())
        };
        w.app.trending_with(window, read).await.ok()
    };
    let first = look("24h").await.unwrap();
    assert_eq!(first["items"], json!([{"symbol": "PLMF", "articles": 12}]));
    assert_eq!(look("24h").await.unwrap(), first);
    look("1h").await.unwrap();
    assert!(look("2h").await.is_none());
    assert_eq!(*asked.lock().unwrap(), ["24h", "1h"]);
    clock.store(ny(8, 5).timestamp(), std::sync::atomic::Ordering::SeqCst);
    assert_ne!(look("24h").await.unwrap()["at"], first["at"]);
    assert_eq!(*asked.lock().unwrap(), ["24h", "1h", "24h"]);
}

#[tokio::test]
async fn nothing_is_looked_up_while_the_source_is_off() {
    let (w, _) = sec_world(ny(8, 0));
    w.set_up().await;
    let (_, v) = w.get("/api/news?filter=all").await;
    assert_eq!(v["archive"], false);
    for path in ["archive?symbol=PLMF", "trending?window=1h"] {
        let (s, v) = w.get(&format!("/api/news/{path}")).await;
        assert_eq!(s, StatusCode::BAD_REQUEST);
        assert_eq!(v["error"], "MarketNewsAPI is off on Setup");
    }
    let (_, v) = w.get("/api/news/archive?symbol=a%26b").await;
    assert_eq!(v["error"], "not a ticker");
}

/// Its key is saved and it is switched on, for a user who holds `held`.
async fn world_that_follows(held: &[&str]) -> World {
    let (w, _) = sec_world(ny(8, 0));
    w.set_up().await;
    let env = w.dir.path().join(".env");
    let had = std::fs::read_to_string(&env).unwrap();
    std::fs::write(
        &env,
        format!("{had}\nMARKETNEWSAPI_KEY=made-up-live-key-02\n"),
    )
    .unwrap();
    w.store
        .set_news_switch("MARKETNEWS", true, "jeszie")
        .unwrap();
    for s in held {
        hold(&w, "me", s, 5.0);
    }
    w
}

/// One connection to the live stream that gives `articles` and ends with `end`: how long until the
/// next, and what was followed.
async fn followed(
    w: &World,
    articles: Vec<Value>,
    end: LiveEnd,
) -> (Option<Duration>, Vec<String>) {
    let channels: Arc<Mutex<Vec<String>>> = Arc::default();
    let log = channels.clone();
    let wait = w
        .app
        .marketnews_follow_with(&mut 0, move |_, wanted, keep, said| {
            *log.lock().unwrap() = wanted();
            assert!(keep());
            said(LiveSaid::Following(wanted().len()));
            for a in articles {
                said(LiveSaid::Article(Box::new(a)));
            }
            end
        })
        .await;
    let channels = channels.lock().unwrap().clone();
    (wait, channels)
}

fn live_plan(messages: Value) -> String {
    let ws = json!({"allowed": true, "max_connections": 1, "messages_limit": messages});
    json!({"data": {"plan": "pro", "daily_limit": 250, "remaining_today": 200, "websocket": ws}})
        .to_string()
}

#[tokio::test]
async fn nothing_is_followed_before_the_plan_is_known_or_without_a_stream_in_it() {
    let w = world_that_follows(&["PLMF"]).await;
    assert_eq!(followed(&w, vec![], LiveEnd::Stopped).await.0, None);
    let nothing = |_| Ok(page(vec![], None));
    round(&w, Ok(PRO.into()), nothing).await;
    assert_eq!(followed(&w, vec![], LiveEnd::Stopped).await.0, None);

    let w = world_that_follows(&["PLMF"]).await;
    round(&w, Ok(live_plan(json!(2500))), nothing).await;
    assert!(followed(&w, vec![], LiveEnd::Stopped).await.0.is_some());
    w.store
        .set_news_switch("MARKETNEWS", false, "jeszie")
        .unwrap();
    assert_eq!(followed(&w, vec![], LiveEnd::Stopped).await.0, None);
}

#[tokio::test]
async fn a_story_followed_live_is_kept_once_with_its_tone_and_told_once() {
    let w = world_that_follows(&["PLMF", "CARS"]).await;
    news::sec::ciks(&json!({
        "0": {"cik_str": 990001, "ticker": "PLMF", "title": "PALMFIELD FOODS, INC."},
        "1": {"cik_str": 990002, "ticker": "CARS", "title": "Cars.com Inc."}
    }));
    let nothing = |_| Ok(page(vec![], None));
    round(&w, Ok(live_plan(json!(2500))), nothing).await;
    let mut live = w.app.news_live.subscribe();
    let story = |id: &str, title: &str, ticker: &str| {
        let at = ny(7, 59).to_rfc3339();
        json!({"id": id, "title": title, "snippet": title, "body": null, "type": "news",
               "source": {"name": "Some Paper", "domain": "paper.example"},
               "url": format!("https://paper.example/{id}"), "sentiment": null,
               "listings": [{"symbol": ticker, "exchange": "NASDAQ"}],
               "published_at": at, "ingested_at": at})
    };
    // The same story comes twice, the second time with its tone.
    let first = story(
        "art_1",
        "Oakridge circles Palmfield Foods, sources say",
        "PLMF",
    );
    let mut again = first.clone();
    again["sentiment"] = json!({"headline": {"score": 0.3}, "body": {"score": 0.1}});
    let wrong = story("art_2", "Chinese cars take a third of the market", "CARS");
    let waits = release("art_3", DEAL, None, ny(7, 58));
    let (wait, channels) = followed(&w, vec![first, again, wrong, waits], LiveEnd::Stopped).await;
    assert_eq!(wait, Some(Duration::from_secs(1)));
    assert_eq!(channels[..2], ["ticker:CARS", "ticker:PLMF"]);
    assert_eq!(rows_of(&w, "MARKETNEWS").await.len(), 1);
    let (_, v) = w.get("/api/news?filter=all").await;
    let shown = v["items"].as_array().unwrap();
    assert_eq!((shown.len(), &shown[0]["symbols"]), (1, &json!(["PLMF"])));
    let id = &shown[0]["id"];
    let (_, v) = w.get(&format!("/api/news/story?id={id}")).await;
    assert_eq!(v["tone"], json!({"headline": 0.3, "body": 0.1}));
    assert_eq!(v["publisher"], "Some Paper");
    assert!(live.try_recv().is_ok());
    assert!(live.try_recv().is_err(), "told once");

    // The round brings the release that waited, and the ticker its text gives. The stream's copy
    // of it changes nothing.
    let whole = release("art_3", DEAL, Some(TEXT), ny(7, 58));
    let answer = page(vec![whole.clone()], None);
    round(&w, Ok(live_plan(json!(2500))), move |_| Ok(answer.clone())).await;
    followed(&w, vec![whole], LiveEnd::Stopped).await;
    assert_eq!(rows_of(&w, "MARKETNEWS").await.len(), 2);
    let (_, v) = w.get("/api/news?filter=all").await;
    assert_eq!(v["items"].as_array().unwrap().len(), 2);
    assert_eq!(v["items"][1]["symbols"], json!(["PLMF"]));
}

#[tokio::test]
async fn the_live_stream_follows_watched_words_and_the_wires_where_messages_are_not_counted() {
    let w = world_that_follows(&["PLMF"]).await;
    w.app.set_chat_model(Scripted::new(vec![]));
    let condition = "tell me about any \"direct offering\"";
    let watch = json!({"kind": "news", "condition": condition, "days": 2});
    let (s, v) = w.post("/api/watches", watch).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let nothing = |_| Ok(page(vec![], None));
    round(&w, Ok(live_plan(json!(2500))), nothing).await;
    let mut story = release(
        "art_1",
        "Oakridge prices a direct offering",
        None,
        ny(7, 59),
    );
    story["type"] = json!("news");
    story["source"] = json!({"name": "Some Paper", "domain": "paper.example"});
    let (_, channels) = followed(&w, vec![story], LiveEnd::Stopped).await;
    assert_eq!(channels[..2], ["keyword:direct offering", "ticker:PLMF"]);
    let wires = |all: &[String]| all.iter().filter(|c| c.starts_with("source:")).count();
    assert_eq!(wires(&channels), 0);
    assert_eq!(rows_of(&w, "MARKETNEWS").await.len(), 1);

    let w = world_that_follows(&["PLMF"]).await;
    round(&w, Ok(live_plan(Value::Null)), nothing).await;
    let (_, channels) = followed(&w, vec![], LiveEnd::Stopped).await;
    assert_eq!(wires(&channels), 5, "{channels:?}");
    assert_eq!(channels[0], "source:globenewswire.com");
    // A key it refuses waits an hour, a lost connection only seconds.
    let (wait, _) = followed(&w, vec![], LiveEnd::Refused).await;
    assert_eq!(wait, Some(Duration::from_secs(3600)));
    let (wait, _) = followed(&w, vec![], LiveEnd::Closed("gone".into())).await;
    assert!(wait.unwrap() < Duration::from_secs(10));
}

#[tokio::test]
async fn askj_looks_in_the_archive_only_with_something_to_look_for() {
    let (w, _) = sec_world(ny(8, 0));
    w.set_up().await;
    let ask = |input: Value| {
        let app = w.app.clone();
        async move { app.run_tool("search_news_archive", &input).await }
    };
    let off = "MarketNewsAPI is off on Setup";
    let day = json!({"symbol": "PLMF", "words": "\"direct offering\"", "kind": "press_release",
                     "from": "2020-03-02", "to": "2020-03-03", "limit": 5});
    assert_eq!(ask(day).await.unwrap_err(), off);
    assert_eq!(ask(json!({"words": "offering"})).await.unwrap_err(), off);
    for bad in [
        json!({}),
        json!({"limit": 5}),
        json!({"symbol": "PLMF", "kind": "rumor"}),
        json!({"symbol": "PLMF", "from": "2020-03-03", "to": "2020-03-02"}),
        json!({"symbol": "PLMF", "cursor": "x"}),
        json!({"symbol": "PLMF", "from": "yesterday"}),
    ] {
        assert_ne!(ask(bad.clone()).await.unwrap_err(), off, "{bad}");
    }
    assert!(!web::claude_tools::WRITE_TOOLS.contains(&"search_news_archive"));
}
