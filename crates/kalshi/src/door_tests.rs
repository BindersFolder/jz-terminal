use chrono::TimeZone as _;
use serde_json::json;
use store::{KalshiEventCap, KalshiLimits, KalshiStop, Store};

use crate::door::{Door, new_coid};
use crate::fake::Fake;
use crate::limits::{self, Action, Side, StopKind, StopSale, Ticket};
use crate::{Client, Site, save_key, stops};

const ID: &str = "0b5d3c1e-1111-4222-8333-444455556666";

fn ed_pem() -> String {
    use ed25519_dalek::pkcs8::EncodePrivateKey as _;
    ed25519_dalek::SigningKey::from_bytes(&[7; 32])
        .to_pkcs8_pem(Default::default())
        .unwrap()
        .to_string()
}

struct World {
    _dir: tempfile::TempDir,
    root: std::path::PathBuf,
    st: Store,
    fake: Fake,
}

fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    save_key(&root, Site::Demo, ID, &ed_pem()).unwrap();
    save_key(&root, Site::Live, ID, &ed_pem()).unwrap();
    let st = Store::open(&root.join("s.db")).unwrap();
    let fake = Fake::start();
    fake.market("KXFED", 61.0, 63.0);
    World {
        _dir: dir,
        root,
        st,
        fake,
    }
}

impl World {
    fn door(&self, site: Site) -> Door<'_> {
        Door::with(
            Client::fake(&self.root, site, &self.fake.base),
            &self.st,
            "key:test",
        )
    }
}

fn day() -> chrono::DateTime<chrono::Utc> {
    chrono::Utc.with_ymd_and_hms(2026, 1, 1, 5, 0, 0).unwrap()
}

fn buy(count: u32, limit: u32) -> Ticket {
    Ticket {
        ticker: "KXFED".into(),
        action: Action::Buy,
        side: Side::Yes,
        count,
        limit_cents: limit,
        slippage_cents: None,
        stop_cents: None,
        stop_kind: None,
        stop_floor_cents: None,
    }
}

fn send(d: &Door<'_>, t: &Ticket) -> Result<crate::door::Sent, String> {
    let fresh = d.fresh(&t.ticker, day(), "2026-01-01")?;
    let (c, _) = limits::check(t, &fresh.room(d.site()))?;
    Ok(d.place(&c, &new_coid(d.site()), "ticket"))
}

#[test]
fn a_resting_buy_is_written_before_and_after_and_carries_its_client_order_id() {
    let w = world();
    let d = w.door(Site::Demo);
    let s = send(&d, &buy(5, 50)).unwrap();
    assert!(s.ok, "{}", s.words);
    assert_eq!(s.status, "resting");
    let posts = w.fake.posts();
    assert_eq!(posts.len(), 1);
    assert_eq!(posts[0]["client_order_id"], s.client_order_id.as_str());
    assert_eq!(posts[0]["price"], "0.5000");
    let row = w.st.kalshi_order(&s.client_order_id).unwrap().unwrap();
    assert_eq!(
        (row.status.as_str(), row.site.as_str(), row.account.as_str()),
        ("resting", "demo", "key:test")
    );
    assert_eq!(row.kalshi_order_id, s.order_id);
    assert!(row.opening && row.at_risk_cents == 250 + limits::fee_cents(5, 50));
    assert!(s.tell.is_empty());
}

#[test]
fn a_store_that_cannot_take_the_intent_sends_nothing() {
    let w = world();
    let d = w.door(Site::Demo);
    let fresh = d.fresh("KXFED", day(), "2026-01-01").unwrap();
    let (c, _) = limits::check(&buy(1, 50), &fresh.room(Site::Demo)).unwrap();
    w.st.refuse_writes_for_tests(true).unwrap();
    let s = d.place(&c, &new_coid(Site::Demo), "ticket");
    w.st.refuse_writes_for_tests(false).unwrap();
    assert!(!s.ok);
    assert!(s.words.contains("nothing was sent"), "{}", s.words);
    assert!(w.fake.posts().is_empty());
}

#[test]
fn the_same_client_order_id_is_never_sent_twice() {
    let w = world();
    let d = w.door(Site::Demo);
    let fresh = d.fresh("KXFED", day(), "2026-01-01").unwrap();
    let (c, _) = limits::check(&buy(1, 50), &fresh.room(Site::Demo)).unwrap();
    let coid = new_coid(Site::Demo);
    assert!(d.place(&c, &coid, "ticket").ok);
    let again = d.place(&c, &coid, "ticket");
    assert!(!again.ok);
    assert!(again.words.contains("sent already"), "{}", again.words);
    assert_eq!(w.fake.posts().len(), 1);
}

#[test]
fn an_unclear_answer_is_settled_by_reading_back_never_by_sending_again() {
    let w = world();
    let d = w.door(Site::Demo);
    w.fake.state.lock().unwrap().create_then_500 = true;
    let s = send(&d, &buy(2, 50)).unwrap();
    assert_eq!(s.status, "resting", "{}", s.words);
    assert!(s.words.contains("read back"), "{}", s.words);
    assert_eq!(w.fake.posts().len(), 1);
    let row = w.st.kalshi_order(&s.client_order_id).unwrap().unwrap();
    assert_eq!(row.status, "resting");
    assert!(row.kalshi_order_id.is_some());
    {
        let mut f = w.fake.state.lock().unwrap();
        f.refuse_503 = true;
        f.reads_lag = true;
    }
    let s = send(&d, &buy(1, 40)).unwrap();
    assert_eq!(s.status, "unknown", "{}", s.words);
    assert_eq!(d.unclear_cents(), 40 + limits::fee_cents(1, 40));
    let in_secs = |n: i64| chrono::Utc::now() + chrono::Duration::seconds(n);
    w.fake.state.lock().unwrap().reads_lag = false;
    let (st, words) = d.settle_at(&s.client_order_id, in_secs(601)).unwrap();
    assert_eq!(st, "unknown", "{words}");
    assert!(words.contains("one more read"), "{words}");
    assert_eq!(d.unclear_cents(), 40 + limits::fee_cents(1, 40));
    let (st, words) = d.settle_at(&s.client_order_id, in_secs(662)).unwrap();
    assert_eq!(st, "not_placed", "{words}");
    assert_eq!(d.unclear_cents(), 0);
    assert_eq!(w.fake.posts().len(), 2);
}

#[test]
fn every_limit_refuses_before_anything_is_sent() {
    let w = world();
    let d = w.door(Site::Demo);
    let e = send(&d, &buy(20, 63)).err().unwrap();
    assert!(e.contains("per order"), "{e}");
    w.fake.market("OTHER", 45.0, 46.0);
    w.fake.hold("OTHER", 100.0);
    let e = send(&d, &buy(10, 63)).err().unwrap();
    assert!(e.contains("in total"), "{e}");
    w.fake.hold("OTHER", 0.0);
    w.st.set_kalshi_limits(
        "demo",
        "key:test",
        KalshiLimits {
            daily_loss_cents: 100,
            ..KalshiLimits::default()
        },
        "",
        "",
        "t",
    )
    .unwrap();
    {
        let mut f = w.fake.state.lock().unwrap();
        let t = chrono::Utc::now().to_rfc3339();
        f.fills.push(json!({"fill_id": "a", "order_id": "x", "ticker": "KXFED", "book_side": "bid", "count_fp": "10.00", "yes_price_dollars": "0.6000", "fee_cost": "0.0000", "created_time": t}));
        f.fills.push(json!({"fill_id": "b", "order_id": "y", "ticker": "KXFED", "book_side": "ask", "count_fp": "10.00", "yes_price_dollars": "0.4000", "fee_cost": "0.0000", "created_time": t}));
    }
    let e = send(&d, &buy(1, 50)).err().unwrap();
    assert!(limits::is_daily_loss(&e) && e.contains("$2.00"), "{e}");
    assert!(w.fake.posts().is_empty());
}

#[test]
fn the_event_cap_counts_all_markets_in_the_event_and_is_separate_on_live() {
    let w = world();
    let d = w.door(Site::Demo);
    w.fake.market("OTHER", 45.0, 46.0);
    w.fake.market("ELSE", 50.0, 51.0);
    {
        let mut f = w.fake.state.lock().unwrap();
        for (t, e) in [("KXFED", "FED-1"), ("OTHER", "FED-1"), ("ELSE", "OTHER-2")] {
            f.markets.get_mut(t).unwrap()["event_ticker"] = json!(e);
        }
    }
    w.fake.hold("OTHER", 50.0);
    w.fake.hold("ELSE", 1.0);
    w.fake.resting("KXFED", "bid", 40.0, 5.0);
    w.st.set_kalshi_event_cap(
        "demo",
        "key:test",
        KalshiEventCap {
            on: true,
            max_cents: 2_500,
        },
        "",
        "",
        "t",
    )
    .unwrap();
    let e = send(&d, &buy(3, 50)).err().unwrap();
    assert_eq!(
        e,
        "Event cap: $24.59 already in FED-1, this adds $1.56, cap $25.00"
    );
    assert!(w.fake.posts().is_empty());
    w.st.set_kalshi_event_cap(
        "demo",
        "key:test",
        KalshiEventCap {
            on: true,
            max_cents: 2_700,
        },
        "",
        "",
        "t",
    )
    .unwrap();
    assert!(send(&d, &buy(3, 50)).unwrap().ok);
    let live = w.door(Site::Live);
    w.st.set_kalshi_live("key:test", true, "t").unwrap();
    assert!(send(&live, &buy(3, 50)).unwrap().ok);
    assert_eq!(w.fake.posts().len(), 2);
}

#[test]
fn an_event_that_cannot_be_mapped_is_unchecked_and_does_not_block() {
    let w = world();
    let d = w.door(Site::Demo);
    w.fake
        .state
        .lock()
        .unwrap()
        .markets
        .get_mut("KXFED")
        .unwrap()["event_ticker"] = json!("FED-1");
    w.fake.hold("MISSING", 1.0);
    w.st.set_kalshi_event_cap(
        "demo",
        "key:test",
        KalshiEventCap {
            on: true,
            max_cents: 1,
        },
        "",
        "",
        "t",
    )
    .unwrap();
    let fresh = d.fresh("KXFED", day(), "2026-01-01").unwrap();
    let (_, p) = limits::check(&buy(1, 50), &fresh.room(Site::Demo)).unwrap();
    assert_eq!(p.event_cap_status.as_deref(), Some("event cap: unchecked"));
    assert!(send(&d, &buy(1, 50)).unwrap().ok);
    w.fake.state.lock().unwrap().positions_500 = true;
    let e = d.fresh("KXFED", day(), "2026-01-01").err().unwrap();
    assert!(e.ends_with("; event cap: unchecked"), "{e}");
}

fn cap_event(w: &World, max_cents: i64) {
    w.fake
        .state
        .lock()
        .unwrap()
        .markets
        .get_mut("KXFED")
        .unwrap()["event_ticker"] = json!("FED-1");
    let cap = KalshiEventCap {
        on: true,
        max_cents,
    };
    w.st.set_kalshi_event_cap("demo", "key:test", cap, "", "", "t")
        .unwrap();
}

fn ticker_reads(w: &World) -> usize {
    let f = w.fake.state.lock().unwrap();
    f.log
        .iter()
        .filter(|l| l.0 == "GET" && l.1.starts_with("/markets?tickers="))
        .count()
}

#[test]
fn the_event_cap_counts_an_order_just_filled_while_positions_lag() {
    let w = world();
    let d = w.door(Site::Demo);
    cap_event(&w, 700);
    let now_buy = Ticket {
        slippage_cents: Some(0),
        ..buy(10, 63)
    };
    assert_eq!(send(&d, &now_buy).unwrap().status, "executed");
    w.fake.state.lock().unwrap().positions_lag = true;
    let e = send(&d, &buy(1, 63)).err().unwrap();
    assert!(e.starts_with("Event cap: $6.47 already in FED-1"), "{e}");
}

#[test]
fn the_event_cap_counts_a_part_filled_order_as_the_total_limit_does() {
    let w = world();
    let d = w.door(Site::Demo);
    cap_event(&w, 100_000);
    w.fake.state.lock().unwrap().fill_at_most = Some(5.0);
    assert!(send(&d, &buy(10, 63)).unwrap().ok);
    w.fake.state.lock().unwrap().fill_at_most = None;
    let fresh = d.fresh("KXFED", day(), "2026-01-01").unwrap();
    let (_, p) = limits::check(&buy(1, 63), &fresh.room(Site::Demo)).unwrap();
    let total = format!("${:.2}", p.at_risk_now_cents as f64 / 100.0);
    let status = p.event_cap_status.unwrap();
    assert!(
        status.starts_with(&format!("event cap: {total} already")),
        "{status} vs {total}"
    );
}

#[test]
fn the_event_cap_reads_more_than_a_hundred_markets_in_pages() {
    let w = world();
    let d = w.door(Site::Demo);
    let names: Vec<String> = (0..150).map(|i| format!("KXM{i}")).collect();
    for t in &names {
        w.fake.market(t, 40.0, 41.0);
    }
    assert_eq!(d.client().markets(&names).unwrap().len(), 150);
    assert_eq!(ticker_reads(&w), 2);
}

#[test]
fn a_sale_skips_the_event_caps_market_read() {
    let w = world();
    let d = w.door(Site::Demo);
    cap_event(&w, 1);
    w.fake.market("OTHER", 45.0, 46.0);
    w.fake.hold("OTHER", 1.0);
    w.fake.hold("KXFED", 3.0);
    let sell = Ticket {
        action: Action::Sell,
        ..buy(1, 50)
    };
    let fresh = d.fresh_for("KXFED", false, day(), "2026-01-01").unwrap();
    assert!(limits::check(&sell, &fresh.room(Site::Demo)).is_ok());
    assert_eq!(ticker_reads(&w), 0);
    d.fresh("KXFED", day(), "2026-01-01").unwrap();
    assert_eq!(ticker_reads(&w), 1);
}

#[test]
fn an_order_just_filled_counts_at_risk_while_kalshis_positions_lag() {
    let w = world();
    let d = w.door(Site::Demo);
    w.st.set_kalshi_limits(
        "demo",
        "key:test",
        KalshiLimits {
            total_cents: 1_000,
            ..KalshiLimits::default()
        },
        "",
        "",
        "t",
    )
    .unwrap();
    let now_buy = Ticket {
        slippage_cents: Some(0),
        ..buy(10, 63)
    };
    let s = send(&d, &now_buy).unwrap();
    assert_eq!(s.status, "executed", "{}", s.words);
    w.fake.state.lock().unwrap().positions_lag = true;
    let e = send(&d, &now_buy).err().unwrap();
    assert!(
        e.starts_with("$6.47 is at risk now (with $6.47 filled in the last two minutes")
            && e.contains("in total"),
        "{e}"
    );
    assert_eq!(w.fake.posts().len(), 1);
    let later = chrono::Utc::now() + chrono::Duration::seconds(121);
    assert_eq!(d.just_filled_at(later), 0);
    assert_eq!(d.just_filled_at(chrono::Utc::now()), 647);
}

#[test]
fn live_is_off_until_turned_on_and_a_sale_of_what_is_held_still_goes() {
    let w = world();
    let d = w.door(Site::Live);
    let e = send(&d, &buy(1, 50)).err().unwrap();
    assert!(e.starts_with("Live trading is off"), "{e}");
    w.st.set_kalshi_live("key:test", true, "t").unwrap();
    let fresh = d.fresh("KXFED", day(), "2026-01-01").unwrap();
    let (c, _) = limits::check(&buy(1, 50), &fresh.room(Site::Live)).unwrap();
    w.st.set_kalshi_live("key:test", false, "t").unwrap();
    let s = d.place(&c, &new_coid(Site::Live), "ticket");
    assert_eq!(s.status, "refused");
    assert!(w.fake.posts().is_empty());
    w.fake.hold("KXFED", 3.0);
    let sell = Ticket {
        action: Action::Sell,
        slippage_cents: Some(1),
        ..buy(3, 61)
    };
    let s = send(&d, &sell).unwrap();
    assert!(s.ok && s.status == "executed", "{}", s.words);
    assert_eq!(w.fake.posts()[0]["reduce_only"], true);
    assert!(s.tell[0].starts_with("Kalshi LIVE order"), "{:?}", s.tell);
}

#[test]
fn cancel_and_the_off_switch_say_what_failed_and_leave_it_listed() {
    let w = world();
    let d = w.door(Site::Demo);
    let a = w.fake.resting("KXFED", "bid", 40.0, 5.0);
    let b = w.fake.resting("KXFED", "ask", 70.0, 2.0);
    w.fake.state.lock().unwrap().cancel_500.push(b.clone());
    let out = d.cancel_all("cancel_all").unwrap();
    assert_eq!(out.len(), 2);
    assert!(
        out.iter()
            .any(|s| s.ok && s.order_id.as_deref() == Some(a.as_str()))
    );
    let bad = out
        .iter()
        .find(|s| s.order_id.as_deref() == Some(b.as_str()))
        .unwrap();
    assert!(
        !bad.ok && bad.words.contains("not cancelled"),
        "{}",
        bad.words
    );
    let left = d.client().resting().unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].order_id, b);
    w.fake.state.lock().unwrap().cancel_500.clear();
    w.fake.hold("KXFED", 4.0);
    let out = sell_all(&d, 2);
    assert!(out.iter().all(|s| s.ok), "{out:?}");
    let posts = w.fake.posts();
    let close = posts.last().unwrap();
    assert_eq!(
        (
            close["side"].as_str(),
            close["price"].as_str(),
            close["reduce_only"].as_bool()
        ),
        (Some("ask"), Some("0.5900"), Some(true))
    );
    assert!(d.client().resting().unwrap().is_empty());
    assert!(d.client().open_positions().unwrap().is_empty());
}

#[test]
fn sell_everything_sells_nothing_where_an_offer_to_sell_could_not_be_cancelled() {
    let w = world();
    let d = w.door(Site::Demo);
    w.fake.market("KXOTHER", 30.0, 32.0);
    w.fake.hold("KXFED", 3.0);
    w.fake.hold("KXOTHER", 2.0);
    let offer = w.fake.resting("KXFED", "ask", 80.0, 3.0);
    w.fake.resting("KXOTHER", "ask", 70.0, 1.0);
    w.fake.state.lock().unwrap().cancel_500.push(offer.clone());
    let out = sell_all(&d, 2);
    let posts = w.fake.posts();
    assert_eq!(posts.len(), 1, "{out:?}");
    assert_eq!(posts[0]["ticker"], "KXOTHER");
    let fed = out
        .iter()
        .find(|s| s.words.starts_with("KXFED: not sold"))
        .unwrap();
    assert!(
        !fed.ok
            && fed.unfilled == 3.0
            && fed
                .words
                .contains("an offer to sell there could not be cancelled first"),
        "{fed:?}"
    );
    assert_eq!(d.client().open_positions().unwrap().len(), 1);
    w.fake.state.lock().unwrap().cancel_500.clear();
    w.fake.state.lock().unwrap().positions_500 = true;
    let out = sell_all(&d, 2);
    assert!(out[0].ok && out[0].words.ends_with("cancelled"), "{out:?}");
    let last = out.last().unwrap();
    assert!(
        !last.ok
            && last
                .words
                .starts_with("nothing sold: the positions could not be read"),
        "{last:?}"
    );
    assert_eq!(w.fake.posts().len(), 1);
}

#[test]
fn a_sale_that_fills_nothing_or_part_says_so() {
    let w = world();
    let d = w.door(Site::Demo);
    w.fake.hold("KXFED", 4.0);
    w.fake.state.lock().unwrap().fill_at_most = Some(0.0);
    let out = sell_all(&d, 2);
    let s = out.last().unwrap();
    assert_eq!((s.asked, s.filled, s.unfilled), (4.0, 0.0, 4.0));
    assert!(
        s.words.ends_with("nothing filled at that price"),
        "{}",
        s.words
    );
    w.fake.state.lock().unwrap().fill_at_most = Some(1.0);
    let out = sell_all(&d, 2);
    let s = out.last().unwrap();
    assert_eq!((s.filled, s.unfilled), (1.0, 3.0));
    assert!(
        s.words.ends_with("sold 1 of 4, 3 not sold at that price"),
        "{}",
        s.words
    );
    w.fake.state.lock().unwrap().fill_at_most = None;
    let out = sell_all(&d, 2);
    let s = out.last().unwrap();
    assert_eq!((s.asked, s.filled, s.unfilled), (3.0, 3.0, 0.0));
    let s = send(&d, &buy(5, 50)).unwrap();
    assert_eq!((s.status.as_str(), s.unfilled), ("resting", 0.0));
}

#[test]
fn a_watched_stop_fires_one_closing_order_once() {
    let w = world();
    let d = w.door(Site::Demo);
    let t = Ticket {
        stop_cents: Some(55),
        stop_kind: Some(StopKind::Market),
        slippage_cents: Some(1),
        ..buy(4, 63)
    };
    let s = send(&d, &t).unwrap();
    assert_eq!(s.status, "executed", "{}", s.words);
    assert!(
        s.words.contains("stop 55¢, at market, watched"),
        "{}",
        s.words
    );
    let all = w.st.kalshi_stops(&["armed"]).unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(stops::sale_of(&all[0]), StopSale::Market);
    look(&w);
    assert_eq!(w.fake.posts().len(), 1);
    w.fake.market("KXFED", 54.0, 56.0);
    let out = look(&w);
    let posts = w.fake.posts();
    assert_eq!(posts.len(), 2, "{out:?}");
    assert_eq!(
        (
            posts[1]["side"].as_str(),
            posts[1]["price"].as_str(),
            posts[1]["count"].as_str()
        ),
        (Some("ask"), Some("0.0100"), Some("4.00"))
    );
    assert!(out.tell.iter().any(|l| l.contains("fired")), "{out:?}");
    assert_eq!(w.st.kalshi_stops(&["fired"]).unwrap().len(), 1);
    look(&w);
    assert_eq!(w.fake.posts().len(), 2);
}

#[test]
fn a_stop_that_could_not_sell_is_said() {
    let w = world();
    let d = w.door(Site::Demo);
    w.fake.hold("KXFED", 2.0);
    w.st.kalshi_add_stop(&KalshiStop {
        id: 0,
        site: "demo".into(),
        account: "key:test".into(),
        product: "prediction".into(),
        ticker: "KXFED".into(),
        side: "yes".into(),
        count: 2.0,
        stop_cents: 70.0,
        slippage_cents: 0.0,
        from_order: String::new(),
        status: String::new(),
        order_coid: None,
        detail: String::new(),
        created_at: String::new(),
        updated_at: String::new(),
    })
    .unwrap();
    w.fake.state.lock().unwrap().refuse_503 = true;
    w.fake.state.lock().unwrap().reads_lag = true;
    let out = look_door(&d, &w.st);
    assert!(
        out.tell
            .iter()
            .any(|l| l.contains("whether it sold is not known yet")),
        "{out:?}"
    );
    let armed = w.st.kalshi_stops(&["armed"]).unwrap();
    assert_eq!(armed.len(), 1);
    assert!(
        armed[0].detail.starts_with("answer not clear (try 1); "),
        "{armed:?}"
    );
}

#[test]
fn an_order_on_an_exchange_with_no_cash_is_refused_before_it_is_sent() {
    let w = world();
    let d = w.door(Site::Demo);
    w.fake.market_on("KXTENNIS", 50.0, 52.0, 3, 10.0);
    w.fake.state.lock().unwrap().cash = Some(vec![(0, 100_000), (3, 0)]);
    let t = Ticket {
        ticker: "KXTENNIS".into(),
        ..buy(1, 40)
    };
    assert_eq!(send(&d, &t).err().unwrap(), crate::NO_CASH);
    assert!(w.fake.posts().is_empty());
    let fresh = d.fresh("KXTENNIS", day(), "2026-01-01").unwrap();
    let mut room = fresh.room(Site::Demo);
    room.cash_here = None;
    let (c, _) = limits::check(&t, &room).unwrap();
    let s = d.place(&c, &new_coid(Site::Demo), "ticket");
    assert!(!s.ok && s.words.ends_with(crate::NO_CASH), "{}", s.words);
    assert!(send(&d, &buy(1, 40)).unwrap().ok);
}

#[test]
fn cash_moves_between_exchanges_through_the_door_and_is_read_back() {
    let w = world();
    let d = w.door(Site::Demo);
    w.fake.state.lock().unwrap().cash = Some(vec![(0, 100_000), (2, 0)]);
    assert!(d.move_plan(0, 0, 100).is_err());
    assert!(d.move_plan(0, 5, 100).err().unwrap().contains("exchange 5"));
    assert!(
        d.move_plan(2, 0, 100)
            .err()
            .unwrap()
            .contains("holds $0.00")
    );
    let p = d.move_plan(0, 2, 2_500).unwrap();
    assert_eq!(
        p.words(),
        "Move $25.00 from exchange 0 to exchange 2. Exchange 0: $1,000.00 now, $975.00 after. Exchange 2: $0.00 now, $25.00 after."
    );
    let s = d.move_cash(&p, "move");
    assert!(s.ok, "{}", s.words);
    let posts = w.fake.posts();
    assert_eq!(posts.len(), 1);
    assert_eq!(
        (
            posts[0]["amount"].as_i64(),
            posts[0]["source"].as_str(),
            posts[0]["destination"].as_str(),
            posts[0]["source_exchange_shard"].as_i64(),
            posts[0]["destination_exchange_shard"].as_i64()
        ),
        (
            Some(250_000),
            Some("event_contract"),
            Some("event_contract"),
            Some(0),
            Some(2)
        )
    );
    let id = posts[0]["client_transfer_id"].as_str().unwrap();
    assert_eq!((id.len(), &id[14..15]), (36, "4"));
    let row = w.st.kalshi_order(id).unwrap().unwrap();
    assert_eq!(
        (row.kind.as_str(), row.product.as_str(), row.status.as_str()),
        ("transfer", "money", "done")
    );
    let b = d.client().balance().unwrap();
    assert_eq!((b.cash_on(0), b.cash_on(2)), (Some(97_500), Some(2_500)));
    let p = d.move_plan(0, 2, 100).unwrap();
    w.st.refuse_writes_for_tests(true).unwrap();
    let s = d.move_cash(&p, "move");
    w.st.refuse_writes_for_tests(false).unwrap();
    assert!(!s.ok && s.words.contains("nothing was sent"), "{}", s.words);
    assert_eq!(w.fake.posts().len(), 1);
    w.fake.state.lock().unwrap().transfer_times = Some(100);
    let p = d.move_plan(0, 2, 100).unwrap();
    let s = d.move_cash(&p, "move");
    assert!(
        !s.ok && s.words.contains("NOT the $1.00 asked"),
        "{}",
        s.words
    );
}

fn stop_on(w: &World, count: f64, stop: f64, from: &str) {
    w.st.kalshi_add_stop(&KalshiStop {
        id: 0,
        site: "demo".into(),
        account: "key:test".into(),
        product: "prediction".into(),
        ticker: "KXFED".into(),
        side: "yes".into(),
        count,
        stop_cents: stop,
        slippage_cents: StopSale::Market.kept(),
        from_order: from.into(),
        status: String::new(),
        order_coid: None,
        detail: String::new(),
        created_at: String::new(),
        updated_at: String::new(),
    })
    .unwrap();
}

fn sell_all(d: &Door<'_>, slippage: u32) -> Vec<crate::door::Sent> {
    let hold: Vec<(String, u32)> = d
        .sale_prices(slippage)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(p, c)| c.ok().map(|c| (p.ticker, c.ticket().worst_cents())))
        .collect();
    d.sell_everything(&hold).unwrap()
}

fn look_door(d: &Door<'_>, st: &Store) -> stops::Looked {
    let mut out = stops::Looked::default();
    let mut readings = stops::Readings::default();
    let t0 = chrono::Utc::now();
    for k in 0..2 {
        let all = st.kalshi_stops(&["armed", "firing"]).unwrap();
        let at = t0 + chrono::Duration::seconds(10 * k);
        stops::look_with(d, st, &all, &mut readings, at, &mut out);
    }
    out.trouble.dedup();
    out
}

fn look_later(d: &Door<'_>, st: &Store, secs: i64) -> stops::Looked {
    let mut out = stops::Looked::default();
    let mut readings = stops::Readings::default();
    let t0 = chrono::Utc::now() + chrono::Duration::seconds(secs);
    for k in 0..2 {
        let all = st.kalshi_stops(&["armed", "firing"]).unwrap();
        let at = t0 + chrono::Duration::seconds(10 * k);
        stops::look_with(d, st, &all, &mut readings, at, &mut out);
    }
    out
}

fn look(w: &World) -> stops::Looked {
    look_door(&w.door(Site::Demo), &w.st)
}

#[test]
fn a_stop_that_cannot_be_checked_is_trouble_and_told_once_then_told_when_checked_again() {
    let w = world();
    w.fake.hold("KXFED", 2.0);
    stop_on(&w, 2.0, 30.0, "");
    assert!(look(&w).trouble.is_empty());
    w.fake.market("KXFED", 0.0, 63.0);
    let l = look(&w);
    assert!(
        l.trouble[0].contains("no one is bidding") && l.trouble[0].ends_with("; 2 YES still held"),
        "{l:?}"
    );
    w.fake.state.lock().unwrap().markets.clear();
    assert!(look(&w).trouble[0].contains("could not be read"));
    let off = Door::with(
        Client::fake(&w.root, Site::Demo, "http://127.0.0.1:9/trade-api/v2"),
        &w.st,
        "key:test",
    );
    let out = look_door(&off, &w.st);
    assert_eq!(out.trouble.len(), 1, "{out:?}");
    assert_eq!(w.st.kalshi_stops(&["armed"]).unwrap().len(), 1);
    let mut watch = stops::Watch::default();
    let t0 = chrono::Utc
        .with_ymd_and_hms(2026, 11, 30, 15, 0, 0)
        .unwrap();
    let at = |s: i64| t0 + chrono::Duration::seconds(s);
    assert!(watch.note(Site::Demo, &out.trouble, at(0)).is_empty());
    assert!(watch.note(Site::Demo, &out.trouble, at(50)).is_empty());
    assert_eq!(watch.trouble(Site::Demo).unwrap().since, at(0));
    let told = watch.note(Site::Demo, &out.trouble, at(60));
    assert!(
        told[0].starts_with("Kalshi Demo: stops NOT checked since 15:00:00 UTC"),
        "{told:?}"
    );
    assert!(watch.note(Site::Demo, &out.trouble, at(70)).is_empty());
    assert!(watch.trouble(Site::Live).is_none());
    let again = watch.note(Site::Demo, &[], at(200));
    assert!(
        again[0].contains("checked again") && again[0].contains("15:03:20"),
        "{again:?}"
    );
    assert!(watch.trouble(Site::Demo).is_none());
    assert!(watch.note(Site::Demo, &out.trouble, at(300)).is_empty());
    assert!(watch.note(Site::Demo, &[], at(310)).is_empty());
}

#[test]
fn stops_nobody_watched_while_the_program_was_down_are_told_at_the_start() {
    let w = world();
    let t0 = chrono::Utc
        .with_ymd_and_hms(2026, 11, 30, 15, 0, 0)
        .unwrap();
    assert!(stops::gap_after_restart(&w.st, t0).is_empty());
    stop_on(&w, 2.0, 30.0, "");
    stops::keep_looked(&w.st, Site::Demo, t0);
    assert!(stops::gap_after_restart(&w.st, t0 + chrono::Duration::seconds(20)).is_empty());
    let told = stops::gap_after_restart(&w.st, t0 + chrono::Duration::minutes(25));
    assert_eq!(
        told,
        vec!["Kalshi Demo: 1 stop(s) were not watched from Nov 30 15:00 UTC to Nov 30 15:25 UTC (this program was not running).".to_string()]
    );
}

#[test]
fn a_fired_stop_cancels_the_rest_of_its_own_buy() {
    let w = world();
    let d = w.door(Site::Demo);
    let t = Ticket {
        stop_cents: Some(55),
        stop_kind: Some(StopKind::Market),
        ..buy(5, 60)
    };
    let s = send(&d, &t).unwrap();
    assert_eq!(s.status, "resting");
    let id = s.order_id.clone().unwrap();
    {
        let mut f = w.fake.state.lock().unwrap();
        let o = f
            .orders
            .iter_mut()
            .find(|o| o["order_id"] == id.as_str())
            .unwrap();
        o["remaining_count_fp"] = json!("3.00");
        o["fill_count_fp"] = json!("2.00");
        f.positions.insert("KXFED".into(), 2.0);
    }
    w.fake.market("KXFED", 54.0, 56.0);
    let out = look(&w);
    assert!(out.tell.iter().any(|l| l.contains("fired")), "{out:?}");
    assert!(d.client().resting().unwrap().is_empty(), "{out:?}");
    assert!(d.client().open_positions().unwrap().is_empty());
}

#[test]
fn a_slow_cancel_of_the_rest_of_its_own_buy_never_holds_the_stops_sale_past_the_bound() {
    let w = world();
    let d = w.door(Site::Demo);
    let t = Ticket {
        stop_cents: Some(55),
        stop_kind: Some(StopKind::Market),
        ..buy(5, 60)
    };
    let s = send(&d, &t).unwrap();
    let id = s.order_id.clone().unwrap();
    {
        let mut f = w.fake.state.lock().unwrap();
        let o = f
            .orders
            .iter_mut()
            .find(|o| o["order_id"] == id.as_str())
            .unwrap();
        o["remaining_count_fp"] = json!("3.00");
        o["fill_count_fp"] = json!("2.00");
        f.positions.insert("KXFED".into(), 2.0);
        f.cancel_delay_ms = 2_000;
    }
    w.fake.market("KXFED", 54.0, 56.0);
    let out = look(&w);
    let cancel = w.fake.arrivals("DELETE", "/portfolio/events/orders/")[0];
    let sale = *w
        .fake
        .arrivals("POST", "/portfolio/events/orders")
        .last()
        .unwrap();
    let took = sale.duration_since(cancel);
    assert!(took < std::time::Duration::from_millis(1_500), "{took:?}");
    assert_eq!(w.fake.posts().len(), 2, "the buy and the sale: {out:?}");
    assert_eq!(w.fake.posts()[1]["reduce_only"], true);
    assert!(
        out.tell
            .iter()
            .any(|l| l.contains("the rest of its own buy was not cancelled before the sale")),
        "{out:?}"
    );
    assert!(out.tell.iter().any(|l| l.contains("fired")), "{out:?}");
}

#[test]
fn a_read_of_what_rests_slower_than_the_cancels_share_still_lets_the_stop_sell() {
    let w = world();
    w.fake.hold("KXFED", 3.0);
    stop_with(&w, "yes", 3.0, 62.0, StopSale::Market);
    let mut looks = Looks::new(&w);
    looks.at(0);
    w.fake.state.lock().unwrap().delay_ms = 450;
    let out = looks.at(10);
    w.fake.state.lock().unwrap().delay_ms = 0;
    assert_eq!(w.fake.posts().len(), 1, "{out:?}");
    assert_eq!(w.fake.posts()[0]["reduce_only"], true);
}

#[test]
fn a_hit_stop_sells_nothing_while_an_offer_to_sell_cannot_be_cancelled() {
    let w = world();
    let d = w.door(Site::Demo);
    w.fake.hold("KXFED", 3.0);
    let offer = w.fake.resting("KXFED", "ask", 80.0, 3.0);
    w.fake.state.lock().unwrap().cancel_500.push(offer);
    stop_on(&w, 3.0, 62.0, "");
    let out = look(&w);
    assert!(w.fake.posts().is_empty(), "{out:?}");
    assert!(
        out.tell[0].contains(
            "trying to sell (nothing sent yet): an offer to sell there could not be cancelled"
        ),
        "{out:?}"
    );
    let mut watch = stops::Watch::default();
    let t0 = chrono::Utc::now();
    let at = |s: i64| t0 + chrono::Duration::seconds(s);
    let standing = vec![
        "stop on KXTHIN at 40¢, at market: no one is bidding, so it can neither be checked nor sold"
            .to_string(),
    ];
    assert!(watch.note(Site::Demo, &standing, at(0)).is_empty());
    assert_eq!(watch.note(Site::Demo, &standing, at(61)).len(), 1);
    let mut both = standing.clone();
    both.push(
        "stop on KXFED at 62¢, at market: hit, NOT sold: this program's store cannot write".into(),
    );
    let told = watch.note(Site::Demo, &both, at(70));
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(
        told[0].starts_with("Kalshi Demo: stop on KXFED at 62¢, at market: hit, NOT sold"),
        "{told:?}"
    );
    assert!(watch.note(Site::Demo, &both, at(80)).is_empty());
    assert!(watch.note(Site::Demo, &standing, at(90)).is_empty());
    assert_eq!(watch.note(Site::Demo, &both, at(100)).len(), 1);
    assert_eq!(w.st.kalshi_stops(&["armed"]).unwrap().len(), 1);
    w.fake.state.lock().unwrap().cancel_500.clear();
    let out = look(&w);
    assert_eq!(w.fake.posts().len(), 1, "{out:?}");
    assert!(d.client().open_positions().unwrap().is_empty());
}

#[test]
fn a_stop_that_could_not_be_saved_is_said_with_the_order() {
    let w = world();
    let d = w.door(Site::Demo);
    let t = Ticket {
        stop_cents: Some(30),
        stop_kind: Some(StopKind::Market),
        ..buy(2, 40)
    };
    let mut sent = send(&d, &buy(2, 40)).unwrap();
    w.st.refuse_writes_for_tests(true).unwrap();
    d.arm_stop(&mut sent, &t, "jzk-d-x");
    w.st.refuse_writes_for_tests(false).unwrap();
    assert!(sent.stop_failed);
    assert!(
        sent.words
            .ends_with("THE STOP at 30¢ WAS NOT SAVED: nothing watches this order"),
        "{}",
        sent.words
    );
    assert!(!sent.words.contains("watched"));
    assert!(w.st.kalshi_stops(&[]).unwrap().is_empty());
}

#[test]
fn a_new_key_for_the_same_account_keeps_limits_the_live_switch_and_stops() {
    let w = world();
    crate::fake::point(&w.root, &w.fake.base);
    let low = KalshiLimits {
        per_order_cents: 300,
        total_cents: 900,
        daily_loss_cents: 500,
    };
    let first = Door::open(&w.root, &w.st, Site::Live).unwrap();
    let key_name = crate::account_of(&w.root, Site::Live).unwrap();
    assert_eq!(first.account(), key_name);
    w.st.set_kalshi_limits("live", first.account(), low, "", "", "t")
        .unwrap();
    w.st.set_kalshi_live(first.account(), true, "t").unwrap();
    drop(first);
    save_key(&w.root, Site::Live, "1111-2222-3333-4444", &ed_pem()).unwrap();
    let d = Door::open(&w.root, &w.st, Site::Live).unwrap();
    assert_eq!(d.account(), key_name);
    assert_eq!(d.limits(), low);
    assert!(d.live_on());
    let t = Ticket {
        stop_cents: Some(30),
        stop_kind: Some(StopKind::Market),
        ..buy(2, 40)
    };
    assert_eq!(send(&d, &t).unwrap().status, "resting");
    drop(d);
    let d = Door::open(&w.root, &w.st, Site::Live).unwrap();
    let named = d.account().to_string();
    assert!(
        named.starts_with("user:") && !named.contains("u-1"),
        "{named}"
    );
    assert_eq!(d.limits(), low);
    assert!(d.live_on());
    assert_eq!(w.st.kalshi_orders("live", &named, &[], 9).unwrap().len(), 1);
    drop(d);
    save_key(&w.root, Site::Live, "5555-6666-7777-8888", &ed_pem()).unwrap();
    assert_eq!(crate::account(&w.root, &w.st, Site::Live).unwrap(), named);
    let d = Door::open(&w.root, &w.st, Site::Live).unwrap();
    assert_eq!(
        (d.account(), d.limits(), d.live_on()),
        (named.as_str(), low, true)
    );
    let armed = w.st.kalshi_stops(&["armed"]).unwrap();
    assert_eq!(armed[0].account, named);
    let out = look_door(&d, &w.st);
    assert!(out.trouble.is_empty() && out.said.is_empty(), "{out:?}");
    assert_eq!(w.st.kalshi_stops(&["armed"]).unwrap().len(), 1);
    drop(d);
    std::fs::remove_file(w.root.join("kalshi/live/key_id")).unwrap();
    assert_eq!(crate::account(&w.root, &w.st, Site::Live).unwrap(), named);
    save_key(&w.root, Site::Live, "9999-aaaa-bbbb-cccc", &ed_pem()).unwrap();
    w.fake.state.lock().unwrap().user = Some("u-2".into());
    for o in w.fake.state.lock().unwrap().orders.iter_mut() {
        o["user_id"] = json!("u-2");
    }
    let d = Door::open(&w.root, &w.st, Site::Live).unwrap();
    assert_ne!(d.account(), named);
    assert_eq!(d.limits(), KalshiLimits::default());
    assert!(!d.live_on());
    let said =
        w.st.query_json(
            "SELECT after FROM changes WHERE what = 'Kalshi account (Live)'",
            &[],
        )
        .unwrap();
    assert_eq!(said.len(), 1);
    assert!(!w.st.kalshi_limits("demo", &named).unwrap().1);
}

#[test]
fn a_stop_fires_on_two_readings_in_a_row_ten_seconds_apart_not_on_one() {
    let w = world();
    let d = w.door(Site::Demo);
    w.fake.hold("KXFED", 2.0);
    stop_on(&w, 2.0, 55.0, "");
    let mut readings = stops::Readings::default();
    let t0 = chrono::Utc::now();
    let mut at = |secs: i64, bid: f64| {
        w.fake.market("KXFED", bid, bid + 2.0);
        let mut out = stops::Looked::default();
        let all = w.st.kalshi_stops(&["armed", "firing"]).unwrap();
        let now = t0 + chrono::Duration::seconds(secs);
        stops::look_with(&d, &w.st, &all, &mut readings, now, &mut out);
        out
    };
    let out = at(0, 50.0);
    assert!(
        out.said[0].contains("fires if the next reading is too"),
        "{out:?}"
    );
    at(10, 60.0);
    assert!(w.fake.posts().is_empty());
    at(20, 50.0);
    assert!(w.fake.posts().is_empty());
    at(25, 50.0);
    assert!(w.fake.posts().is_empty());
    let out = at(30, 55.0);
    let posts = w.fake.posts();
    assert_eq!(posts.len(), 1, "{out:?}");
    assert_eq!(posts[0]["price"], "0.0100");
    assert_eq!(w.st.kalshi_stops(&["fired"]).unwrap().len(), 1);
}

#[test]
fn a_stop_at_market_fires_and_sells_under_any_bid() {
    for (held, bid, ask, side, body_side, price) in [
        (2.0, 5.0, 7.0, "yes", "ask", "0.0100"),
        (2.0, 1.0, 3.0, "yes", "ask", "0.0100"),
        (-2.0, 93.0, 95.0, "no", "bid", "0.9900"),
    ] {
        let w = world();
        let d = w.door(Site::Demo);
        w.fake.hold("KXFED", held);
        stop_with(&w, side, 2.0, 62.0, StopSale::Market);
        w.fake.market("KXFED", bid, ask);
        let out = look_door(&d, &w.st);
        let posts = w.fake.posts();
        assert_eq!(posts.len(), 1, "{out:?}");
        assert_eq!(
            (
                posts[0]["side"].as_str(),
                posts[0]["price"].as_str(),
                posts[0]["time_in_force"].as_str(),
                posts[0]["reduce_only"].as_bool()
            ),
            (
                Some(body_side),
                Some(price),
                Some("immediate_or_cancel"),
                Some(true)
            ),
            "{out:?}"
        );
        assert!(
            out.tell.iter().any(|l| l.starts_with(&format!(
                "Kalshi stop on KXFED {} at 62¢, at market (bid ",
                side.to_uppercase()
            )) && l.contains(": fired:")),
            "{out:?}"
        );
        assert_eq!(w.st.kalshi_stops(&["fired"]).unwrap().len(), 1);
        assert!(d.client().open_positions().unwrap().is_empty());
    }
}

struct Looks<'a> {
    w: &'a World,
    readings: stops::Readings,
    t0: chrono::DateTime<chrono::Utc>,
}

impl<'a> Looks<'a> {
    fn new(w: &'a World) -> Looks<'a> {
        Looks {
            w,
            readings: Default::default(),
            t0: chrono::Utc::now(),
        }
    }

    fn at(&mut self, secs: i64) -> stops::Looked {
        let all = self.w.st.kalshi_stops(&["armed", "firing"]).unwrap();
        self.at_with(&all, secs)
    }

    fn at_with(&mut self, all: &[KalshiStop], secs: i64) -> stops::Looked {
        let d = self.w.door(Site::Demo);
        let mut out = stops::Looked::default();
        let now = self.t0 + chrono::Duration::seconds(secs);
        stops::look_with(&d, &self.w.st, all, &mut self.readings, now, &mut out);
        out
    }
}

fn stop_with(w: &World, side: &str, count: f64, stop: f64, sale: StopSale) {
    w.st.kalshi_add_stop(&KalshiStop {
        id: 0,
        site: "demo".into(),
        account: "key:test".into(),
        product: "prediction".into(),
        ticker: "KXFED".into(),
        side: side.into(),
        count,
        stop_cents: stop,
        slippage_cents: sale.kept(),
        from_order: String::new(),
        status: String::new(),
        order_coid: None,
        detail: String::new(),
        created_at: String::new(),
        updated_at: String::new(),
    })
    .unwrap();
}

#[test]
fn a_hit_stop_that_did_not_sell_is_said_and_goes_again_at_each_look() {
    let w = world();
    let d = w.door(Site::Demo);
    w.fake.hold("KXFED", 3.0);
    stop_with(&w, "yes", 3.0, 62.0, StopSale::NoLower(56));
    w.fake.state.lock().unwrap().fill_at_most = Some(0.0);
    let mut looks = Looks::new(&w);
    looks.at(0);
    let out = looks.at(10);
    assert_eq!(w.fake.posts().len(), 1, "{out:?}");
    assert!(
        out.tell.iter().any(|l| l.starts_with(
            "Kalshi stop on KXFED YES at 62¢, no lower than 56¢ (bid 61¢): trying to sell (1 try): "
        ) && l.ends_with(
            "; why is not known (the best bid is now 61¢); 3 YES still held by this program's count"
        )),
        "{out:?}"
    );
    assert!(line_of(&w).starts_with("trying to sell (1 try): "));
    looks.at(11);
    w.fake.market("KXFED", 60.0, 62.0);
    looks.at(12);
    let posts = w.fake.posts();
    assert_eq!(posts.len(), 3);
    assert!(posts.iter().all(|p| p["price"] == "0.5600"), "{posts:?}");
    assert_eq!(d.client().open_positions().unwrap()[0].yes, 3.0);
    w.fake.state.lock().unwrap().fill_at_most = None;
    let out = looks.at(13);
    assert!(
        out.tell
            .iter()
            .any(|l| l.contains(": fired after 4 tries:")),
        "{out:?}"
    );
    assert_eq!(w.st.kalshi_stops(&["fired"]).unwrap().len(), 1);
    assert!(d.client().open_positions().unwrap().is_empty());
}

#[test]
fn a_stop_at_my_price_never_sells_under_it_and_in_a_fast_fall_waits_for_its_price() {
    let w = world();
    let d = w.door(Site::Demo);
    w.fake.hold("KXFED", 3.0);
    stop_with(&w, "yes", 3.0, 62.0, StopSale::NoLower(56));
    w.fake.market("KXFED", 50.0, 52.0);
    let mut looks = Looks::new(&w);
    looks.at(0);
    let out = looks.at(10);
    assert_eq!(out.tell.len(), 1, "{out:?}");
    assert!(
        out.tell[0].ends_with("trying to sell (nothing sent yet): the best bid is 50¢, under the 56¢ it sells no lower than"),
        "{out:?}"
    );
    for secs in [11, 40, 100, 200] {
        let out = looks.at(secs);
        assert!(out.tell.is_empty() && out.trouble.is_empty(), "{out:?}");
    }
    assert!(w.fake.posts().is_empty());
    assert_eq!(d.client().open_positions().unwrap()[0].yes, 3.0);
    w.fake.market("KXFED", 57.0, 59.0);
    looks.at(201);
    assert_eq!(w.fake.posts().len(), 1);
    assert_eq!(w.fake.posts()[0]["price"], "0.5600");
    assert_eq!(w.st.kalshi_stops(&["fired"]).unwrap().len(), 1);
}

#[test]
fn an_at_market_stop_that_does_not_sell_says_which_case_it_was_and_what_is_still_held() {
    let w = world();
    let d = w.door(Site::Demo);
    w.fake.hold("KXFED", 3.0);
    stop_with(&w, "yes", 3.0, 62.0, StopSale::Market);
    w.fake.market("KXFED", 0.5, 3.0);
    let mut looks = Looks::new(&w);
    looks.at(0);
    let out = looks.at(10);
    let under = "trying to sell (nothing sent yet): the best bid is 0.50¢, under 1¢, which a sale in whole cents does not take";
    assert!(out.tell[0].ends_with(under), "{out:?}");
    looks.at(40);
    assert!(w.fake.posts().is_empty());
    assert_eq!(line_of(&w), under);
    assert_eq!(d.client().open_positions().unwrap()[0].yes, 3.0);

    for (held, side, book_side, yes_price, stop, said) in [
        (3.0, "yes", "bid", 61.0, 62.0, "at 61¢"),
        (-3.0, "no", "ask", 63.0, 40.0, "at 37¢"),
    ] {
        let w = world();
        let d = w.door(Site::Demo);
        w.fake.hold("KXFED", held);
        stop_with(&w, side, 3.0, stop, StopSale::Market);
        let mine = w.fake.resting("KXFED", book_side, yes_price, 5.0);
        {
            let mut f = w.fake.state.lock().unwrap();
            f.self_trade = true;
            f.cancel_500.push(mine.clone());
        }
        let mut looks = Looks::new(&w);
        looks.at(0);
        let out = looks.at(10);
        assert!(
            out.tell.iter().any(|l| l.ends_with(&format!(
                "; likely your own resting buy there {said} in the way (Kalshi does not trade you against yourself; its answer does not say why); 3 {} still held by this program's count",
                side.to_uppercase()
            ))),
            "{out:?}"
        );
        assert!(
            d.client()
                .resting()
                .unwrap()
                .iter()
                .any(|o| o.order_id == mine)
        );
    }

    let w = world();
    let d = w.door(Site::Demo);
    w.fake.hold("KXFED", 3.0);
    stop_with(&w, "yes", 3.0, 62.0, StopSale::Market);
    w.fake.state.lock().unwrap().fill_at_most = Some(1.0);
    let mut looks = Looks::new(&w);
    looks.at(0);
    let out = looks.at(10);
    assert!(
        out.tell.iter().any(
            |l| l.contains("trying to sell (1 try): 1 of 3 sold so far; ")
                && l.contains("; why is not known (the best bid is now 61¢); 2 YES still held by this program's count")
        ),
        "{out:?}"
    );
    assert_eq!(d.client().open_positions().unwrap()[0].yes, 2.0);
    assert_eq!(w.st.kalshi_stops(&["armed"]).unwrap().len(), 1);
}

fn cancelled_rows(w: &World) -> Vec<serde_json::Map<String, serde_json::Value>> {
    w.st.query_json(
        "SELECT before, after, by FROM changes WHERE what = 'Kalshi stop''s cancel of your buy (Demo)' ORDER BY id",
        &[],
    )
    .unwrap()
}

#[test]
fn an_at_market_stop_cancels_your_resting_buys_its_sale_would_meet_then_sells() {
    for (held, side, book_side, yes_price, stop, words) in [
        (3.0, "yes", "bid", 30.0, 62.0, "BUY YES 5 @ 30¢"),
        (-3.0, "no", "ask", 70.0, 40.0, "BUY NO 5 @ 30¢"),
    ] {
        let w = world();
        let d = w.door(Site::Demo);
        w.fake.hold("KXFED", held);
        stop_with(&w, side, 3.0, stop, StopSale::Market);
        let mine = w.fake.resting("KXFED", book_side, yes_price, 5.0);
        w.fake.market("KXTWO", 61.0, 63.0);
        let other = w.fake.resting("KXTWO", book_side, yes_price, 5.0);
        w.fake.state.lock().unwrap().self_trade = true;
        let mut looks = Looks::new(&w);
        looks.at(0);
        let out = looks.at(10);
        let log: Vec<(String, String)> = w
            .fake
            .state
            .lock()
            .unwrap()
            .log
            .iter()
            .map(|l| (l.0.clone(), l.1.clone()))
            .collect();
        let cancel = log
            .iter()
            .position(|l| l.0 == "DELETE" && l.1.contains(&mine))
            .unwrap_or_else(|| panic!("{log:?}"));
        let sale = log.iter().position(|l| l.0 == "POST").unwrap();
        assert!(cancel < sale, "{log:?}");
        assert!(!log.iter().any(|l| l.0 == "DELETE" && l.1.contains(&other)));
        assert_eq!(w.fake.posts().len(), 1);
        assert_eq!(w.st.kalshi_stops(&["fired"]).unwrap().len(), 1, "{out:?}");
        assert!(d.client().open_positions().unwrap().is_empty());
        let line = format!(
            "before its sale, the cancel of your resting buy there that the sale would meet: {words}: cancelled; read back: cancelled"
        );
        assert!(out.tell.iter().any(|l| l.ends_with(&line)), "{out:?}");
        let rows = cancelled_rows(&w);
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0]["after"], line.as_str());
        assert_eq!(rows[0]["by"], "the stop");
        let fired = w.st.kalshi_stops(&["fired"]).unwrap().remove(0);
        assert_eq!(
            stops::cancels_kept(&w.st, fired.id).as_deref(),
            Some(line.as_str())
        );
        let resting = d.client().resting().unwrap();
        assert!(!resting.iter().any(|o| o.order_id == mine));
        assert!(resting.iter().any(|o| o.order_id == other));
    }
}

#[test]
fn at_my_price_no_buy_of_yours_is_cancelled_and_a_failed_cancel_holds_nothing() {
    let w = world();
    let d = w.door(Site::Demo);
    w.fake.hold("KXFED", 3.0);
    stop_with(&w, "yes", 3.0, 62.0, StopSale::NoLower(56));
    let low = w.fake.resting("KXFED", "bid", 50.0, 5.0);
    let high = w.fake.resting("KXFED", "bid", 58.0, 5.0);
    w.fake.state.lock().unwrap().self_trade = true;
    let mut looks = Looks::new(&w);
    looks.at(0);
    let out = looks.at(10);
    let resting = d.client().resting().unwrap();
    assert!(resting.iter().any(|o| o.order_id == low), "{out:?}");
    assert!(resting.iter().any(|o| o.order_id == high), "{out:?}");
    assert!(
        !w.fake
            .state
            .lock()
            .unwrap()
            .log
            .iter()
            .any(|l| l.0 == "DELETE"),
        "{out:?}"
    );
    assert_eq!(w.fake.posts().len(), 1, "{out:?}");
    assert!(w.st.kalshi_stops(&["fired"]).unwrap().is_empty(), "{out:?}");
    assert!(cancelled_rows(&w).is_empty());

    let w = world();
    w.fake.hold("KXFED", 3.0);
    stop_with(&w, "yes", 3.0, 62.0, StopSale::Market);
    let mine = w.fake.resting("KXFED", "bid", 30.0, 5.0);
    w.fake.state.lock().unwrap().cancel_500.push(mine.clone());
    let mut looks = Looks::new(&w);
    looks.at(0);
    let out = looks.at(10);
    assert_eq!(w.fake.posts().len(), 1, "{out:?}");
    assert!(
        out.tell
            .iter()
            .any(|l| l.contains("BUY YES 5 @ 30¢: no clear answer")
                && l.contains("read back: STILL RESTING, it may fill, with no stop")
                && l.ends_with("; the sale went anyway")),
        "{out:?}"
    );
    assert_eq!(w.st.kalshi_stops(&["fired"]).unwrap().len(), 1, "{out:?}");
}

#[test]
fn slow_cancels_of_your_buys_never_hold_a_stops_sale_past_their_bound() {
    let w = world();
    w.fake.hold("KXFED", 3.0);
    stop_with(&w, "yes", 3.0, 62.0, StopSale::Market);
    let buys: Vec<String> = (0..3)
        .map(|_| w.fake.resting("KXFED", "bid", 30.0, 1.0))
        .collect();
    let mut looks = Looks::new(&w);
    looks.at(0);
    w.fake.state.lock().unwrap().write_delay_ms = 400;
    let out = looks.at(10);
    let deletes = w
        .fake
        .state
        .lock()
        .unwrap()
        .log
        .iter()
        .filter(|l| l.0 == "DELETE")
        .count();
    assert_eq!(deletes, 1, "{out:?}");
    assert_eq!(w.fake.posts().len(), 1, "{out:?}");
    let cancel = w.fake.arrivals("DELETE", "/portfolio/events/orders/")[0];
    let sale = w.fake.arrivals("POST", "/portfolio/events/orders")[0];
    let took = sale.duration_since(cancel);
    assert!(took < std::time::Duration::from_millis(1100), "{took:?}");
    let line = out
        .tell
        .iter()
        .find(|l| l.contains("before its sale, the cancel of your resting buys"))
        .unwrap_or_else(|| panic!("{out:?}"));
    assert_eq!(line.matches("it was left resting").count(), 2, "{line}");
    assert!(line.ends_with("; the sale went anyway"), "{line}");
    let resting = w.door(Site::Demo).client().resting().unwrap();
    assert!(
        buys.iter()
            .skip(1)
            .all(|b| resting.iter().any(|o| &o.order_id == b))
    );
}

fn buy_with_stop(side: Side, count: u32, limit: u32, stop: u32) -> Ticket {
    Ticket {
        side,
        slippage_cents: Some(0),
        stop_cents: Some(stop),
        stop_kind: Some(StopKind::Market),
        ..buy(count, limit)
    }
}

fn sold_rows(w: &World) -> Vec<serde_json::Map<String, serde_json::Value>> {
    w.st.query_json(
        "SELECT before, after, by FROM changes WHERE what = 'Kalshi stop sold (Demo)' ORDER BY id",
        &[],
    )
    .unwrap()
}

#[test]
fn a_stop_that_sells_tells_how_many_at_what_price_and_what_it_made_or_lost_against_its_buy() {
    for (side, limit, stop, fall, said) in [
        (
            Side::Yes,
            63,
            40,
            (38.0, 40.0),
            "sold 2 at 38¢: lost $0.50 against its buy at 63¢, before fees",
        ),
        (
            Side::No,
            39,
            30,
            (70.0, 72.0),
            "sold 2 at 28¢: lost $0.22 against its buy at 39¢, before fees",
        ),
    ] {
        let w = world();
        let d = w.door(Site::Demo);
        let s = send(&d, &buy_with_stop(side, 2, limit, stop)).unwrap();
        assert_eq!(s.filled, 2.0, "{}", s.words);
        w.fake.market("KXFED", fall.0, fall.1);
        let out = look_door(&d, &w.st);
        assert!(
            out.tell
                .iter()
                .any(|l| l.contains(": fired:") && l.ends_with(&format!("; {said}"))),
            "{out:?}"
        );
        let fired = w.st.kalshi_stops(&["fired"]).unwrap().remove(0);
        assert_eq!(stops::sold_kept(&w.st, fired.id).as_deref(), Some(said));
        let rows = sold_rows(&w);
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(
            rows[0]["before"],
            format!("KXFED {} 2 at {stop}¢, at market", side.word())
        );
        assert_eq!(rows[0]["after"], said);
        assert_eq!(rows[0]["by"], "the stop");
        assert!(stops::prices_later(&d, &w.st, chrono::Utc::now(), 600).is_empty());
    }
}

#[test]
fn when_several_stops_are_hit_in_one_look_every_sale_is_sent_before_any_price_is_read() {
    let w = world();
    let d = w.door(Site::Demo);
    let markets = ["KXFED", "KXTWO", "KXTRI"];
    for m in markets {
        w.fake.market(m, 61.0, 63.0);
        let t = Ticket {
            ticker: m.into(),
            ..buy_with_stop(Side::Yes, 2, 63, 40)
        };
        assert_eq!(send(&d, &t).unwrap().filled, 2.0);
    }
    for m in markets {
        w.fake.market(m, 38.0, 40.0);
    }
    let before = {
        let mut f = w.fake.state.lock().unwrap();
        f.reads_lag = true;
        f.log.len()
    };
    let out = look_door(&d, &w.st);
    let log: Vec<(String, String)> = w.fake.state.lock().unwrap().log[before..]
        .iter()
        .map(|l| (l.0.clone(), l.1.clone()))
        .collect();
    let sales: Vec<usize> = (0..log.len()).filter(|i| log[*i].0 == "POST").collect();
    let reads: Vec<usize> = (0..log.len())
        .filter(|i| log[*i].1.starts_with("/portfolio/fills"))
        .collect();
    assert_eq!(sales.len(), 3, "{log:?}");
    assert!(sales[2] < reads[0], "{log:?}");
    assert_eq!(reads.len(), 15, "{log:?}");
    for m in markets {
        assert!(
            out.tell.iter().any(|l| l.contains(m)
                && l.contains(": fired:")
                && l.ends_with("; sold 2; price not read yet")),
            "{out:?}"
        );
    }
    assert_eq!(sold_rows(&w).len(), 3);
    w.fake.state.lock().unwrap().reads_lag = false;
    let later = stops::prices_later(&d, &w.st, chrono::Utc::now(), 600);
    assert_eq!(later.len(), 3, "{later:?}");
    assert!(
        later.iter().all(|l| l.contains("sold 2 at 38¢")),
        "{later:?}"
    );
}

#[test]
fn an_unclear_sale_that_did_fill_is_read_back_at_the_next_try_and_fired_with_no_second_sale() {
    let w = world();
    let d = w.door(Site::Demo);
    send(&d, &buy_with_stop(Side::Yes, 2, 63, 40)).unwrap();
    w.fake.market("KXFED", 38.0, 40.0);
    {
        let mut f = w.fake.state.lock().unwrap();
        f.create_then_500 = true;
        f.reads_lag = true;
    }
    let mut looks = Looks::new(&w);
    looks.at(0);
    let out = looks.at(10);
    let row = w.st.kalshi_stops(&["armed"]).unwrap().remove(0);
    assert!(
        row.detail.starts_with(
            "answer not clear (try 1); hit; its sale's answer was not clear when it was sent (whether it sold is not known yet)"
        ),
        "{out:?}"
    );
    assert!(
        out.tell.iter().any(|l| l.ends_with(
            "while that is not known nothing more is sold, and if it is still not known two minutes on, the stop needs you; what is left is tried again as soon as it is known, at market, never for more than is held"
        )),
        "{out:?}"
    );
    assert_eq!(stops::sold_kept(&w.st, row.id), None);
    assert!(sold_rows(&w).is_empty());
    looks.at(20);
    looks.at(39);
    assert_eq!(w.fake.posts().len(), 2);
    w.fake.state.lock().unwrap().reads_lag = false;
    w.fake.hold("KXFED", 2.0);
    let out = looks.at(40);
    assert_eq!(w.fake.posts().len(), 2, "{out:?}");
    let said = "sold 2 at 38¢: lost $0.50 against its buy at 63¢, before fees";
    assert!(
        out.tell.iter().any(|l| l.contains(
            "fired; its sale's answer was not clear when it was sent; read back, 2 sold: all it covered"
        ) && l.ends_with(said)),
        "{out:?}"
    );
    let fired = w.st.kalshi_stops(&["fired"]).unwrap().remove(0);
    assert_eq!(fired.id, row.id);
    assert_eq!(stops::sold_kept(&w.st, fired.id).as_deref(), Some(said));
    let rows = sold_rows(&w);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0]["after"], said);
    let now = chrono::Utc::now();
    assert!(stops::prices_later(&d, &w.st, now, 600).is_empty());
    assert!(stops::prices_waiting(&w.st, now, 600).is_empty());
    looks.at(200);
    assert_eq!(w.fake.posts().len(), 2);
}

#[test]
fn a_stops_sale_with_an_unclear_answer_that_sold_part_or_none_is_tried_again_for_what_is_left() {
    let w = world();
    let d = w.door(Site::Demo);
    send(&d, &buy_with_stop(Side::Yes, 2, 63, 40)).unwrap();
    w.fake.market("KXFED", 38.0, 40.0);
    {
        let mut f = w.fake.state.lock().unwrap();
        f.create_then_500 = true;
        f.fill_at_most = Some(1.0);
    }
    let mut looks = Looks::new(&w);
    looks.at(0);
    let out = looks.at(10);
    let row = w.st.kalshi_stops(&["armed"]).unwrap().remove(0);
    assert!(
        row.detail
            .starts_with("answer not clear (try 1); hit; its sale's answer was not clear when it was sent (read back, 1 of 2 sold)"),
        "{out:?}"
    );
    assert_eq!(d.client().open_positions().unwrap()[0].yes, 1.0);
    w.fake.state.lock().unwrap().fill_at_most = None;
    let out = looks.at(40);
    let posts = w.fake.posts();
    assert_eq!(posts.len(), 3, "{out:?}");
    assert_eq!(posts[2]["count"], "1.00");
    assert_eq!(posts[2]["price"], "0.0100");
    assert_eq!(posts[2]["reduce_only"], true);
    assert!(
        out.tell
            .iter()
            .any(|l| l.contains(": fired after 2 tries:")),
        "{out:?}"
    );
    assert_eq!(w.st.kalshi_stops(&["fired"]).unwrap().len(), 1);
    assert!(d.client().open_positions().unwrap().is_empty());
    looks.at(200);
    assert_eq!(w.fake.posts().len(), 3);

    let w = world();
    let d = w.door(Site::Demo);
    send(&d, &buy_with_stop(Side::Yes, 2, 63, 40)).unwrap();
    w.fake.market("KXFED", 38.0, 40.0);
    {
        let mut f = w.fake.state.lock().unwrap();
        f.create_then_500 = true;
        f.fill_at_most = Some(0.0);
    }
    let mut looks = Looks::new(&w);
    looks.at(0);
    let out = looks.at(10);
    let row = w.st.kalshi_stops(&["armed"]).unwrap().remove(0);
    assert!(
        row.detail.starts_with(
            "answer not clear (try 1); hit; its sale's answer was not clear when it was sent (read back, it did not sell)"
        ),
        "{out:?}"
    );
    assert!(sold_rows(&w).is_empty());
    w.fake.state.lock().unwrap().fill_at_most = None;
    let out = looks.at(40);
    let posts = w.fake.posts();
    assert_eq!(posts.len(), 3, "{out:?}");
    assert_eq!(posts[2]["count"], "2.00");
    assert_eq!(w.st.kalshi_stops(&["fired"]).unwrap().len(), 1);
    assert!(d.client().open_positions().unwrap().is_empty());
}

#[test]
fn a_retry_never_sells_the_stops_count_again_while_a_sale_of_it_may_have_sold() {
    let w = world();
    w.fake.hold("KXFED", 10.0);
    stop_with(&w, "yes", 4.0, 62.0, StopSale::Market);
    {
        let mut f = w.fake.state.lock().unwrap();
        f.create_then_500 = true;
        f.reads_lag = true;
    }
    let mut looks = Looks::new(&w);
    looks.at(0);
    looks.at(10);
    for t in [40, 50, 60, 100] {
        let out = looks.at(t);
        assert_eq!(w.fake.posts().len(), 1, "at {t}: {out:?}");
    }
    w.fake.state.lock().unwrap().reads_lag = false;
    let out = looks.at(110);
    assert_eq!(w.fake.posts().len(), 1, "{out:?}");
    let fired = w.st.kalshi_stops(&["fired"]).unwrap();
    assert_eq!(fired.len(), 1, "{out:?}");
    assert!(
        stops::sold_kept(&w.st, fired[0].id)
            .unwrap_or_default()
            .starts_with("sold 4"),
        "{out:?}"
    );
    let held = w.door(Site::Demo).client().open_positions().unwrap()[0].yes;
    assert_eq!(held, 6.0);
}

#[test]
fn a_sale_still_not_known_two_minutes_on_leaves_the_stop_needing_you_and_nothing_more_is_sold() {
    let w = world();
    w.fake.hold("KXFED", 4.0);
    stop_with(&w, "yes", 4.0, 62.0, StopSale::Market);
    {
        let mut f = w.fake.state.lock().unwrap();
        f.create_then_500 = true;
        f.fill_at_most = Some(0.0);
        f.reads_lag = true;
    }
    let mut looks = Looks::new(&w);
    looks.at(0);
    looks.at(10);
    for t in [40, 60, 100] {
        let out = looks.at(t);
        assert!(out.tell.is_empty(), "at {t}: {out:?}");
        assert!(
            out.said.iter().any(|l| l.contains("the stop needs you")),
            "at {t}: {out:?}"
        );
    }
    let out = looks.at(140);
    assert!(
        out.tell
            .iter()
            .any(|l| l.contains("NEEDS YOU") && l.contains("Close on Positions")),
        "{out:?}"
    );
    let row = w.st.kalshi_stops(&["armed"]).unwrap().remove(0);
    assert!(row.detail.starts_with(stops::NEEDS_YOU), "{row:?}");
    assert!(stops::needs_you(&w.st, row.id));
    for t in [150, 200, 400] {
        let out = looks.at(t);
        assert!(out.tell.is_empty(), "at {t}: {out:?}");
    }
    assert_eq!(w.fake.posts().len(), 1);
    {
        let mut f = w.fake.state.lock().unwrap();
        f.reads_lag = false;
        f.fill_at_most = None;
    }
    let out = looks.at(410);
    assert!(
        out.tell.iter().any(|l| l.contains(stops::NEEDS_YOU)
            && l.contains("read back (0 sold in all)")
            && l.contains("does not watch again by itself")),
        "{out:?}"
    );
    assert!(stops::needs_you(&w.st, row.id));
    for t in [420, 430, 440, 1000, 2000] {
        let out = looks.at(t);
        assert!(out.tell.is_empty(), "at {t}: {out:?}");
    }
    assert_eq!(w.fake.posts().len(), 1);
    let row = w.st.kalshi_stops(&["armed"]).unwrap().remove(0);
    assert!(row.detail.starts_with(stops::NEEDS_YOU), "{row:?}");
    w.fake.hold("KXFED", 0.0);
    looks.at(2010);
    assert!(w.st.kalshi_stops(&["armed"]).unwrap().is_empty());
}

#[test]
fn a_read_that_gives_way_sends_nothing_while_a_look_waits_and_says_it_gave_way() {
    let w = world();
    let p = std::sync::Arc::new(crate::pace::Pace::default());
    let (r, gave) = crate::pace::giving_way(&p, || w.door(Site::Demo).client().open_positions());
    assert!(r.is_ok() && !gave);
    let sent = w.fake.state.lock().unwrap().log.len();
    let waiting = p.first();
    let (r, gave) = crate::pace::giving_way(&p, || w.door(Site::Demo).client().open_positions());
    assert!(gave);
    assert!(r.unwrap_err().contains(crate::GAVE_WAY));
    assert_eq!(w.fake.state.lock().unwrap().log.len(), sent, "nothing sent");
    drop(waiting);
    assert!(w.door(Site::Demo).client().open_positions().is_ok());
}

#[test]
fn an_at_my_price_stop_that_does_not_sell_behind_your_own_buy_says_why() {
    let w = world();
    w.fake.hold("KXFED", 3.0);
    stop_with(&w, "yes", 3.0, 62.0, StopSale::NoLower(56));
    w.fake.resting("KXFED", "bid", 58.0, 1.0);
    w.fake.state.lock().unwrap().self_trade = true;
    let mut looks = Looks::new(&w);
    looks.at(0);
    let out = looks.at(10);
    looks.at(11);
    assert_eq!(w.fake.posts().len(), 2, "{out:?}");
    assert!(
        line_of(&w).contains(
            "likely your own resting buy there at 56¢ or more in the way, at or above the price this stop sells at"
        ),
        "{}",
        line_of(&w)
    );
    assert!(
        out.tell.iter().any(|l| l.contains("your own resting buy")),
        "{out:?}"
    );
}

#[test]
fn a_stop_with_under_one_contract_left_says_so_once() {
    let w = world();
    w.fake.hold("KXFED", 3.0);
    stop_with(&w, "yes", 3.0, 62.0, StopSale::Market);
    w.fake.state.lock().unwrap().fill_at_most = Some(2.5);
    let mut looks = Looks::new(&w);
    looks.at(0);
    looks.at(10);
    assert_eq!(w.fake.posts().len(), 1);
    let out = looks.at(40);
    assert_eq!(w.fake.posts().len(), 1, "{out:?}");
    assert!(
        out.tell
            .iter()
            .any(|l| l
                .contains("under one contract left for it to sell (0.5 of its 3 not sold yet)")),
        "{out:?}"
    );
    let row = w.st.kalshi_stops(&["armed"]).unwrap().remove(0);
    assert!(row.detail.starts_with("under one contract left"), "{row:?}");
    let out = looks.at(50);
    assert!(out.tell.is_empty(), "said once: {out:?}");
}

struct Unreadable;

fn unreadable(names: &[&'static str]) -> Unreadable {
    crate::UNREADABLE.with(|u| *u.borrow_mut() = names.to_vec());
    Unreadable
}

impl Drop for Unreadable {
    fn drop(&mut self) {
        crate::UNREADABLE.with(|u| u.borrow_mut().clear());
    }
}

#[test]
fn a_failed_store_read_is_never_read_as_nothing_there() {
    let w = world();
    w.fake.hold("KXFED", 4.0);
    stop_with(&w, "yes", 4.0, 62.0, StopSale::Market);
    {
        let _u = unreadable(&["the stops"]);
        let mut readings = stops::Readings::default();
        let out = stops::look(
            &w.root,
            &w.st,
            Site::Demo,
            &mut readings,
            chrono::Utc::now(),
        );
        assert!(out.failed, "{out:?}");
        assert!(
            out.trouble
                .iter()
                .any(|l| l.contains("could not be read (the stops)")),
            "{out:?}"
        );
    }

    w.fake.state.lock().unwrap().create_then_500 = true;
    w.fake.state.lock().unwrap().reads_lag = true;
    let mut looks = Looks::new(&w);
    looks.at(0);
    looks.at(10);
    assert_eq!(w.fake.posts().len(), 1);
    w.fake.state.lock().unwrap().reads_lag = false;
    {
        let _u = unreadable(&["the rows of a stop's sales"]);
        for t in [40, 200, 210, 220, 300] {
            let out = looks.at(t);
            assert!(
                out.trouble
                    .iter()
                    .any(|l| l.contains("could not be read") && l.contains("nothing is sold")),
                "at {t}: {out:?}"
            );
        }
        assert_eq!(w.fake.posts().len(), 1);
        let id = w.st.kalshi_stops(&["armed"]).unwrap()[0].id;
        let _m = unreadable(&["a stop's mark"]);
        assert!(stops::needs_you(&w.st, id));
    }

    let shown = crate::state::Position {
        ticker: "KXFED".into(),
        yes: 4.0,
        exposure_cents: 0.0,
        realized_cents: 0.0,
        fees_cents: 0.0,
    };
    {
        let _u = unreadable(&["this program's own orders"]);
        let e = w
            .door(Site::Demo)
            .sale_room(&shown, chrono::Utc::now())
            .unwrap_err();
        assert!(e.contains("could not be read"), "{e}");
    }

    let w = world();
    stop_with(&w, "yes", 2.0, 62.0, StopSale::Market);
    let mut looks = Looks::new(&w);
    {
        let _u = unreadable(&["a stop's buy"]);
        looks.at(300);
        assert_eq!(w.st.kalshi_stops(&["armed"]).unwrap().len(), 1);
    }
    looks.at(310);
    assert!(w.st.kalshi_stops(&["armed"]).unwrap().is_empty());
}

#[test]
fn needs_you_is_told_whenever_its_mark_is_set_even_when_the_rows_write_fails() {
    let w = world();
    w.fake.hold("KXFED", 4.0);
    stop_with(&w, "yes", 4.0, 62.0, StopSale::Market);
    {
        let mut f = w.fake.state.lock().unwrap();
        f.create_then_500 = true;
        f.fill_at_most = Some(0.0);
        f.reads_lag = true;
    }
    let mut looks = Looks::new(&w);
    looks.at(0);
    looks.at(10);
    looks.at(100);
    let before = w.st.kalshi_stops(&["armed", "firing"]).unwrap();
    let id = before[0].id;
    w.st.kalshi_stop_move(id, "armed", "cancelled", None, "taken away on the screen")
        .unwrap();
    let out = looks.at_with(&before, 140);
    assert!(stops::needs_you(&w.st, id));
    assert!(
        out.tell.iter().any(|l| l.contains(stops::NEEDS_YOU)
            && l.contains("its line on the page could not be written")),
        "{out:?}"
    );
    assert_eq!(w.fake.posts().len(), 1);
}

#[test]
fn a_stop_needing_you_keeps_its_mark_and_its_sales_however_long_it_waits() {
    let w = world();
    w.fake.hold("KXFED", 4.0);
    stop_with(&w, "yes", 4.0, 62.0, StopSale::Market);
    {
        let mut f = w.fake.state.lock().unwrap();
        f.create_then_500 = true;
        f.fill_at_most = Some(0.0);
        f.reads_lag = true;
    }
    let mut looks = Looks::new(&w);
    looks.at(0);
    looks.at(10);
    looks.at(140);
    let id = w.st.kalshi_stops(&["armed"]).unwrap()[0].id;
    assert!(stops::needs_you(&w.st, id));
    let old = chrono::Utc::now() - chrono::Duration::days(31);
    let row = w.st.kalshi_stops(&["armed"]).unwrap().remove(0);
    w.st.kalshi_stop_move_at(id, "armed", "armed", None, &row.detail, old)
        .unwrap();
    stops::forget_old_sales(&w.st, chrono::Utc::now());
    assert!(stops::needs_you(&w.st, id));
    assert!(
        w.st.mark(&format!("kalshi_stop_tries.{id}"))
            .unwrap()
            .is_some()
    );
    w.fake.state.lock().unwrap().reads_lag = false;
    looks.at(2_700_000);
    assert_eq!(w.fake.posts().len(), 1);
}

#[test]
fn a_try_inside_two_minutes_goes_at_once_after_a_restart_too_past_them_on_two_new_readings() {
    for (restart, secs) in [(false, 40), (true, 40), (false, 200), (true, 200)] {
        let w = world();
        w.fake.hold("KXFED", 3.0);
        stop_with(&w, "yes", 3.0, 62.0, StopSale::Market);
        w.fake.state.lock().unwrap().fill_at_most = Some(0.0);
        let mut looks = Looks::new(&w);
        looks.at(0);
        looks.at(10);
        assert_eq!(w.fake.posts().len(), 1);
        w.fake.state.lock().unwrap().fill_at_most = None;
        w.fake.market("KXFED", 70.0, 72.0);
        if restart {
            looks.readings = Default::default();
        }
        let out = looks.at(secs);
        if secs < stops::FIRING_FOR_SECS {
            assert_eq!(w.fake.posts().len(), 2, "restart {restart}: {out:?}");
            assert_eq!(w.st.kalshi_stops(&["fired"]).unwrap().len(), 1, "{out:?}");
            continue;
        }
        assert_eq!(w.fake.posts().len(), 1, "restart {restart}: {out:?}");
        w.fake.market("KXFED", 61.0, 63.0);
        let out = looks.at(210);
        assert_eq!(w.fake.posts().len(), 1, "restart {restart}: {out:?}");
        let out = looks.at(220);
        assert_eq!(w.fake.posts().len(), 2, "restart {restart}: {out:?}");
        assert_eq!(w.st.kalshi_stops(&["fired"]).unwrap().len(), 1, "{out:?}");
    }
}

fn live_stop(w: &World, ticker: &str, count: f64) {
    w.st.kalshi_add_stop(&KalshiStop {
        id: 0,
        site: "live".into(),
        account: "key:test".into(),
        product: "prediction".into(),
        ticker: ticker.into(),
        side: "yes".into(),
        count,
        stop_cents: 62.0,
        slippage_cents: StopSale::Market.kept(),
        from_order: String::new(),
        status: String::new(),
        order_coid: None,
        detail: String::new(),
        created_at: String::new(),
        updated_at: String::new(),
    })
    .unwrap();
}

#[test]
fn a_live_stop_still_protects_with_live_trading_off_is_named_and_disarm_all_takes_them_away() {
    let w = world();
    w.fake.hold("KXFED", 2.0);
    live_stop(&w, "KXFED", 2.0);
    assert!(!w.st.kalshi_live_on("key:test").unwrap());
    assert_eq!(
        stops::live_armed_off(&w.st),
        vec!["KXFED YES 2 at 62¢, at market".to_string()]
    );
    let d = w.door(Site::Live);
    let mut readings = stops::Readings::default();
    let t0 = chrono::Utc::now();
    for k in 0..2 {
        let all = w.st.kalshi_stops(&["armed"]).unwrap();
        let mut out = stops::Looked::default();
        stops::look_with(
            &d,
            &w.st,
            &all,
            &mut readings,
            t0 + chrono::Duration::seconds(10 * k),
            &mut out,
        );
    }
    assert_eq!(w.fake.posts().len(), 1);
    assert_eq!(w.fake.posts()[0]["reduce_only"], true);
    assert_eq!(w.st.kalshi_stops(&["fired"]).unwrap().len(), 1);

    let w = world();
    live_stop(&w, "KXFED", 2.0);
    live_stop(&w, "KXCPI", 1.0);
    stop_with(&w, "yes", 1.0, 62.0, StopSale::Market);
    assert_eq!(stops::live_armed_off(&w.st).len(), 2);
    w.st.set_kalshi_live("key:test", true, "test").unwrap();
    assert!(stops::live_armed_off(&w.st).is_empty());
    w.st.kalshi_live_off_all("test").unwrap();
    let list = stops::live_to_disarm(&w.st).unwrap();
    assert_eq!(list.len(), 2);
    w.st.kalshi_stop_move(
        list[1].0,
        "armed",
        "firing",
        Some("c-1"),
        "the bid reached the stop",
    )
    .unwrap();
    live_stop(&w, "KXNEW", 1.0);
    let ids: Vec<i64> = list.iter().map(|x| x.0).collect();
    let d = stops::disarm_live(&w.st, &ids, "the screen").unwrap();
    assert_eq!(d.taken, vec!["KXFED YES 2 at 62¢, at market".to_string()]);
    assert_eq!(
        d.left,
        vec!["KXCPI YES 1 at 62¢, at market (at its sale this moment)".to_string()]
    );
    let armed = w.st.kalshi_stops(&["armed"]).unwrap();
    assert_eq!(armed.len(), 2);
    assert!(armed.iter().any(|s| s.site == "demo"));
    assert!(armed.iter().any(|s| s.ticker == "KXNEW"));
    let rows =
        w.st.query_json(
            "SELECT before, after FROM changes WHERE what = 'Kalshi stop (Live)' ORDER BY id",
            &[],
        )
        .unwrap();
    let after: Vec<&str> = rows
        .iter()
        .filter_map(|r| r["after"].as_str())
        .filter(|a| a.contains("Disarm all"))
        .collect();
    assert_eq!(
        after,
        vec![
            "taken away (Disarm all)",
            "left by Disarm all: at its sale this moment"
        ],
        "{rows:?}"
    );
}

#[test]
fn a_stop_needing_you_ends_when_nothing_is_held_any_more() {
    let w = world();
    w.fake.hold("KXFED", 4.0);
    stop_with(&w, "yes", 4.0, 62.0, StopSale::Market);
    {
        let mut f = w.fake.state.lock().unwrap();
        f.refuse_503 = true;
        f.reads_lag = true;
    }
    let mut looks = Looks::new(&w);
    looks.at(0);
    looks.at(10);
    looks.at(140);
    let id = w.st.kalshi_stops(&["armed"]).unwrap()[0].id;
    assert!(stops::needs_you(&w.st, id));
    w.fake.hold("KXFED", 0.0);
    let out = looks.at(200);
    assert!(w.st.kalshi_stops(&["armed"]).unwrap().is_empty(), "{out:?}");
    assert!(
        out.tell
            .iter()
            .any(|l| l.contains("ended, nothing held now") && l.contains("not known")),
        "{out:?}"
    );
    assert_eq!(w.fake.posts().len(), 1);
}

#[test]
fn a_failed_stops_later_reads_read_back_every_sale_it_made_not_only_its_last() {
    let w = world();
    let d = w.door(Site::Demo);
    w.fake.hold("KXFED", 10.0);
    stop_with(&w, "yes", 8.0, 62.0, StopSale::Market);
    let id = w.st.kalshi_stops(&[]).unwrap()[0].id;
    w.fake.state.lock().unwrap().reads_lag = true;
    let mut coids = vec![];
    for _ in 0..2 {
        w.fake.state.lock().unwrap().create_then_500 = true;
        let pos = d
            .client()
            .open_positions()
            .unwrap()
            .into_iter()
            .find(|p| p.ticker == "KXFED")
            .unwrap();
        let c = stops::sale_order(&pos, 4.0, StopSale::Market).unwrap();
        let coid = new_coid(Site::Demo);
        d.place(&c, &coid, "stop");
        coids.push(coid);
    }
    w.st.set_mark(
        &format!("kalshi_stop_tries.{id}"),
        Some(&serde_json::to_string(&coids).unwrap()),
    )
    .unwrap();
    w.st.kalshi_stop_move_at(
        id,
        "armed",
        "failed",
        Some(&coids[1]),
        "failed; its sale's answer was not clear 5 times in a row",
        chrono::Utc::now(),
    )
    .unwrap();
    w.fake.state.lock().unwrap().reads_lag = false;
    let later = stops::prices_later(&d, &w.st, chrono::Utc::now(), 600);
    assert!(
        later.iter().any(|l| l.contains("it did sell: sold 8")),
        "{later:?}"
    );
    assert!(
        stops::sold_kept(&w.st, id)
            .unwrap_or_default()
            .starts_with("sold 8")
    );
    assert_eq!(w.st.kalshi_stops(&["fired"]).unwrap().len(), 1, "{later:?}");
}

#[test]
fn a_stop_whose_sales_answer_is_not_clear_time_after_time_goes_on_once_each_is_read_back() {
    let w = world();
    let d = w.door(Site::Demo);
    w.fake.hold("KXFED", 3.0);
    stop_with(&w, "yes", 3.0, 62.0, StopSale::Market);
    w.fake.state.lock().unwrap().fill_at_most = Some(0.0);
    let mut looks = Looks::new(&w);
    looks.at(0);
    for n in 1..=8 {
        w.fake.state.lock().unwrap().create_then_500 = true;
        let out = looks.at(9 + n);
        assert_eq!(w.fake.posts().len(), n as usize, "{out:?}");
        assert_eq!(out.tell.is_empty(), n > 1, "{out:?}");
        assert!(
            line_of(&w).starts_with(&format!("answer not clear (try {n}); ")),
            "{}",
            line_of(&w)
        );
    }
    w.fake.state.lock().unwrap().fill_at_most = None;
    looks.at(18);
    assert_eq!(w.fake.posts().len(), 9);
    assert_eq!(w.st.kalshi_stops(&["fired"]).unwrap().len(), 1);
    assert!(d.client().open_positions().unwrap().is_empty());
}

#[test]
fn a_clear_try_and_an_unclear_one_share_one_count() {
    let w = world();
    w.fake.hold("KXFED", 3.0);
    stop_with(&w, "yes", 3.0, 62.0, StopSale::Market);
    w.fake.state.lock().unwrap().fill_at_most = Some(0.0);
    let mut looks = Looks::new(&w);
    looks.at(0);
    looks.at(10);
    assert!(line_of(&w).starts_with("trying to sell (1 try): "));
    w.fake.state.lock().unwrap().create_then_500 = true;
    looks.at(11);
    assert!(line_of(&w).starts_with("answer not clear (try 2); "));
    looks.at(12);
    assert_eq!(w.fake.posts().len(), 3);
    assert!(line_of(&w).starts_with("trying to sell (3 tries): "));
}

#[test]
fn an_unclear_sale_read_back_with_no_count_of_what_filled_is_said_once_and_never_as_sold() {
    let w = world();
    let d = w.door(Site::Demo);
    send(&d, &buy_with_stop(Side::Yes, 2, 63, 40)).unwrap();
    w.fake.market("KXFED", 38.0, 40.0);
    {
        let mut f = w.fake.state.lock().unwrap();
        f.create_then_500 = true;
        f.reads_lag = true;
    }
    let mut looks = Looks::new(&w);
    looks.at(0);
    looks.at(10);
    {
        let mut f = w.fake.state.lock().unwrap();
        f.reads_lag = false;
        f.no_fill_count = true;
    }
    looks.at(40);
    assert_eq!(w.fake.posts().len(), 2);
    let out = looks.at(200);
    assert_eq!(w.fake.posts().len(), 2, "{out:?}");
    assert!(
        out.tell.iter().any(|l| l.ends_with(
            "ended, nothing held now; its last sale's answer was not clear when it was sent, and what it sold is not known; nothing watches that market"
        )),
        "{out:?}"
    );
    assert!(sold_rows(&w).is_empty());
    assert!(looks.at(300).tell.is_empty());

    let w = world();
    let d = w.door(Site::Demo);
    send(&d, &buy_with_stop(Side::Yes, 2, 63, 40)).unwrap();
    w.fake.market("KXFED", 38.0, 40.0);
    {
        let mut f = w.fake.state.lock().unwrap();
        f.create_then_500 = true;
        f.reads_lag = true;
    }
    look_door(&d, &w.st);
    let row = w.st.kalshi_stops(&["armed"]).unwrap().remove(0);
    w.st.kalshi_stop_move_at(
        row.id,
        "armed",
        "failed",
        None,
        "failed; its sale's answer was not clear 5 times in a row",
        chrono::Utc::now(),
    )
    .unwrap();
    let now = chrono::Utc::now();
    assert_eq!(stops::prices_waiting(&w.st, now, 600).len(), 1);
    {
        let mut f = w.fake.state.lock().unwrap();
        f.reads_lag = false;
        f.no_fill_count = true;
    }
    let later = stops::prices_later(&d, &w.st, now, 600);
    assert_eq!(later.len(), 1, "{later:?}");
    assert!(
        later[0].contains("its sale's answer was not clear when it was sent; read back, Kalshi says it is executed but not what filled, so whether it sold is not known"),
        "{later:?}"
    );
    assert!(!later[0].contains("it did sell"), "{later:?}");
    assert!(sold_rows(&w).is_empty());
    assert!(stops::prices_later(&d, &w.st, now, 600).is_empty());
    assert!(stops::prices_waiting(&w.st, now, 600).is_empty());
    assert_eq!(w.fake.posts().len(), 2);
}

#[test]
fn an_unclear_sale_read_back_as_sold_in_full_is_fired_with_its_price_line() {
    let w = world();
    let d = w.door(Site::Demo);
    send(&d, &buy_with_stop(Side::Yes, 2, 63, 40)).unwrap();
    w.fake.market("KXFED", 38.0, 40.0);
    w.fake.state.lock().unwrap().create_then_500 = true;
    let out = look_door(&d, &w.st);
    assert!(
        w.st.kalshi_stops(&["failed"]).unwrap().is_empty(),
        "{out:?}"
    );
    let fired = w.st.kalshi_stops(&["fired"]).unwrap().remove(0);
    assert!(
        fired.detail.starts_with(
            "fired; its answer was not clear when it was sent; read back, 2 of 2 sold"
        ),
        "{out:?}"
    );
    assert!(!fired.detail.contains("did not sell"), "{fired:?}");
    let said = "sold 2 at 38¢: lost $0.50 against its buy at 63¢, before fees";
    assert!(
        out.tell
            .iter()
            .any(|l| l.contains("read back, 2 of 2 sold") && l.ends_with(said)),
        "{out:?}"
    );
    assert_eq!(stops::sold_kept(&w.st, fired.id).as_deref(), Some(said));
    assert_eq!(w.fake.posts().len(), 2);
    let later = stops::prices_later(&d, &w.st, chrono::Utc::now(), 600);
    assert!(
        later.iter().all(|l| !l.contains("the program stopped")),
        "{later:?}"
    );
}

#[test]
fn a_sale_a_restart_cut_off_that_did_sell_is_said_as_not_read_when_sent_not_as_unclear() {
    let w = world();
    let d = w.door(Site::Demo);
    send(&d, &buy_with_stop(Side::Yes, 2, 63, 40)).unwrap();
    w.fake.market("KXFED", 38.0, 40.0);
    {
        let mut f = w.fake.state.lock().unwrap();
        f.create_then_500 = true;
        f.reads_lag = true;
    }
    look_door(&d, &w.st);
    let row = w.st.kalshi_stops(&["armed"]).unwrap().remove(0);
    w.st.kalshi_stop_move_at(
        row.id,
        "armed",
        "failed",
        None,
        "its order was sending (looked at again after a restart)",
        chrono::Utc::now(),
    )
    .unwrap();
    let failed = w.st.kalshi_stops(&["failed"]).unwrap().remove(0);
    let coid = failed.order_coid.clone().unwrap();
    let id = {
        let mut f = w.fake.state.lock().unwrap();
        f.reads_lag = false;
        f.orders.last().unwrap()["order_id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    w.st.kalshi_answer(&coid, "executed", Some(&id), Some(2.0), "x")
        .unwrap();
    let later = stops::prices_later(&d, &w.st, chrono::Utc::now(), 600);
    assert_eq!(later.len(), 1, "{later:?}");
    assert!(
        later[0].contains(
            "its sale was not read when it was sent (the program stopped); it did sell: sold 2 at 38¢"
        ),
        "{later:?}"
    );
    assert!(!later[0].contains("not clear"), "{later:?}");
}

#[test]
fn a_failed_stops_sale_settled_first_by_the_pages_read_is_told_from_the_stops_own_row() {
    for no_count in [false, true] {
        let w = world();
        let d = w.door(Site::Demo);
        send(&d, &buy_with_stop(Side::Yes, 2, 63, 40)).unwrap();
        w.fake.market("KXFED", 38.0, 40.0);
        {
            let mut f = w.fake.state.lock().unwrap();
            f.create_then_500 = true;
            f.reads_lag = true;
        }
        look_door(&d, &w.st);
        let row = w.st.kalshi_stops(&["armed"]).unwrap().remove(0);
        w.st.kalshi_stop_move_at(
            row.id,
            "armed",
            "failed",
            None,
            "failed; its sale's answer was not clear 5 times in a row",
            chrono::Utc::now(),
        )
        .unwrap();
        {
            let mut f = w.fake.state.lock().unwrap();
            f.reads_lag = false;
            f.no_fill_count = no_count;
        }
        d.settle_all();
        let now = chrono::Utc::now();
        let later = stops::prices_later(&d, &w.st, now, 600);
        assert_eq!(later.len(), 1, "{later:?}");
        assert!(
            later[0].contains("its sale's answer was not clear when it was sent; "),
            "{later:?}"
        );
        assert!(!later[0].contains("the program stopped"), "{later:?}");
        if no_count {
            assert!(
                later[0].contains("read back, Kalshi says it is executed but not what filled"),
                "{later:?}"
            );
        } else {
            assert!(later[0].contains("it did sell: sold 2 at 38¢"), "{later:?}");
        }
        assert!(stops::prices_later(&d, &w.st, now, 600).is_empty());
        assert!(stops::prices_waiting(&w.st, now, 600).is_empty());
    }
}

#[test]
fn one_sale_of_three_that_fails_holds_back_none_of_the_others_and_is_said_as_not_known() {
    let w = world();
    let d = w.door(Site::Demo);
    let markets = ["KXFED", "KXTWO", "KXTRI"];
    for m in markets {
        w.fake.market(m, 61.0, 63.0);
        let t = Ticket {
            ticker: m.into(),
            ..buy_with_stop(Side::Yes, 2, 63, 40)
        };
        assert_eq!(send(&d, &t).unwrap().filled, 2.0);
    }
    for m in markets {
        w.fake.market(m, 38.0, 40.0);
    }
    w.fake.state.lock().unwrap().refuse_503 = true;
    let out = look_door(&d, &w.st);
    let sold: Vec<&String> = out.tell.iter().filter(|l| l.contains(": fired:")).collect();
    assert_eq!(sold.len(), 2, "{out:?}");
    assert!(w.st.kalshi_stops(&["failed"]).unwrap().is_empty());
    let again = w.st.kalshi_stops(&["armed"]).unwrap();
    assert_eq!(again.len(), 1, "{out:?}");
    assert!(
        again[0].detail.starts_with(
            "answer not clear (try 1); hit; its sale's answer was not clear when it was sent (whether it sold is not known yet)"
        ),
        "{again:?}"
    );
    assert!(!again[0].detail.contains("did not sell"), "{again:?}");
}

#[test]
fn the_read_of_a_looks_sale_prices_ends_by_its_own_time_and_the_later_read_gives_them() {
    let w = world();
    let d = w.door(Site::Demo);
    let markets = ["KXFED", "KXTWO", "KXTRI"];
    for m in markets {
        w.fake.market(m, 61.0, 63.0);
        let t = Ticket {
            ticker: m.into(),
            ..buy_with_stop(Side::Yes, 2, 63, 40)
        };
        send(&d, &t).unwrap();
    }
    for m in markets {
        w.fake.market(m, 38.0, 40.0);
    }
    w.fake.state.lock().unwrap().fills_delay_ms = 300;
    let out = look_door(&d, &w.st);
    let ended = std::time::Instant::now();
    let last_sale = *w
        .fake
        .arrivals("POST", "/portfolio/events/orders")
        .last()
        .unwrap();
    let reads: Vec<std::time::Instant> = w
        .fake
        .arrivals("GET", "/portfolio/fills")
        .into_iter()
        .filter(|a| *a > last_sale)
        .collect();
    assert!(!reads.is_empty() && reads.len() <= 2, "{reads:?}");
    let took = ended.duration_since(reads[0]);
    assert!(took < std::time::Duration::from_millis(1_500), "{took:?}");
    assert_eq!(w.fake.posts().len(), 6, "{out:?}");
    assert!(
        out.tell.iter().any(|l| l.ends_with("price not read yet")),
        "{out:?}"
    );
    w.fake.state.lock().unwrap().fills_delay_ms = 0;
    let later = stops::prices_later(&d, &w.st, chrono::Utc::now(), 600);
    assert!(!later.is_empty(), "{later:?}");
    assert!(
        later.iter().all(|l| l.contains("sold 2 at 38¢")),
        "{later:?}"
    );
}

#[test]
fn a_stop_hit_and_not_sold_yet_is_no_longer_between_two_readings() {
    let w = world();
    w.fake.hold("KXFED", 3.0);
    let offer = w.fake.resting("KXFED", "ask", 80.0, 3.0);
    w.fake.state.lock().unwrap().cancel_500.push(offer);
    stop_on(&w, 3.0, 62.0, "");
    let mut looks = Looks::new(&w);
    looks.at(0);
    assert!(looks.readings.between(&w.st));
    let out = looks.at(10);
    assert!(
        out.tell[0].contains("trying to sell (nothing sent yet)"),
        "{out:?}"
    );
    assert!(!looks.readings.between(&w.st));
    w.fake.state.lock().unwrap().cancel_500.clear();
    looks.at(20);
    assert_eq!(w.fake.posts().len(), 1);
}

#[test]
fn what_is_kept_of_a_stops_sales_is_forgotten_thirty_days_after_the_stop_last_moved() {
    let w = world();
    let d = w.door(Site::Demo);
    send(&d, &buy_with_stop(Side::Yes, 2, 63, 40)).unwrap();
    w.fake.market("KXFED", 38.0, 40.0);
    look_door(&d, &w.st);
    let stop = w.st.kalshi_stops(&["fired"]).unwrap().remove(0);
    let now = chrono::Utc::now();
    stops::forget_old_sales(&w.st, now + chrono::Duration::days(29));
    assert!(stops::sold_kept(&w.st, stop.id).is_some());
    stops::forget_old_sales(&w.st, now + chrono::Duration::days(31));
    assert_eq!(stops::sold_kept(&w.st, stop.id), None);
    assert_eq!(sold_rows(&w).len(), 1);
}

#[test]
fn a_later_read_that_fails_or_lists_less_never_replaces_a_better_line_nor_tells_again() {
    let w = world();
    let d = w.door(Site::Demo);
    let bought = send(&d, &buy_with_stop(Side::Yes, 2, 63, 40)).unwrap();
    let buys: Vec<serde_json::Value> = {
        let mut f = w.fake.state.lock().unwrap();
        let id = bought.order_id.clone().unwrap();
        let (buys, rest) = f
            .fills
            .drain(..)
            .partition(|x| x["order_id"] == id.as_str());
        f.fills = rest;
        buys
    };
    assert_eq!(buys.len(), 1);
    w.fake.market("KXFED", 38.0, 40.0);
    let half = "sold 2 at 38¢; what it made or lost against its buy is not read yet";
    let out = look_door(&d, &w.st);
    assert!(
        out.tell.iter().any(|l| l.ends_with(&format!("; {half}"))),
        "{out:?}"
    );
    let stop = w.st.kalshi_stops(&["fired"]).unwrap().remove(0);
    let now = chrono::Utc::now();
    let same = |why: &str| {
        assert!(stops::prices_later(&d, &w.st, now, 600).is_empty(), "{why}");
        assert_eq!(
            stops::sold_kept(&w.st, stop.id).as_deref(),
            Some(half),
            "{why}"
        );
        assert_eq!(sold_rows(&w).len(), 1, "{why}");
    };
    w.fake.state.lock().unwrap().fills_500 = true;
    same("the fills could not be read");
    {
        let mut f = w.fake.state.lock().unwrap();
        f.fills_500 = false;
        f.reads_lag = true;
    }
    same("the fills list nothing");
    w.fake.state.lock().unwrap().reads_lag = false;
    same("the fills list what they listed");
    w.fake.state.lock().unwrap().fills.extend(buys);
    let said = "sold 2 at 38¢: lost $0.50 against its buy at 63¢, before fees";
    let later = stops::prices_later(&d, &w.st, now, 600);
    assert_eq!(later.len(), 1, "{later:?}");
    assert!(later[0].ends_with(said), "{later:?}");
    assert!(stops::prices_later(&d, &w.st, now, 600).is_empty());
    assert_eq!(sold_rows(&w).len(), 2);
}

#[test]
fn a_sale_kalshis_fills_do_not_list_yet_says_price_not_read_yet_and_is_read_again() {
    let w = world();
    let d = w.door(Site::Demo);
    send(&d, &buy_with_stop(Side::Yes, 2, 63, 40)).unwrap();
    w.fake.market("KXFED", 38.0, 40.0);
    w.fake.state.lock().unwrap().reads_lag = true;
    let out = look_door(&d, &w.st);
    assert!(
        out.tell
            .iter()
            .any(|l| l.contains(": fired:") && l.ends_with("; sold 2; price not read yet")),
        "{out:?}"
    );
    assert!(!out.tell.iter().any(|l| l.contains("sold 2 at")), "{out:?}");
    let rows = sold_rows(&w);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0]["after"], "sold 2; price not read yet");
    let now = chrono::Utc::now();
    assert_eq!(stops::prices_waiting(&w.st, now, 600).len(), 1);
    let later = now + chrono::Duration::seconds(700);
    assert!(stops::prices_waiting(&w.st, later, 600).is_empty());
    assert_eq!(stops::prices_waiting(&w.st, later, 86_400).len(), 1);
    assert!(stops::prices_later(&d, &w.st, now, 600).is_empty());
    let prices: Vec<serde_json::Value> = {
        let mut f = w.fake.state.lock().unwrap();
        f.reads_lag = false;
        f.fills
            .iter_mut()
            .map(|x| x["yes_price_dollars"].take())
            .collect()
    };
    assert!(stops::prices_later(&d, &w.st, now, 600).is_empty());
    assert_eq!(sold_rows(&w).len(), 1);
    for (x, p) in w.fake.state.lock().unwrap().fills.iter_mut().zip(prices) {
        x["yes_price_dollars"] = p;
    }
    let said = "sold 2 at 38¢: lost $0.50 against its buy at 63¢, before fees";
    assert_eq!(
        stops::prices_later(&d, &w.st, now, 600),
        [format!(
            "Kalshi stop on KXFED YES at 40¢, at market: {said}"
        )]
    );
    assert!(stops::prices_later(&d, &w.st, now, 600).is_empty());
    assert!(stops::prices_waiting(&w.st, now, 86_400).is_empty());
    let rows = sold_rows(&w);
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert_eq!(rows[1]["after"], said);
}

#[test]
fn a_stop_that_sells_over_two_tries_tells_every_price() {
    let w = world();
    let d = w.door(Site::Demo);
    send(&d, &buy_with_stop(Side::Yes, 2, 63, 40)).unwrap();
    w.fake.market("KXFED", 38.0, 40.0);
    w.fake.state.lock().unwrap().fill_at_most = Some(1.0);
    let mut looks = Looks::new(&w);
    looks.at(0);
    let out = looks.at(10);
    assert!(
        out.tell.iter().any(
            |l| l.contains("trying to sell (1 try): 1 of 2 sold so far; ")
                && l.ends_with("; 1 YES still held by this program's count")
        ),
        "{out:?}"
    );
    w.fake.market("KXFED", 35.0, 37.0);
    w.fake.state.lock().unwrap().fill_at_most = None;
    let out = looks.at(40);
    assert!(
        out.tell.iter().any(|l| l.contains(": fired after 2 tries:")
            && l.ends_with(
                "; sold 2: 1 at 38¢, 1 at 35¢: lost $0.53 against its buy at 63¢, before fees"
            )),
        "{out:?}"
    );
    assert!(d.client().open_positions().unwrap().is_empty());
}

#[test]
fn on_live_the_line_for_a_stops_own_order_names_the_stop_and_its_kind() {
    for (sale, kind) in [
        (StopSale::Market, "at market"),
        (StopSale::NoLower(56), "no lower than 56¢"),
    ] {
        let w = world();
        let d = w.door(Site::Live);
        w.fake.hold("KXFED", 3.0);
        stop_with(&w, "yes", 3.0, 62.0, sale);
        let out = look_door(&d, &w.st);
        assert_eq!(w.fake.posts().len(), 1, "{out:?}");
        assert!(
            out.tell.iter().any(
                |l| l.starts_with("Kalshi LIVE order (stop): SELL 3 YES KXFED")
                    && l.ends_with(&format!("; its stop: 62¢, {kind}"))
            ),
            "{out:?}"
        );
        assert!(
            out.tell.iter().all(|l| l.contains(&format!("62¢, {kind}"))),
            "{out:?}"
        );
    }
}

#[test]
fn a_stop_of_either_kind_taken_away_never_sells() {
    for sale in [StopSale::Market, StopSale::NoLower(56)] {
        let w = world();
        w.fake.hold("KXFED", 3.0);
        stop_with(&w, "yes", 3.0, 62.0, sale);
        let id = w.st.kalshi_stops(&["armed"]).unwrap()[0].id;
        w.fake.market("KXFED", 58.0, 60.0);
        let mut looks = Looks::new(&w);
        looks.at(0);
        assert!(
            w.st.kalshi_stop_move(id, "armed", "cancelled", None, "taken away on the screen")
                .unwrap()
        );
        for secs in [10, 20, 60] {
            let out = looks.at(secs);
            assert!(out.tell.is_empty() && out.trouble.is_empty(), "{out:?}");
        }
        assert!(w.fake.posts().is_empty());
        assert_eq!(w.fake.state.lock().unwrap().positions["KXFED"], 3.0);
    }
}

#[test]
fn the_line_of_a_slow_try_carries_the_time_it_ended() {
    let w = world();
    w.fake.hold("KXFED", 3.0);
    stop_with(&w, "yes", 3.0, 62.0, StopSale::NoLower(56));
    w.fake.state.lock().unwrap().fill_at_most = Some(0.0);
    let mut looks = Looks::new(&w);
    looks.at(0);
    w.fake.state.lock().unwrap().delay_ms = 300;
    let out = looks.at(10);
    w.fake.state.lock().unwrap().delay_ms = 0;
    assert_eq!(w.fake.posts().len(), 1, "{out:?}");
    let row = w.st.kalshi_stops(&["armed"]).unwrap().remove(0);
    let tried = chrono::DateTime::parse_from_rfc3339(&row.updated_at).unwrap();
    let since = tried.with_timezone(&chrono::Utc) - looks.t0;
    let took = (since.num_milliseconds() + 500) / 1000 - 10;
    assert!(took >= 1, "{took}");
}

#[test]
fn a_stop_keeps_the_kind_and_the_price_picked_on_its_ticket() {
    let w = world();
    let d = w.door(Site::Demo);
    let t = Ticket {
        stop_cents: Some(30),
        stop_kind: Some(StopKind::Price),
        stop_floor_cents: Some(28),
        ..buy(2, 40)
    };
    let (_, p) = limits::check(
        &t,
        &d.fresh("KXFED", day(), "2026-01-01")
            .unwrap()
            .room(Site::Demo),
    )
    .unwrap();
    assert!(
        p.words
            .ends_with("; stop 30¢, no lower than 28¢ (may not sell in a fast fall)"),
        "{}",
        p.words
    );
    let s = send(&d, &t).unwrap();
    assert!(
        s.words
            .ends_with("; stop 30¢, no lower than 28¢ (may not sell in a fast fall), watched"),
        "{}",
        s.words
    );
    let kept = w.st.kalshi_stops(&["armed"]).unwrap().remove(0);
    assert_eq!(stops::sale_of(&kept), StopSale::NoLower(28));
    assert_eq!(stops::named(&kept), "30¢, no lower than 28¢");
    let changes =
        w.st.query_json(
            r#"SELECT what, "after" FROM changes ORDER BY id DESC LIMIT 1"#,
            &[],
        )
        .unwrap();
    assert_eq!(changes[0]["what"], "Kalshi stop (Demo)");
    assert_eq!(changes[0]["after"], "KXFED YES 2 at 30¢, no lower than 28¢");

    let market = Ticket {
        stop_kind: Some(StopKind::Market),
        stop_floor_cents: None,
        ..t.clone()
    };
    let (_, p) = limits::check(
        &market,
        &d.fresh("KXFED", day(), "2026-01-01")
            .unwrap()
            .room(Site::Demo),
    )
    .unwrap();
    assert!(p.words.ends_with("; stop 30¢, at market"), "{}", p.words);
    let s = send(&d, &market).unwrap();
    assert!(
        s.words.ends_with("; stop 30¢, at market, watched"),
        "{}",
        s.words
    );
    let kept = w.st.kalshi_stops(&["armed"]).unwrap().remove(1);
    assert_eq!(stops::sale_of(&kept), StopSale::Market);
    assert_eq!(stops::named(&kept), "30¢, at market");

    let bad = |kind, floor| {
        Ticket {
            stop_kind: kind,
            stop_floor_cents: floor,
            ..t.clone()
        }
        .problem()
        .unwrap_or_default()
    };
    assert!(bad(None, None).starts_with("stop: pick"));
    assert!(bad(Some(StopKind::Price), None).starts_with("sell no lower than"));
    assert!(bad(Some(StopKind::Price), Some(0)).starts_with("sell no lower than"));
    assert!(bad(Some(StopKind::Price), Some(31)).starts_with("sell no lower than"));
    assert_eq!(bad(Some(StopKind::Price), Some(30)), "");
    assert!(bad(Some(StopKind::Market), Some(28)).starts_with("a stop at market"));
    let no_stop = Ticket {
        stop_cents: None,
        ..t
    };
    assert!(no_stop.problem().unwrap().starts_with("type the stop"));
}

fn sources() -> Vec<(&'static str, String)> {
    let cut = |s: &str| {
        s.split("#[cfg(test)]\nmod tests")
            .next()
            .unwrap()
            .to_string()
    };
    vec![
        ("lib.rs", cut(include_str!("lib.rs"))),
        ("door.rs", cut(include_str!("door.rs"))),
        ("limits.rs", cut(include_str!("limits.rs"))),
        ("market.rs", cut(include_str!("market.rs"))),
        ("state.rs", cut(include_str!("state.rs"))),
        ("stops.rs", cut(include_str!("stops.rs"))),
        ("feed.rs", cut(include_str!("feed.rs"))),
        ("demo_check.rs", cut(include_str!("demo_check.rs"))),
        ("perps.rs", cut(include_str!("perps.rs"))),
        ("chart.rs", cut(include_str!("chart.rs"))),
        ("names.rs", cut(include_str!("names.rs"))),
    ]
}

#[test]
fn only_the_door_sends_anything_but_a_get() {
    let src = sources();
    let all: String = src.iter().map(|s| s.1.as_str()).collect();
    assert_eq!(all.matches(".request(").count(), 1);
    assert_eq!(all.matches("fn send(").count(), 1);
    assert!(!all.contains("pub fn send(") && !all.contains("pub(crate) fn send("));
    assert!(!all.contains("pub enum Method"));
    for (name, code) in &src {
        let sends = code.matches(".send(").count();
        let want = match *name {
            "lib.rs" => 1,
            "door.rs" => 1,
            "perps.rs" => code.matches("self.send(Method::Get, path, None)").count(),
            "feed.rs" => code
                .matches("ws.send(Message::Text(cmd.to_string()))")
                .count(),
            _ => 0,
        };
        assert_eq!(sends, want, "{name}");
        for m in ["Method::Post", "Method::Delete"] {
            let n = code.matches(m).count();
            match *name {
                "lib.rs" => assert_eq!(n, 1, "{name} {m}"),
                "door.rs" => {
                    let as_write = code.matches(&format!(", {m},")).count();
                    assert!(n >= 1 && n == as_write, "{name} {m}");
                }
                _ => assert_eq!(n, 0, "{name} {m}"),
            }
        }
    }
    let feed = &src.iter().find(|s| s.0 == "feed.rs").unwrap().1;
    assert_eq!(feed.matches("\"cmd\": \"subscribe\"").count(), 5);
    let cmds = feed.matches("\"cmd\": ").count();
    let listen = [
        "\"subscribe\"",
        "\"unsubscribe\"",
        "\"update_subscription\"",
    ]
    .iter()
    .map(|c| feed.matches(&format!("\"cmd\": {c}")).count())
    .sum::<usize>();
    assert_eq!(cmds, listen, "the feed only listens");
    assert_eq!(
        feed.matches("\"update_subscription\"").count(),
        feed.matches("\"action\": \"get_snapshot\"").count()
    );
    assert!(!feed.contains("Method::"));
    let lib = &src[0].1;
    assert!(lib.contains("self.send(Method::Get, path, None)"));
    let door = &src[1].1;
    let write_at = door.find("    fn write(").unwrap();
    let body = &door[write_at..];
    let end = body.find("\n    }\n").unwrap();
    assert!(body[..end].contains("self.client.send(method, path, body)"));
    assert_eq!(door.matches("self.client.send(").count(), 1);
    assert_eq!(door.matches("self.write(").count(), 3);
}

#[test]
fn no_other_crate_can_build_a_kalshi_request() {
    let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut seen = 0;
    let mut stack = vec![crates.clone()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                if !p.ends_with("target") {
                    stack.push(p);
                }
                continue;
            }
            if p.extension().is_none_or(|x| x != "rs") || p.starts_with(crates.join("kalshi")) {
                continue;
            }
            let text = std::fs::read_to_string(&p).unwrap();
            seen += 1;
            for bad in [
                "trade-api",
                "KALSHI-ACCESS",
                "elections.kalshi",
                "kalshi.co/",
            ] {
                assert!(!text.contains(bad), "{} names {bad}", p.display());
            }
        }
    }
    assert!(seen > 50);
}

#[test]
fn every_path_sent_is_on_a_fixed_list() {
    const READS: &[&str] = &[
        "/portfolio/balance",
        "/portfolio/positions",
        "/portfolio/orders",
        "/portfolio/orders/{}",
        "/portfolio/fills",
        "/portfolio/settlements",
        "/portfolio/deposits",
        "/portfolio/withdrawals",
        "/portfolio/intra_exchange_instance_transfers",
        "/portfolio/intra_exchange_instance_transfers/{}",
        "/markets",
        "/markets/{}",
        "/events/{}",
        "/events",
        "/series",
        "/series/{}",
        "/search/tags_by_categories",
        "/markets/{}/orderbook",
        "/markets/candlesticks",
        "/margin/markets",
        "/margin/markets/{}",
        "/margin/markets/{}/candlesticks",
        "/margin/balance",
        "/margin/positions",
        "/margin/risk",
        "/margin/funding_rates/estimate",
        "/margin/funding_rates/historical",
        "/margin/markets/{}/orderbook",
        "/margin/trades",
        "/markets/trades",
        "/exchange/status",
        "/trade-api/ws/v2/margin",
        "/margin/",
        "/trade-api/ws/v2",
        "/trade-api/v2",
    ];
    const WRITES: &[&str] = &[
        "/portfolio/events/orders",
        "/portfolio/events/orders/{}",
        "/portfolio/intra_exchange_instance_transfer",
    ];
    let mut seen = vec![];
    for (name, code) in sources() {
        let mut rest = code.as_str();
        while let Some(at) = rest.find("\"/") {
            let tail = &rest[at + 1..];
            let end = tail.find('"').unwrap();
            let lit = &tail[..end];
            rest = &tail[end..];
            let path = lit.split('?').next().unwrap();
            if !path[1..].starts_with(|c: char| c.is_ascii_lowercase()) {
                continue;
            }
            let mut norm = String::new();
            let mut inside = false;
            for ch in path.chars() {
                match ch {
                    '{' => {
                        inside = true;
                        norm.push_str("{}");
                    }
                    '}' => inside = false,
                    _ if !inside => norm.push(ch),
                    _ => {}
                }
            }
            let norm = norm.replace("{}{}", "{}");
            assert!(
                READS.contains(&norm.as_str()) || WRITES.contains(&norm.as_str()),
                "{name}: {lit}"
            );
            if WRITES.contains(&norm.as_str()) {
                assert_eq!(name, "door.rs", "{lit}");
            }
            seen.push(norm);
        }
    }
    for w in WRITES {
        assert!(seen.iter().any(|s| s == w), "{w}");
    }
}

#[test]
fn a_resting_buy_cancelled_at_kalshi_ends_its_stop_and_its_row() {
    let w = world();
    let d = w.door(Site::Demo);
    let t = Ticket {
        stop_cents: Some(30),
        stop_kind: Some(StopKind::Market),
        ..buy(2, 40)
    };
    let s = send(&d, &t).unwrap();
    assert_eq!(s.status, "resting");
    let id = s.order_id.clone().unwrap();
    {
        let mut f = w.fake.state.lock().unwrap();
        let o = f
            .orders
            .iter_mut()
            .find(|o| o["order_id"] == id.as_str())
            .unwrap();
        o["status"] = json!("canceled");
    }
    let out = look_door(&d, &w.st);
    assert_eq!(w.st.kalshi_stops(&["armed"]).unwrap().len(), 1, "{out:?}");
    let out = look_later(&d, &w.st, 130);
    assert_eq!(
        w.st.kalshi_order(&s.client_order_id)
            .unwrap()
            .unwrap()
            .status,
        "canceled"
    );
    assert!(w.st.kalshi_stops(&["armed"]).unwrap().is_empty(), "{out:?}");
    let ended = w.st.kalshi_stops(&["cancelled"]).unwrap();
    assert_eq!(ended.len(), 1);
    assert_eq!(ended[0].detail, stops::NOTHING_HELD);
    assert_eq!(
        out.tell,
        [
            "Kalshi stop on KXFED YES at 30¢, at market: ended, nothing held now (sold elsewhere, or its buy did not fill); nothing watches that market"
        ]
    );
    assert!(look_later(&d, &w.st, 200).tell.is_empty());
}

#[test]
fn a_fired_stop_cancels_the_offers_to_sell_first() {
    let w = world();
    let d = w.door(Site::Demo);
    w.fake.hold("KXFED", 3.0);
    let offer = w.fake.resting("KXFED", "ask", 80.0, 3.0);
    w.st.kalshi_add_stop(&KalshiStop {
        id: 0,
        site: "demo".into(),
        account: "key:test".into(),
        product: "prediction".into(),
        ticker: "KXFED".into(),
        side: "yes".into(),
        count: 3.0,
        stop_cents: 62.0,
        slippage_cents: 0.0,
        from_order: String::new(),
        status: String::new(),
        order_coid: None,
        detail: String::new(),
        created_at: String::new(),
        updated_at: String::new(),
    })
    .unwrap();
    let out = look_door(&d, &w.st);
    assert!(
        d.client()
            .resting()
            .unwrap()
            .iter()
            .all(|o| o.order_id != offer),
        "{out:?}"
    );
    assert_eq!(w.fake.posts().len(), 1);
    assert!(d.client().open_positions().unwrap().is_empty());
}

#[test]
fn a_write_kalshis_reads_do_not_show_is_read_again_and_said_as_not_seen_yet() {
    use crate::door::expects;
    let w = world();
    let d = w.door(Site::Demo);
    w.fake.lag(3);
    let s = send(&d, &buy(1, 50)).unwrap();
    assert_eq!(s.status, "resting");
    assert!(
        d.not_seen(&expects(std::slice::from_ref(&s), &[]))
            .is_empty()
    );
    let o = d.client().resting().unwrap().remove(0);
    w.fake.caught_up();
    w.fake.lag(3);
    let x = d.cancel(&o, "cancel");
    assert!(x.ok, "{}", x.words);
    assert!(
        d.not_seen(&expects(std::slice::from_ref(&x), &[]))
            .is_empty()
    );
    w.fake.caught_up();
    w.fake.lag(u32::MAX);
    let s = send(&d, &buy(1, 50)).unwrap();
    let unseen = d.not_seen(&expects(std::slice::from_ref(&s), &[]));
    assert_eq!(unseen.len(), 1, "{unseen:?}");
    assert!(unseen[0].contains("not among Kalshi's resting orders"));
    w.fake.caught_up();
    let before = d.client().open_positions().unwrap();
    w.fake.lag(u32::MAX);
    let s = send(
        &d,
        &Ticket {
            slippage_cents: Some(0),
            ..buy(2, 63)
        },
    )
    .unwrap();
    assert_eq!(s.filled, 2.0);
    let unseen = d.not_seen(&expects(std::slice::from_ref(&s), &before));
    assert!(
        unseen
            .iter()
            .any(|u| u.contains("positions show 0, not the 2")),
        "{unseen:?}"
    );
}

#[test]
fn a_cancel_answered_404_is_read_back_and_never_taken_as_gone() {
    let w = world();
    let d = w.door(Site::Demo);
    w.fake.hold("KXFED", 3.0);
    let offer = w.fake.resting("KXFED", "ask", 80.0, 3.0);
    w.fake.state.lock().unwrap().cancel_404.push(offer.clone());
    let o = d.client().resting().unwrap().remove(0);
    let x = d.cancel(&o, "cancel");
    assert!(!x.ok && x.status == "unknown", "{x:?}");
    assert!(
        x.words.contains("still resting") && x.words.contains("not taken as gone"),
        "{}",
        x.words
    );
    let out = sell_all(&d, 2);
    assert!(out.iter().any(|s| s.words.contains("not sold")), "{out:?}");
    assert!(w.fake.posts().is_empty());
    let ghost = crate::state::Resting {
        order_id: "ord-never".into(),
        ..o.clone()
    };
    let x = d.cancel(&ghost, "cancel");
    assert!(!x.ok && x.words.contains(crate::NOT_SEEN), "{}", x.words);
    {
        let mut f = w.fake.state.lock().unwrap();
        f.cancel_404.clear();
        let o = f
            .orders
            .iter_mut()
            .find(|o| o["order_id"] == offer.as_str())
            .unwrap();
        o["status"] = json!("executed");
    }
    let x = d.cancel(&o, "cancel");
    assert!(x.ok && x.status == "gone", "{x:?}");
}

#[test]
fn an_unknown_ends_only_on_two_reads_a_minute_apart_more_than_ten_minutes_on() {
    let w = world();
    let d = w.door(Site::Demo);
    let in_secs = |n: i64| chrono::Utc::now() + chrono::Duration::seconds(n);
    let settle = |coid: &str, n: i64| d.settle_at(coid, in_secs(n)).unwrap();
    w.fake.lag(u32::MAX);
    w.fake.state.lock().unwrap().create_then_500 = true;
    let s = send(&d, &buy(2, 50)).unwrap();
    assert_eq!(s.status, "unknown", "{}", s.words);
    assert!(s.words.contains(crate::NOT_SEEN), "{}", s.words);
    assert_eq!(settle(&s.client_order_id, 300).0, "unknown");
    assert!(d.unclear_cents() > 0);
    let (st, words) = settle(&s.client_order_id, 601);
    assert_eq!(st, "unknown", "{words}");
    assert!(words.contains("one more read"), "{words}");
    w.fake.state.lock().unwrap().lists_500 = true;
    assert!(d.settle_at(&s.client_order_id, in_secs(700)).is_err());
    w.fake.state.lock().unwrap().lists_500 = false;
    w.fake.caught_up();
    assert_eq!(settle(&s.client_order_id, 720).0, "resting");
    assert_eq!(w.fake.posts().len(), 1);

    w.fake.state.lock().unwrap().refuse_503 = true;
    let s = send(&d, &buy(1, 50)).unwrap();
    assert_eq!(s.status, "unknown");
    for n in [500, 601, 640] {
        assert_eq!(settle(&s.client_order_id, n).0, "unknown", "{n}");
    }
    let (st, words) = settle(&s.client_order_id, 662);
    assert_eq!(st, "not_placed", "{words}");
    assert!(
        words.starts_with("ten minutes on, not among Kalshi's orders on KXFED on two reads"),
        "{words}"
    );
    let row = w.st.kalshi_order(&s.client_order_id).unwrap().unwrap();
    assert!(
        crate::door::ended_line(&row)
            .unwrap()
            .contains("ten minutes on")
    );

    w.fake.lag(u32::MAX);
    w.fake.state.lock().unwrap().create_then_500 = true;
    let s = send(&d, &buy(1, 45)).unwrap();
    assert_eq!(settle(&s.client_order_id, 601).0, "unknown");
    assert_eq!(settle(&s.client_order_id, 662).0, "not_placed");
    w.fake.caught_up();
    let listed = d.client().resting().unwrap();
    let it: Vec<_> = listed
        .iter()
        .filter(|o| o.client_order_id == s.client_order_id)
        .collect();
    assert_eq!(it.len(), 1);
    assert!(limits::at_risk(&[], &listed, 0) >= 45);
    let out = d.cancel_all("cancel_all").unwrap();
    assert!(out.iter().all(|x| x.ok), "{out:?}");
    assert!(d.client().resting().unwrap().is_empty());

    let offer = w.fake.resting("KXFED", "bid", 20.0, 1.0);
    w.fake.state.lock().unwrap().cancel_500.push(offer.clone());
    let o = d.client().resting().unwrap().remove(0);
    let x = d.cancel(&o, "cancel");
    assert_eq!(x.status, "unknown", "{}", x.words);
    assert_eq!(settle(&x.client_order_id, 601).0, "unknown");
    let (st, words) = settle(&x.client_order_id, 662);
    assert_eq!(st, "rejected", "{words}");
    assert!(words.contains("the cancel did not take"), "{words}");
}

#[test]
fn an_unknown_ended_unseen_is_told_on_telegram_on_live_only() {
    let w = world();
    w.st.set_kalshi_live("key:test", true, "t").unwrap();
    let in_secs = |n: i64| chrono::Utc::now() + chrono::Duration::seconds(n);
    for site in [Site::Demo, Site::Live] {
        let d = w.door(site);
        w.fake.state.lock().unwrap().refuse_503 = true;
        let s = send(&d, &buy(1, 50)).unwrap();
        assert_eq!(s.status, "unknown", "{}", s.words);
        let (said, tell) = d.settle_all_at(in_secs(601));
        assert_eq!(said.len(), 1);
        assert!(tell.is_empty(), "{tell:?}");
        let (said, tell) = d.settle_all_at(in_secs(662));
        assert!(said[0].contains("not_placed"), "{said:?}");
        match site {
            Site::Demo => assert!(tell.is_empty(), "{tell:?}"),
            Site::Live => assert_eq!(
                tell,
                [
                    "Kalshi LIVE: place KXFED ended unseen: ten minutes on, not among Kalshi's orders on KXFED on two reads a minute apart: taken as not placed"
                ]
            ),
        }
    }
}

#[test]
fn a_stop_does_not_end_on_positions_that_lag_its_fill() {
    let w = world();
    let d = w.door(Site::Demo);
    w.fake.lag(u32::MAX);
    let t = Ticket {
        stop_cents: Some(55),
        stop_kind: Some(StopKind::Market),
        slippage_cents: Some(1),
        ..buy(4, 63)
    };
    let s = send(&d, &t).unwrap();
    assert_eq!(s.status, "executed", "{}", s.words);
    let out = look_door(&d, &w.st);
    assert_eq!(w.st.kalshi_stops(&["armed"]).unwrap().len(), 1, "{out:?}");
    w.fake.caught_up();
    let t = Ticket {
        ticker: "KXLAG".into(),
        stop_cents: Some(30),
        stop_kind: Some(StopKind::Market),
        ..buy(2, 40)
    };
    w.fake.market("KXLAG", 39.0, 41.0);
    let s = send(&d, &t).unwrap();
    assert_eq!(s.status, "resting");
    {
        let mut f = w.fake.state.lock().unwrap();
        let id = s.order_id.clone().unwrap();
        let o = f
            .orders
            .iter_mut()
            .find(|o| o["order_id"] == id.as_str())
            .unwrap();
        o["status"] = json!("executed");
        o["fill_count_fp"] = json!("2.00");
        o["remaining_count_fp"] = json!("0.00");
    }
    let mut out = stops::Looked::default();
    let all = w.st.kalshi_stops(&["armed", "firing"]).unwrap();
    let at = chrono::Utc::now() + chrono::Duration::seconds(130);
    stops::look_with(&d, &w.st, &all, &mut Default::default(), at, &mut out);
    let armed = w.st.kalshi_stops(&["armed"]).unwrap();
    assert!(armed.iter().any(|x| x.ticker == "KXLAG"), "{out:?}");
    assert_eq!(
        w.st.kalshi_order(&s.client_order_id)
            .unwrap()
            .unwrap()
            .filled,
        2.0
    );
}

#[test]
fn a_resting_buy_kalshis_lists_do_not_show_still_counts_at_risk() {
    let w = world();
    let d = w.door(Site::Demo);
    w.st.set_kalshi_limits(
        "demo",
        "key:test",
        KalshiLimits {
            total_cents: 1_000,
            ..KalshiLimits::default()
        },
        "",
        "",
        "t",
    )
    .unwrap();
    let first = send(&d, &buy(10, 60)).unwrap();
    assert_eq!(first.status, "resting");
    w.fake.state.lock().unwrap().reads_lag = true;
    let e = send(&d, &buy(10, 60)).err().unwrap();
    assert!(e.contains("in total"), "{e}");
    assert_eq!(w.fake.posts().len(), 1);
    {
        let mut f = w.fake.state.lock().unwrap();
        f.reads_lag = false;
        f.positions_lag = true;
        let id = first.order_id.clone().unwrap();
        let o = f
            .orders
            .iter_mut()
            .find(|o| o["order_id"] == id.as_str())
            .unwrap();
        o["status"] = json!("executed");
        o["fill_count_fp"] = json!("10.00");
        o["remaining_count_fp"] = json!("0.00");
    }
    let e = send(&d, &buy(10, 60)).err().unwrap();
    assert!(
        e.contains("filled in the last two minutes") && e.contains("in total"),
        "{e}"
    );
    assert_eq!(w.fake.posts().len(), 1);
}

#[test]
fn a_stops_second_try_sells_only_what_the_first_left_whatever_the_positions_show() {
    let second = |shown: f64| {
        let w = world();
        w.fake.hold("KXFED", 15.0);
        stop_on(&w, 10.0, 62.0, "");
        w.fake.state.lock().unwrap().fill_at_most = Some(6.0);
        let mut looks = Looks::new(&w);
        looks.at(0);
        let out = looks.at(10);
        assert!(
            out.tell.iter().any(|l| l.contains("6 of 10 sold so far")),
            "{out:?}"
        );
        {
            let mut f = w.fake.state.lock().unwrap();
            f.fill_at_most = None;
            f.positions.insert("KXFED".into(), shown);
        }
        let out = looks.at(40);
        let later = looks.at(200);
        let posts = w.fake.posts();
        assert_eq!(posts[0]["count"], "10.00");
        let fired = w.st.kalshi_stops(&["fired"]).unwrap().len();
        (posts.get(1).cloned(), fired, out, later)
    };
    for shown in [15.0, 9.0] {
        let (post, fired, out, _) = second(shown);
        let post = post.unwrap();
        assert_eq!(post["count"], "4.00", "{out:?}");
        assert_eq!(post["price"], "0.0100");
        assert_eq!(post["reduce_only"], true);
        assert_eq!(post["time_in_force"], "immediate_or_cancel");
        assert_eq!(fired, 1, "{out:?}");
    }
    let (post, fired, out, _) = second(2.0);
    assert_eq!(post.unwrap()["count"], "2.00", "{out:?}");
    assert_eq!(fired, 1, "{out:?}");
    let (post, fired, out, later) = second(0.0);
    assert!(post.is_none() && fired == 0, "{out:?}");
    assert!(
        later
            .tell
            .iter()
            .any(|l| l.contains("ended, nothing held now")),
        "{later:?}"
    );
}

#[test]
fn stops_of_another_kalshi_account_are_said_as_not_watched() {
    let w = world();
    w.fake.hold("KXFED", 2.0);
    stop_on(&w, 2.0, 30.0, "");
    let other = Door::with(
        Client::fake(&w.root, Site::Demo, &w.fake.base),
        &w.st,
        "user:other",
    );
    let out = look_door(&other, &w.st);
    assert_eq!(
        out.trouble,
        ["stops on KXFED belong to another Kalshi account than the key in use reads: NOT watched"]
    );
    assert_eq!(w.st.kalshi_stops(&["armed"]).unwrap().len(), 1);
    w.fake.market("KXFED", 20.0, 22.0);
    let hit = look_door(&other, &w.st);
    assert!(w.fake.posts().is_empty(), "{hit:?}");
    assert_eq!(w.st.kalshi_stops(&["armed"]).unwrap().len(), 1);
    w.fake.market("KXFED", 61.0, 63.0);
    let mut watch = stops::Watch::default();
    let t0 = chrono::Utc::now();
    let at = |secs: i64| t0 + chrono::Duration::seconds(secs);
    let told = watch.note(Site::Demo, &out.trouble, at(0));
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].contains("NOT watched"), "{told:?}");
    assert!(watch.note(Site::Demo, &out.trouble, at(61)).is_empty());
    assert!(watch.trouble(Site::Demo).is_some());
    w.fake.hold("KXFED", 2.0);
    w.st.kalshi_add_stop(&KalshiStop {
        account: "user:other".into(),
        ..w.st.kalshi_stops(&["armed"]).unwrap().remove(0)
    })
    .unwrap();
    let look_door = |d: &Door<'_>, st: &Store| {
        let mut out = stops::Looked::default();
        let all = st.kalshi_stops(&["armed", "firing"]).unwrap();
        let now = chrono::Utc::now();
        stops::look_with(d, st, &all, &mut Default::default(), now, &mut out);
        out
    };
    w.fake.state.lock().unwrap().positions_500 = true;
    let both = look_door(&other, &w.st);
    assert_eq!(both.trouble.len(), 2, "{both:?}");
    assert!(watch.note(Site::Demo, &both.trouble, at(70)).is_empty());
    let told = watch.note(Site::Demo, &both.trouble, at(131));
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(
        told[0].starts_with("Kalshi Demo: stops NOT checked since")
            && !told[0].contains("NOT watched"),
        "{told:?}"
    );
    let why = watch.trouble(Site::Demo).unwrap().why;
    assert!(
        why.contains("NOT watched") && why.contains("problem on its side"),
        "{why}"
    );
    w.fake.state.lock().unwrap().positions_500 = false;
    let one = look_door(&other, &w.st);
    assert_eq!(one.trouble.len(), 1, "{one:?}");
    let told = watch.note(Site::Demo, &one.trouble, at(140));
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].contains("stops are checked again"), "{told:?}");
    let told = watch.note(Site::Demo, &[], at(150));
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].contains("watched again, or gone"), "{told:?}");
    assert!(watch.note(Site::Demo, &[], at(160)).is_empty());
    assert!(watch.trouble(Site::Demo).is_none());
}

#[test]
fn a_hit_stop_whose_offer_cannot_be_cancelled_goes_on_once_a_second_until_it_can() {
    let w = world();
    w.fake.hold("KXFED", 3.0);
    let offer = w.fake.resting("KXFED", "ask", 80.0, 3.0);
    w.fake.state.lock().unwrap().cancel_500.push(offer);
    stop_on(&w, 3.0, 62.0, "");
    let cancels = || {
        let f = w.fake.state.lock().unwrap();
        f.log.iter().filter(|l| l.0 == "DELETE").count()
    };
    let mut looks = Looks::new(&w);
    looks.at(0);
    looks.at(10);
    for secs in 11..30 {
        let out = looks.at(secs);
        assert!(out.tell.is_empty() && out.trouble.is_empty(), "{out:?}");
        assert_eq!(out.again, Some(std::time::Duration::from_secs(1)));
    }
    assert_eq!(cancels(), 20);
    assert!(w.fake.posts().is_empty());
    w.fake.state.lock().unwrap().cancel_500.clear();
    looks.at(30);
    assert_eq!(w.fake.posts().len(), 1);
    assert_eq!(w.st.kalshi_stops(&["fired"]).unwrap().len(), 1);
}

#[test]
fn a_look_that_fails_between_two_looks_tells_nothing_again_and_never_says_watched_again() {
    let mut watch = stops::Watch::default();
    let t0 = chrono::Utc::now();
    let at = |s: i64| t0 + chrono::Duration::seconds(s);
    let both = [
        "stops on KXA belong to another Kalshi account than the key in use reads: NOT watched"
            .to_string(),
        "stop on KXFED at 62¢, at market: hit, NOT sold: this program's store cannot write"
            .to_string(),
    ];
    assert_eq!(watch.note(Site::Demo, &both, at(0)).len(), 2);
    let busy = ["Kalshi is still busy with a read of the page".to_string()];
    let told = watch.note_failed(Site::Demo, &busy, at(10));
    assert!(told.is_empty(), "{told:?}");
    let told = watch.note(Site::Demo, &both, at(20));
    assert!(told.is_empty(), "{told:?}");
    let told = watch.note(Site::Demo, &[], at(30));
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].contains("watched again"), "{told:?}");

    let w = world();
    w.fake.hold("KXFED", 2.0);
    stop_on(&w, 2.0, 30.0, "");
    assert!(!look(&w).failed);
    w.fake.state.lock().unwrap().positions_500 = true;
    assert!(look(&w).failed);
    let mut readings = stops::Readings::default();
    let none = tempfile::tempdir().unwrap();
    let out = stops::look(none.path(), &w.st, Site::Demo, &mut readings, at(0));
    assert!(out.failed && !out.trouble.is_empty(), "{out:?}");
}

#[test]
fn the_count_of_the_watchers_restarts_tells_once_then_once_an_hour() {
    let mut r = stops::Restarts::default();
    let t0 = chrono::Utc::now();
    let at = |s: i64| t0 + chrono::Duration::seconds(s);
    assert!(r.note(at(0)).unwrap().contains("was started again;"));
    for k in 1..180 {
        assert_eq!(r.note(at(20 * k)), None);
    }
    let line = r.note(at(3600)).unwrap();
    assert!(line.contains("started again 180 times"), "{line}");
    assert_eq!(r.note(at(3620)), None);
}

/// The line of the one stop still armed.
fn line_of(w: &World) -> String {
    let armed = w.st.kalshi_stops(&["armed"]).unwrap();
    assert_eq!(armed.len(), 1, "{:?}", w.st.kalshi_stops(&[]).unwrap());
    armed[0].detail.clone()
}

/// A stop at 62¢ on `n` YES, looked at twice, the second look with `answer` for every order.
fn hit_and_refused<'a>(
    w: &'a World,
    n: f64,
    answer: (u16, &'static str),
) -> (Looks<'a>, stops::Looked) {
    w.fake.hold("KXFED", n);
    stop_on(w, n, 62.0, "");
    let mut looks = Looks::new(w);
    looks.at(0);
    w.fake.state.lock().unwrap().refuse = Some(answer);
    let out = looks.at(10);
    (looks, out)
}

#[test]
fn a_hit_stop_keeps_trying_until_it_is_sold_with_one_line_at_the_start_and_one_at_the_end() {
    let w = world();
    let mut watch = stops::Watch::default();
    let (mut looks, out) = hit_and_refused(&w, 10.0, (429, "too_many_requests"));
    assert_eq!(out.tell.len(), 1, "{out:?}");
    assert!(
        out.tell[0].contains("trying to sell (1 try)") && out.tell[0].contains("too many requests"),
        "{out:?}"
    );
    let mut lines = 0;
    for k in 0..150 {
        let secs = 11 + k;
        let out = looks.at(secs);
        assert!(out.tell.is_empty(), "{secs}: {out:?}");
        let now = looks.t0 + chrono::Duration::seconds(secs);
        lines += watch.note(Site::Demo, &out.trouble, now).len();
    }
    assert_eq!(lines, 0);
    assert_eq!(w.fake.posts().len(), 151);
    assert!(
        line_of(&w).starts_with("trying to sell (151 tries): "),
        "{}",
        line_of(&w)
    );
    // Every try goes by what is held and bid then: four are sold by hand, the bid falls.
    w.fake.hold("KXFED", 6.0);
    w.fake.market("KXFED", 51.0, 53.0);
    w.fake.state.lock().unwrap().refuse = None;
    let out = looks.at(162);
    assert_eq!(asked(&w, 151), ["6.00"]);
    assert_eq!(out.tell.len(), 1, "{out:?}");
    assert!(
        out.tell[0].contains("(bid 51¢)")
            && out.tell[0].contains("fired after 152 tries: ")
            && out.tell[0].contains("sold 6 at 51¢"),
        "{out:?}"
    );
    assert_eq!(w.st.kalshi_stops(&["fired"]).unwrap().len(), 1);
}

#[test]
fn a_hit_stop_that_sells_in_parts_goes_on_at_each_look_and_tells_every_price_at_the_end() {
    let w = world();
    w.fake.hold("KXFED", 10.0);
    stop_on(&w, 10.0, 62.0, "");
    w.fake.state.lock().unwrap().fill_at_most = Some(4.0);
    let mut looks = Looks::new(&w);
    looks.at(0);
    let out = looks.at(10);
    assert_eq!(out.tell.len(), 1, "{out:?}");
    assert!(
        out.tell[0].contains("trying to sell (1 try): 4 of 10 sold so far"),
        "{out:?}"
    );
    // A hit stop sells at what is bid, even back over its price.
    w.fake.market("KXFED", 70.0, 72.0);
    let out = looks.at(11);
    assert!(out.tell.is_empty(), "{out:?}");
    let out = looks.at(12);
    assert_eq!(asked(&w, 0), ["10.00", "6.00", "2.00"]);
    assert_eq!(out.tell.len(), 1, "{out:?}");
    assert!(
        out.tell[0].contains("sold 10: 6 at 70¢, 4 at 61¢"),
        "{out:?}"
    );
}

#[test]
fn a_hit_stop_goes_on_after_a_restart_in_the_middle_of_its_tries() {
    let w = world();
    let (mut looks, _) = hit_and_refused(&w, 10.0, (409, "TRADING_BLOCKED"));
    looks.at(11);
    // Between two tries.
    looks.readings = Default::default();
    let out = looks.at(60);
    assert_eq!(w.fake.posts().len(), 3, "{out:?}");
    assert!(line_of(&w).starts_with("trying to sell (3 tries): "));
    // In the middle of one: the row says it was sending, and its order was refused.
    let s = w.st.kalshi_stops(&["armed"]).unwrap().remove(0);
    let coid = kept_sale(&w, "stop", 10.0, 10.0, "rejected", 0.0);
    let at = looks.t0 + chrono::Duration::seconds(61);
    assert!(
        w.st.kalshi_stop_move_at(
            s.id,
            "armed",
            "firing",
            Some(&coid),
            "trying to sell (4 tries): sending",
            at
        )
        .unwrap()
    );
    looks.readings = Default::default();
    looks.at(70);
    assert!(
        line_of(&w).starts_with("trying to sell (4 tries): "),
        "{}",
        line_of(&w)
    );
    w.fake.state.lock().unwrap().refuse = None;
    looks.at(71);
    assert_eq!(w.st.kalshi_stops(&["fired"]).unwrap().len(), 1);

    // Long after, whether nothing ran or Kalshi could not be read, its price is an old one: two
    // new readings first, and the line says so.
    for restarted in [true, false] {
        let w = world();
        let (mut looks, _) = hit_and_refused(&w, 10.0, (409, "TRADING_BLOCKED"));
        w.fake.state.lock().unwrap().refuse = None;
        if restarted {
            looks.readings = Default::default();
        }
        let out = looks.at(200);
        assert_eq!(w.fake.posts().len(), 1, "{out:?}");
        assert!(
            line_of(&w).contains("two new readings") && !line_of(&w).starts_with("trying"),
            "{}",
            line_of(&w)
        );
        looks.at(210);
        assert_eq!(w.fake.posts().len(), 2);
        assert_eq!(w.st.kalshi_stops(&["fired"]).unwrap().len(), 1);
    }
}

#[test]
fn a_hit_stop_waits_for_a_paused_market_and_sells_the_moment_it_opens() {
    // The market's own pause.
    let w = world();
    w.fake.hold("KXFED", 2.0);
    stop_on(&w, 2.0, 62.0, "");
    w.fake.status("KXFED", "inactive");
    let mut looks = Looks::new(&w);
    looks.at(0);
    let out = looks.at(10);
    assert_eq!(out.tell.len(), 1, "{out:?}");
    assert!(out.tell[0].contains("the market is paused"), "{out:?}");
    for secs in 11..200 {
        let out = looks.at(secs);
        assert!(
            out.tell.is_empty() && out.trouble.is_empty(),
            "{secs}: {out:?}"
        );
    }
    assert!(w.fake.posts().is_empty());
    w.fake.status("KXFED", "active");
    let out = looks.at(200);
    assert_eq!(w.fake.posts().len(), 1, "{out:?}");
    assert_eq!(w.st.kalshi_stops(&["fired"]).unwrap().len(), 1);

    // A pause of the whole exchange, which the market does not show.
    let w = world();
    w.fake.hold("KXFED", 2.0);
    stop_on(&w, 2.0, 62.0, "");
    w.fake.state.lock().unwrap().paused = true;
    let mut looks = Looks::new(&w);
    looks.at(0);
    for secs in 10..60 {
        looks.at(secs);
    }
    assert_eq!(w.fake.posts().len(), 1);
    assert!(line_of(&w).contains("paused"), "{}", line_of(&w));
    w.fake.state.lock().unwrap().paused = false;
    looks.at(60);
    assert_eq!(w.fake.posts().len(), 2);
    assert_eq!(w.st.kalshi_stops(&["fired"]).unwrap().len(), 1);
}

#[test]
fn a_hit_stop_is_over_with_one_line_when_its_market_closes() {
    for status in ["closed", "determined", "finalized"] {
        let w = world();
        let (mut looks, _) = hit_and_refused(&w, 2.0, (409, "TRADING_BLOCKED"));
        w.fake.status("KXFED", status);
        let out = looks.at(11);
        assert_eq!(out.tell.len(), 1, "{out:?}");
        assert!(
            out.tell[0].contains("the market is closed")
                && out.tell[0].contains("2 YES still held"),
            "{out:?}"
        );
        assert_eq!(w.st.kalshi_stops(&["failed"]).unwrap().len(), 1);
        assert_eq!(w.fake.posts().len(), 1);
        assert!(looks.at(12).tell.is_empty());
    }
}

#[test]
fn a_hit_stop_sends_nothing_while_no_bid_would_take_it() {
    let w = world();
    let (mut looks, _) = hit_and_refused(&w, 2.0, (409, "TRADING_BLOCKED"));
    w.fake.state.lock().unwrap().refuse = None;
    w.fake.market("KXFED", 0.0, 63.0);
    for secs in 11..200 {
        let out = looks.at(secs);
        assert!(
            out.tell.is_empty() && out.trouble.is_empty(),
            "{secs}: {out:?}"
        );
    }
    assert!(line_of(&w).contains("no one is bidding"), "{}", line_of(&w));
    assert_eq!(w.fake.posts().len(), 1);
    w.fake.market("KXFED", 20.0, 63.0);
    looks.at(200);
    assert_eq!(w.fake.posts().len(), 2);
}

#[test]
fn a_try_whose_answer_is_not_known_is_read_back_and_never_simply_sent_again() {
    let w = world();
    let (mut looks, _) = hit_and_refused(&w, 2.0, (409, "TRADING_BLOCKED"));
    looks.at(11);
    {
        let mut f = w.fake.state.lock().unwrap();
        f.refuse = None;
        f.create_then_500 = true;
        f.fill_at_most = Some(0.0);
        f.reads_lag = true;
    }
    looks.at(12);
    assert_eq!(w.fake.posts().len(), 3);
    for secs in 13..60 {
        looks.at(secs);
    }
    assert_eq!(w.fake.posts().len(), 3);
    {
        let mut f = w.fake.state.lock().unwrap();
        f.reads_lag = false;
        f.fill_at_most = None;
    }
    looks.at(60);
    looks.at(61);
    assert_eq!(w.fake.posts().len(), 4);
    assert_eq!(w.st.kalshi_stops(&["fired"]).unwrap().len(), 1);
}

#[test]
fn how_soon_a_hit_stop_goes_again_leaves_room_and_waits_what_kalshi_asks_for() {
    let secs = |out: &stops::Looked| out.again.map(|d| d.as_secs_f64());
    // A wait Kalshi asks for runs from the end of the look, which took a moment.
    let asked = |out: &stops::Looked, n: f64| {
        assert!(
            secs(out).is_some_and(|s| (n..n + 0.9).contains(&s)),
            "{n}: {out:?}"
        );
    };
    // One that tries: twice a second. Two of them take turns at that.
    let w = world();
    let (mut looks, out) = hit_and_refused(&w, 2.0, (409, "fill_or_kill_insufficient"));
    assert_eq!(secs(&out), Some(0.5), "{out:?}");
    w.fake.market("KXTWO", 61.0, 63.0);
    w.fake.hold("KXTWO", 2.0);
    let mut two = w.st.kalshi_stops(&["armed"]).unwrap().remove(0);
    two.ticker = "KXTWO".into();
    w.st.kalshi_add_stop(&two).unwrap();
    looks.at(11);
    let out = looks.at(21);
    assert_eq!(secs(&out), Some(0.5), "{out:?}");

    // Too many requests: what Kalshi asks for, or longer each time when it does not say.
    let w = world();
    let (mut looks, out) = hit_and_refused(&w, 2.0, (429, "too_many_requests"));
    asked(&out, 1.0);
    asked(&looks.at(11), 2.0);
    asked(&looks.at(13), 4.0);
    w.fake.state.lock().unwrap().retry_after = Some(25);
    asked(&looks.at(17), 25.0);
    // A read refused so counts too, and one that went ends it.
    {
        let mut f = w.fake.state.lock().unwrap();
        f.retry_after = Some(7);
        f.reads_429 = 1;
    }
    asked(&looks.at(42), 7.0);
    w.fake.state.lock().unwrap().refuse = Some((409, "fill_or_kill_insufficient"));
    assert_eq!(secs(&looks.at(60)), Some(0.5));

    // Paused: once a second.
    let w = world();
    let (mut looks, _) = hit_and_refused(&w, 2.0, (409, "fill_or_kill_insufficient"));
    w.fake.status("KXFED", "inactive");
    assert_eq!(secs(&looks.at(11)), Some(1.0));

    // A no that is about the key or the order itself does not change in a second: five of them
    // and it goes on at the ten-second look.
    let w = world();
    let (mut looks, _) = hit_and_refused(&w, 2.0, (400, "invalid_order"));
    for k in 1..4 {
        assert_eq!(secs(&looks.at(10 + k)), Some(0.5));
    }
    assert_eq!(secs(&looks.at(14)), None);
    assert_eq!(secs(&looks.at(24)), None);
    assert_eq!(w.fake.posts().len(), 6);
    assert!(line_of(&w).starts_with("trying to sell (6 tries): "));

    // Nothing hit: nothing between two looks.
    let w = world();
    w.fake.hold("KXFED", 2.0);
    stop_on(&w, 2.0, 30.0, "");
    assert_eq!(secs(&Looks::new(&w).at(0)), None);
}

/// `n` stops at 62¢ on two YES each, every one in a market of its own.
fn many_stops(w: &World, n: usize) {
    w.fake.hold("KXFED", 2.0);
    stop_on(w, 2.0, 62.0, "");
    let first = w.st.kalshi_stops(&["armed"]).unwrap().remove(0);
    for k in 1..n {
        let ticker = format!("KXM{k}");
        w.fake.market(&ticker, 61.0, 63.0);
        w.fake.hold(&ticker, 2.0);
        let s = KalshiStop {
            ticker,
            ..first.clone()
        };
        w.st.kalshi_add_stop(&s).unwrap();
    }
}

#[test]
fn of_many_hit_stops_one_tries_at_a_time_and_each_has_its_turn() {
    let w = world();
    many_stops(&w, 20);
    w.fake.state.lock().unwrap().refuse = Some((409, "fill_or_kill_insufficient"));
    let mut looks = Looks::new(&w);
    looks.at(0);
    let out = looks.at(10);
    assert_eq!(w.fake.posts().len(), 20, "each is tried as it is hit");
    assert_eq!(out.again.map(|d| d.as_secs_f64()), Some(0.5), "{out:?}");
    for k in 1..=40 {
        let out = looks.at(10 + k);
        assert_eq!(w.fake.posts().len(), 20 + k as usize, "{out:?}");
        assert_eq!(out.again.map(|d| d.as_secs_f64()), Some(0.5), "{out:?}");
    }
    let mut tries: std::collections::HashMap<String, u32> = Default::default();
    for p in w.fake.posts() {
        *tries.entry(p["ticker"].to_string()).or_default() += 1;
    }
    assert_eq!(tries.len(), 20);
    assert!(tries.values().all(|n| *n == 3), "{tries:?}");
    w.fake.state.lock().unwrap().refuse = None;
    for k in 0..20 {
        looks.at(51 + k);
    }
    assert_eq!(w.st.kalshi_stops(&["fired"]).unwrap().len(), 20);
}

#[test]
fn a_paused_exchange_is_asked_for_once_a_look_and_every_stop_sells_when_it_opens() {
    let w = world();
    many_stops(&w, 20);
    w.fake.state.lock().unwrap().paused = true;
    let mut looks = Looks::new(&w);
    looks.at(0);
    looks.at(10);
    let before = w.fake.state.lock().unwrap().arrived.len();
    let out = looks.at(11);
    let asked: Vec<String> = w.fake.state.lock().unwrap().arrived[before..]
        .iter()
        .map(|x| format!("{} {}", x.0, x.1))
        .collect();
    assert!(asked.len() <= 4, "{}: {asked:?}", asked.len());
    assert_eq!(out.again.map(|d| d.as_secs()), Some(1), "{out:?}");
    w.fake.state.lock().unwrap().paused = false;
    let out = looks.at(12);
    let fired = w.st.kalshi_stops(&["fired"]).unwrap().len();
    assert_eq!(fired, 20, "{out:?}");
}

#[test]
fn too_many_requests_at_one_stop_holds_the_others_back_too_and_all_go_on_after_it() {
    let w = world();
    many_stops(&w, 20);
    {
        let mut f = w.fake.state.lock().unwrap();
        f.refuse = Some((429, "too_many_requests"));
        f.retry_after = Some(3);
    }
    let mut looks = Looks::new(&w);
    looks.at(0);
    let before = w.fake.state.lock().unwrap().arrived.len();
    let out = looks.at(10);
    let asked = w.fake.state.lock().unwrap().arrived.len() - before;
    assert_eq!(w.fake.posts().len(), 1, "{out:?}");
    assert!(asked <= 5, "{asked}");
    assert_eq!(out.tell.len(), 20, "each was hit, and is told as such");
    assert!(out.again.is_some_and(|d| d.as_secs() >= 3), "{out:?}");
    w.fake.state.lock().unwrap().refuse = None;
    // No two new readings are waited for.
    looks.at(14);
    looks.at(15);
    assert_eq!(w.st.kalshi_stops(&["fired"]).unwrap().len(), 20);
}

/// Ten minutes of noes and of sales that fill nothing, with a sale by hand in between, in a market
/// where a later buy holds five more.
#[test]
fn after_ten_minutes_of_noes_and_a_hand_sale_a_stop_sells_its_own_and_not_the_later_buys() {
    let w = world();
    let d = w.door(Site::Demo);
    two_buys_and_a_hand_sale(&w, false, 0.0);
    let no = Some((409, "fill_or_kill_insufficient"));
    let set = |refuse, most| {
        let mut f = w.fake.state.lock().unwrap();
        (f.refuse, f.fill_at_most) = (refuse, most);
    };
    let mut looks = Looks::new(&w);
    let mut told = looks.at(130).tell;
    for k in 0..600 {
        if k == 300 {
            set(None, None);
            w.fake.market("KXFED", 60.0, 62.0);
            assert_eq!(close(&d, 4.0).unwrap().filled, 4.0);
            w.fake.market("KXFED", 38.0, 40.0);
        }
        set(no.filter(|_| k % 3 > 0), Some(0.0));
        told.extend(looks.at(140 + k).tell);
    }
    assert_eq!(told.len(), 1, "{told:?}");
    set(None, None);
    let out = looks.at(740);
    assert_eq!(out.tell.len(), 1, "{out:?}");
    assert!(out.tell[0].contains(": fired after "), "{out:?}");
    assert_eq!(w.fake.posts().last().unwrap()["count"], "6.00");
    looks.at(750);
    looks.at(760);
    assert_eq!(w.fake.state.lock().unwrap().positions["KXFED"], 5.0);
}

/// What is sold by hand is taken from the first buy first.
#[test]
fn a_stop_on_the_later_buy_sells_no_more_than_that_buy_and_leaves_the_first() {
    for (by_hand, sells, left) in [(0.0, "5.00", 10.0), (8.0, "5.00", 2.0), (12.0, "3.00", 0.0)] {
        let w = world();
        let d = w.door(Site::Demo);
        let first = Ticket {
            slippage_cents: Some(0),
            ..buy(10, 63)
        };
        assert_eq!(send(&d, &first).unwrap().filled, 10.0);
        let second = buy_with_stop(Side::Yes, 5, 63, 40);
        assert_eq!(send(&d, &second).unwrap().filled, 5.0);
        if by_hand > 0.0 {
            assert_eq!(close(&d, by_hand).unwrap().filled, by_hand);
        }
        w.fake.market("KXFED", 38.0, 40.0);
        let before = w.fake.posts().len();
        let mut looks = Looks::new(&w);
        looks.at(130);
        let out = looks.at(140);
        looks.at(150);
        looks.at(160);
        assert_eq!(asked(&w, before), [sells], "{by_hand}: {out:?}");
        let held = w.fake.state.lock().unwrap().positions["KXFED"];
        assert_eq!(held, left, "{by_hand}");
    }
}

#[test]
fn a_look_that_fails_between_two_readings_forgets_the_first() {
    let w = world();
    let d = w.door(Site::Demo);
    w.fake.hold("KXFED", 2.0);
    stop_on(&w, 2.0, 62.0, "");
    let mut readings = stops::Readings::default();
    let t0 = chrono::Utc::now();
    let mut look_in = |secs: i64| {
        let mut out = stops::Looked::default();
        let all = w.st.kalshi_stops(&["armed", "firing"]).unwrap();
        let at = t0 + chrono::Duration::seconds(secs);
        stops::look_with(&d, &w.st, &all, &mut readings, at, &mut out);
        out
    };
    look_in(0);
    w.fake.state.lock().unwrap().positions_500 = true;
    assert_eq!(look_in(10).trouble.len(), 1);
    w.fake.state.lock().unwrap().positions_500 = false;
    let out = look_in(20);
    assert!(w.fake.posts().is_empty(), "{out:?}");
    assert!(
        out.said[0].contains("fires if the next reading is too"),
        "{out:?}"
    );
    w.fake.market("KXFED", 0.0, 63.0);
    assert_eq!(look_in(30).trouble.len(), 1);
    w.fake.market("KXFED", 61.0, 63.0);
    look_in(40);
    assert!(w.fake.posts().is_empty());
    look_in(50);
    assert_eq!(w.fake.posts().len(), 1);
}

#[test]
fn cash_on_live_moves_only_while_live_trading_is_on() {
    let w = world();
    w.fake.state.lock().unwrap().cash = Some(vec![(0, 100_000), (2, 0)]);
    let live = w.door(Site::Live);
    let e = live.move_plan(0, 2, 500).err().unwrap();
    assert!(e.starts_with("Live trading is off"), "{e}");
    w.st.set_kalshi_live("key:test", true, "t").unwrap();
    let p = live.move_plan(0, 2, 500).unwrap();
    w.st.set_kalshi_live("key:test", false, "t").unwrap();
    let s = live.move_cash(&p, "move");
    assert!(!s.ok && s.status == "refused", "{s:?}");
    assert!(w.fake.posts().is_empty());
    w.st.set_kalshi_live("key:test", true, "t").unwrap();
    let s = live.move_cash(&p, "move");
    assert!(s.ok, "{}", s.words);
    assert!(s.tell[0].starts_with("Kalshi LIVE cash (move): Move $5.00"));
    assert!(w.door(Site::Demo).move_plan(0, 2, 500).is_ok());
}

#[test]
fn an_unclear_move_of_cash_stays_unknown_and_is_settled_by_the_balances_never_sent_again() {
    let w = world();
    let d = w.door(Site::Demo);
    w.fake.state.lock().unwrap().cash = Some(vec![(0, 100_000), (2, 0)]);
    let in_secs = |n: i64| chrono::Utc::now() + chrono::Duration::seconds(n);
    {
        let mut f = w.fake.state.lock().unwrap();
        f.transfer_then_500 = true;
        f.lag_reads = u32::MAX;
    }
    let p = d.move_plan(0, 2, 2_500).unwrap();
    let s = d.move_cash(&p, "move");
    assert!(!s.ok && s.status == "unknown", "{s:?}");
    assert!(
        s.words.contains("not sent again") && s.words.contains(crate::NOT_SEEN),
        "{}",
        s.words
    );
    assert_eq!(w.fake.posts().len(), 1);
    assert_eq!(
        d.settle_at(&s.client_order_id, in_secs(500)).unwrap().0,
        "unknown"
    );
    w.fake.caught_up();
    w.fake.state.lock().unwrap().transfers_unlisted = true;
    crate::forget_balance();
    let (st, words) = d.settle(&s.client_order_id).unwrap();
    assert_eq!(
        (st.as_str(), words.as_str()),
        ("done", "both balances show it moved")
    );
    w.fake.state.lock().unwrap().transfer_503 = true;
    let p = d.move_plan(0, 2, 100).unwrap();
    let s = d.move_cash(&p, "move");
    assert_eq!(s.status, "unknown", "{}", s.words);
    assert!(
        s.words.contains("the balances are as before"),
        "{}",
        s.words
    );
    let (st, words) = d.settle_at(&s.client_order_id, in_secs(601)).unwrap();
    assert_eq!(st, "unknown", "{words}");
    assert!(words.contains("one more read"), "{words}");
    let (st, words) = d.settle_at(&s.client_order_id, in_secs(662)).unwrap();
    assert_eq!(st, "not_placed", "{words}");
    assert!(words.contains("nothing moved"), "{words}");
    assert_eq!(w.fake.posts().len(), 2);
    w.fake.state.lock().unwrap().transfer_503 = true;
    let p = d.move_plan(0, 2, 100).unwrap();
    let s = d.move_cash(&p, "move");
    w.fake.state.lock().unwrap().cash = Some(vec![(0, 90_000), (2, 2_500)]);
    for n in [601, 662, 900] {
        crate::forget_balance();
        let (st, words) = d.settle_at(&s.client_order_id, in_secs(n)).unwrap();
        assert_eq!(st, "unknown", "{words}");
        assert!(words.contains("do not settle it"), "{words}");
    }
    {
        let mut f = w.fake.state.lock().unwrap();
        f.transfers_unlisted = false;
        f.transfer_then_500 = true;
        f.lag_reads = u32::MAX;
    }
    crate::forget_balance();
    let p = d.move_plan(0, 2, 300).unwrap();
    let s = d.move_cash(&p, "move");
    assert_eq!(s.status, "unknown", "{}", s.words);
    w.fake.caught_up();
    let (st, words) = d.settle(&s.client_order_id).unwrap();
    assert_eq!(
        (st.as_str(), words.as_str()),
        ("done", "found among Kalshi's transfers")
    );
    {
        let mut f = w.fake.state.lock().unwrap();
        f.transfer_then_500 = true;
        f.lag_reads = u32::MAX;
    }
    crate::forget_balance();
    let p = d.move_plan(0, 2, 200).unwrap();
    let posts = w.fake.posts().len();
    let s = d.move_cash(&p, "move");
    assert_eq!(s.status, "unknown", "{}", s.words);
    for (n, want) in [(601, "unknown"), (662, "not_placed")] {
        crate::forget_balance();
        assert_eq!(d.settle_at(&s.client_order_id, in_secs(n)).unwrap().0, want);
    }
    assert_eq!(w.fake.posts().len(), posts + 1);
}

#[test]
fn an_offer_kalshis_list_does_not_show_yet_is_still_cancelled_before_a_sale() {
    let w = world();
    let d = w.door(Site::Demo);
    w.fake.hold("KXFED", 3.0);
    let offer = send(
        &d,
        &Ticket {
            action: Action::Sell,
            ..buy(3, 80)
        },
    )
    .unwrap();
    assert_eq!(offer.status, "resting", "{}", offer.words);
    let id = offer.order_id.clone().unwrap();
    w.fake.state.lock().unwrap().reads_lag = true;
    assert!(d.client().resting().unwrap().is_empty());
    assert!(d.resting_known().unwrap().iter().any(|o| o.order_id == id));
    w.fake.state.lock().unwrap().cancel_404.push(id.clone());
    let out = sell_all(&d, 2);
    assert!(out.iter().any(|s| s.words.contains("not sold")), "{out:?}");
    assert_eq!(w.fake.posts().len(), 1);
    w.fake.state.lock().unwrap().cancel_404.clear();
    let out = sell_all(&d, 2);
    assert!(out.iter().all(|s| s.ok), "{out:?}");
    {
        let f = w.fake.state.lock().unwrap();
        assert!(
            f.orders
                .iter()
                .any(|o| o["order_id"] == id.as_str() && o["status"] == "canceled")
        );
        assert_eq!(f.positions["KXFED"], 0.0);
    }
    let w = world();
    let d = w.door(Site::Demo);
    w.fake.hold("KXFED", 3.0);
    let offer = send(
        &d,
        &Ticket {
            action: Action::Sell,
            ..buy(3, 80)
        },
    )
    .unwrap();
    w.fake.state.lock().unwrap().reads_lag = true;
    stop_on(&w, 3.0, 62.0, "");
    let out = look(&w);
    let f = w.fake.state.lock().unwrap();
    let id = offer.order_id.unwrap();
    assert!(
        f.orders
            .iter()
            .any(|o| o["order_id"] == id.as_str() && o["status"] == "canceled"),
        "{out:?}"
    );
    assert_eq!(f.positions["KXFED"], 0.0, "{out:?}");
}

#[test]
fn sell_everything_says_a_fill_the_positions_do_not_show_yet_is_not_sold() {
    let w = world();
    let d = w.door(Site::Demo);
    let s = send(
        &d,
        &Ticket {
            slippage_cents: Some(0),
            ..buy(2, 63)
        },
    )
    .unwrap();
    assert_eq!(s.filled, 2.0);
    w.fake.state.lock().unwrap().positions_lag = true;
    let out = d.sell_everything(&[("KXFED".into(), 59)]).unwrap();
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(
        !out[0].ok && out[0].words.contains("not seen yet") && out[0].words.contains("not sold"),
        "{out:?}"
    );
    assert_eq!(w.fake.posts().len(), 1);
    w.fake.state.lock().unwrap().positions_lag = false;
    let out = d.sell_everything(&[("KXFED".into(), 59)]).unwrap();
    assert!(out.iter().all(|s| s.ok), "{out:?}");
    assert!(d.sell_everything(&[]).unwrap().is_empty());
}

fn set_order(w: &World, id: &str, status: &str, filled: &str) {
    let mut f = w.fake.state.lock().unwrap();
    let o = f.orders.iter_mut().find(|o| o["order_id"] == id).unwrap();
    o["status"] = json!(status);
    o["fill_count_fp"] = json!(filled);
    if status != "resting" {
        o["remaining_count_fp"] = json!("0.00");
    }
}

fn row_status(w: &World, coid: &str) -> String {
    w.st.kalshi_order(coid).unwrap().unwrap().status
}

fn sell(count: u32, limit: u32, slippage: Option<u32>) -> Ticket {
    Ticket {
        action: Action::Sell,
        slippage_cents: slippage,
        ..buy(count, limit)
    }
}

fn forget_order(w: &World, id: &str) {
    w.fake
        .state
        .lock()
        .unwrap()
        .orders
        .retain(|o| o["order_id"] != id);
}

fn reads_of(w: &World, id: &str) -> usize {
    let path = format!("/portfolio/orders/{id}");
    let f = w.fake.state.lock().unwrap();
    f.log.iter().filter(|l| l.0 == "GET" && l.1 == path).count()
}

#[test]
fn a_sale_kalshis_fills_do_not_list_yet_counts_against_the_daily_loss() {
    let w = world();
    let d = w.door(Site::Demo);
    w.st.set_kalshi_limits(
        "demo",
        "key:test",
        KalshiLimits {
            daily_loss_cents: 100,
            ..KalshiLimits::default()
        },
        "",
        "",
        "t",
    )
    .unwrap();
    w.fake.hold("KXFED", 5.0);
    let s = send(&d, &sell(5, 61, Some(0))).unwrap();
    assert_eq!(s.filled, 5.0, "{}", s.words);
    w.fake.state.lock().unwrap().reads_lag = true;
    let e = send(&d, &buy(1, 50)).err().unwrap();
    assert!(limits::is_daily_loss(&e), "{e}");
    assert!(
        e.starts_with("today's realised loss is $1.95 (with $1.95 for sales of the last two minutes that Kalshi's fills do not list yet"),
        "{e}"
    );
    w.fake.state.lock().unwrap().reads_lag = false;
    let s = send(&d, &buy(1, 50)).unwrap();
    assert!(s.ok, "{}", s.words);
    assert_eq!(w.fake.posts().len(), 2);
}

#[test]
fn an_at_market_sale_not_listed_yet_shows_in_the_preview_at_the_most_it_could_have_lost() {
    let w = world();
    let d = w.door(Site::Demo);
    w.fake.hold("KXFED", 2.0);
    stop_with(&w, "yes", 2.0, 62.0, StopSale::Market);
    let out = look_door(&d, &w.st);
    assert_eq!(w.st.kalshi_stops(&["fired"]).unwrap().len(), 1, "{out:?}");
    w.fake.state.lock().unwrap().reads_lag = true;
    let fresh = d.fresh("KXFED", day(), "2026-01-01").unwrap();
    let (_, p) = limits::check(&buy(1, 50), &fresh.room(Site::Demo)).unwrap();
    assert_eq!(p.unlisted_sales_cents, 198);
    assert_eq!(p.daily_left_cents, Some(2000 - 198));
    w.fake.state.lock().unwrap().reads_lag = false;
    let fresh = d.fresh("KXFED", day(), "2026-01-01").unwrap();
    let (_, p) = limits::check(&buy(1, 50), &fresh.room(Site::Demo)).unwrap();
    assert_eq!(p.unlisted_sales_cents, 0);
}

#[test]
fn twenty_one_contracts_sold_at_market_hold_back_a_new_buy_until_kalshi_lists_the_sale() {
    let w = world();
    let d = w.door(Site::Demo);
    w.fake.hold("KXFED", 21.0);
    stop_with(&w, "yes", 21.0, 62.0, StopSale::Market);
    let out = look_door(&d, &w.st);
    assert_eq!(w.st.kalshi_stops(&["fired"]).unwrap().len(), 1, "{out:?}");
    w.fake.state.lock().unwrap().reads_lag = true;
    let e = send(&d, &buy(1, 50)).err().unwrap();
    assert!(limits::is_daily_loss(&e), "{e}");
    let head = "today's realised loss is $20.79 (with $20.79 for sales of the last two minutes";
    assert!(e.starts_with(head), "{e}");
    assert!(w.fake.posts().len() == 1, "{e}");
    w.fake.state.lock().unwrap().reads_lag = false;
    let s = send(&d, &buy(1, 50)).unwrap();
    assert!(s.ok, "{}", s.words);
}

#[test]
fn a_fill_that_cannot_be_read_is_counted_and_said_not_dropped_without_a_word() {
    let w = world();
    let d = w.door(Site::Demo);
    let s = send(
        &d,
        &Ticket {
            slippage_cents: Some(0),
            ..buy(1, 63)
        },
    )
    .unwrap();
    assert_eq!(s.filled, 1.0, "{}", s.words);
    let since = chrono::Utc::now() - chrono::Duration::hours(1);
    assert_eq!(d.take_fills_noted(since).unwrap().1, None);
    assert_eq!(w.st.count("kalshi_fills").unwrap(), 1);
    {
        let mut f = w.fake.state.lock().unwrap();
        f.fills.push(
            json!({"order_id": "x", "ticker": "KXFED", "book_side": "ask", "count_fp": "1.00",
            "yes_price_dollars": "0.6100", "created_time": chrono::Utc::now().to_rfc3339()}),
        );
        f.fills.push(
            json!({"fill_id": "f-odd", "order_id": "x", "ticker": "KXFED", "book_side": "ask",
            "count_fp": "1.00", "yes_price_dollars": "0.6100"}),
        );
    }
    let note = d.take_fills_noted(since).unwrap().1.unwrap();
    assert!(
        note.starts_with("2 of Kalshi's fills today could not be read"),
        "{note}"
    );
    assert_eq!(w.st.count("kalshi_fills").unwrap(), 1);
}

fn forgotten_offer() -> (World, String) {
    let w = world();
    w.fake.hold("KXFED", 3.0);
    let offer = send(&w.door(Site::Demo), &sell(3, 80, None)).unwrap();
    assert_eq!(offer.status, "resting", "{}", offer.words);
    let id = offer.order_id.clone().unwrap();
    forget_order(&w, &id);
    let known = w.door(Site::Demo).resting_known().unwrap();
    assert!(known.iter().any(|o| o.order_id == id && !o.seen));
    (w, offer.client_order_id)
}

#[test]
fn an_own_resting_offer_kalshi_does_not_know_blocks_no_sale() {
    let (w, coid) = forgotten_offer();
    let s = send(&w.door(Site::Demo), &sell(3, 61, Some(0))).unwrap();
    assert!(s.ok && s.filled == 3.0, "{}", s.words);
    assert_eq!(row_status(&w, &coid), "resting");
    let (w, _) = forgotten_offer();
    let out = sell_all(&w.door(Site::Demo), 2);
    assert!(
        out.iter()
            .any(|s| !s.ok && !s.blocks && s.words.contains(crate::NOT_SEEN)),
        "{out:?}"
    );
    assert!(out.iter().any(|s| s.ok && s.filled == 3.0), "{out:?}");
    assert_eq!(w.fake.state.lock().unwrap().positions["KXFED"], 0.0);
    let (w, _) = forgotten_offer();
    stop_on(&w, 3.0, 62.0, "");
    let out = look(&w);
    assert!(out.tell.iter().any(|l| l.contains(": fired:")), "{out:?}");
    assert!(out.trouble.is_empty(), "{out:?}");
    assert_eq!(w.fake.state.lock().unwrap().positions["KXFED"], 0.0);
}

#[test]
fn an_own_resting_row_answered_404_on_two_looks_a_minute_apart_is_ended_as_not_at_kalshi() {
    let w = world();
    let d = w.door(Site::Demo);
    let s = send(&d, &buy(2, 40)).unwrap();
    let id = s.order_id.clone().unwrap();
    let risk = || limits::at_risk(&[], &d.resting_known().unwrap(), 0);
    assert!(risk() > 0);
    forget_order(&w, &id);
    let t0 = chrono::Utc::now();
    let at = |secs: i64| t0 + chrono::Duration::seconds(secs);
    let changes = w.st.count("changes").unwrap();
    for secs in [0, 61] {
        let (list, notes) = d.resting_noted(at(secs)).unwrap();
        assert!(list.iter().any(|o| o.order_id == id && !o.seen));
        assert!(notes.is_empty(), "{notes:?}");
    }
    assert_eq!(row_status(&w, &s.client_order_id), "resting");
    let (list, notes) = d.resting_noted(at(130)).unwrap();
    assert!(list.is_empty(), "{list:?}");
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(
        notes[0].starts_with("KXFED BUY 2 YES at 40¢: not at Kalshi"),
        "{notes:?}"
    );
    let row = w.st.kalshi_order(&s.client_order_id).unwrap().unwrap();
    assert_eq!(row.status, "canceled");
    assert_eq!(row.answer.as_deref(), Some(crate::door::NOT_AT_KALSHI));
    assert!(
        crate::door::ended_line(&row)
            .unwrap()
            .contains("not at Kalshi")
    );
    assert_eq!(w.st.count("changes").unwrap(), changes + 1);
    assert_eq!(risk(), 0);
    assert_eq!(d.unlisted_cents(&[]), 0);
    let reads = reads_of(&w, &id);
    d.resting_noted(at(200)).unwrap();
    assert_eq!(reads_of(&w, &id), reads);
    let s = send(&d, &buy(1, 40)).unwrap();
    forget_order(&w, s.order_id.as_deref().unwrap());
    d.resting_noted(at(1000)).unwrap();
    d.resting_noted(at(1030)).unwrap();
    assert_eq!(row_status(&w, &s.client_order_id), "resting");
    d.resting_noted(at(1061)).unwrap();
    assert_eq!(row_status(&w, &s.client_order_id), "canceled");
}

#[test]
fn a_row_at_work_behind_hundreds_of_newer_rows_is_still_counted_known_to_a_cancel_and_settled() {
    let w = world();
    let d = w.door(Site::Demo);
    let rest = send(&d, &buy(2, 40)).unwrap();
    assert_eq!(rest.status, "resting", "{}", rest.words);
    w.fake.lag(u32::MAX);
    w.fake.state.lock().unwrap().create_then_500 = true;
    let unclear = send(&d, &buy(1, 45)).unwrap();
    assert_eq!(unclear.status, "unknown", "{}", unclear.words);
    w.fake.caught_up();
    for n in 0..501 {
        let coid = format!("jzk-d-old{n}");
        w.st.kalshi_intent(&store::KalshiIntent {
            site: "demo".into(),
            account: "key:test".into(),
            client_order_id: coid.clone(),
            kind: "place".into(),
            product: "prediction".into(),
            ticker: "KXOTHER".into(),
            action: "buy".into(),
            side: "yes".into(),
            count: 1.0,
            price_cents: Some(1.0),
            opening: true,
            at_risk_cents: 2,
            via: "ticket".into(),
            request: "{}".into(),
        })
        .unwrap();
        w.st.kalshi_answer(&coid, "canceled", None, Some(0.0), "{}")
            .unwrap();
    }
    assert!(d.unclear_cents() > 0);
    assert!(d.unlisted_cents(&[]) > 0);
    let id = rest.order_id.clone().unwrap();
    let kept = {
        let mut f = w.fake.state.lock().unwrap();
        let at = f.orders.iter().position(|o| o["order_id"] == id.as_str());
        f.orders.remove(at.unwrap())
    };
    assert!(d.resting_known().unwrap().iter().any(|o| o.order_id == id));
    w.fake.state.lock().unwrap().orders.push(kept);
    d.settle_all();
    assert_eq!(row_status(&w, &unclear.client_order_id), "resting");
}

#[test]
fn an_order_that_flickers_in_and_out_of_kalshis_list_is_not_ended_while_it_keeps_showing() {
    let w = world();
    let d = w.door(Site::Demo);
    let s = send(&d, &buy(2, 40)).unwrap();
    let id = s.order_id.clone().unwrap();
    let kept = w.fake.state.lock().unwrap().orders[0].clone();
    let t0 = chrono::Utc::now();
    let at = |secs: i64| t0 + chrono::Duration::seconds(secs);
    for k in 0..90 {
        if k % 2 == 0 {
            forget_order(&w, &id);
        } else {
            w.fake.state.lock().unwrap().orders.push(kept.clone());
        }
        let (list, notes) = d.resting_noted(at(200 + 40 * k)).unwrap();
        assert!(notes.is_empty(), "{k}: {notes:?}");
        assert!(list.iter().any(|o| o.order_id == id), "{k}");
        assert_eq!(row_status(&w, &s.client_order_id), "resting", "{k}");
    }
    forget_order(&w, &id);
    d.resting_noted(at(4_000)).unwrap();
    assert_eq!(row_status(&w, &s.client_order_id), "resting");
    let (_, notes) = d.resting_noted(at(4_061)).unwrap();
    assert!(notes[0].contains("not at Kalshi"), "{notes:?}");
    assert_eq!(row_status(&w, &s.client_order_id), "canceled");
}

#[test]
fn a_404_is_forgotten_once_kalshis_own_list_shows_the_order() {
    let w = world();
    let d = w.door(Site::Demo);
    let s = send(&d, &buy(2, 40)).unwrap();
    let id = s.order_id.clone().unwrap();
    let kept = w.fake.state.lock().unwrap().orders[0].clone();
    let t0 = chrono::Utc::now();
    let at = |secs: i64| t0 + chrono::Duration::seconds(secs);
    forget_order(&w, &id);
    d.resting_noted(at(0)).unwrap();
    w.fake.state.lock().unwrap().orders.push(kept);
    let (list, _) = d.resting_noted(at(3600)).unwrap();
    assert!(list.iter().any(|o| o.order_id == id && o.seen));
    forget_order(&w, &id);
    let (list, notes) = d.resting_noted(at(7200)).unwrap();
    assert!(list.iter().any(|o| o.order_id == id && !o.seen));
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(row_status(&w, &s.client_order_id), "resting");
    d.resting_noted(at(7261)).unwrap();
    assert_eq!(row_status(&w, &s.client_order_id), "canceled");
}

#[test]
fn an_own_row_whose_read_fails_another_way_ends_nothing_blocks_nothing_and_is_said() {
    let w = world();
    let d = w.door(Site::Demo);
    w.fake.hold("KXFED", 3.0);
    let offer = send(&d, &sell(3, 80, None)).unwrap();
    let id = offer.order_id.clone().unwrap();
    {
        let mut f = w.fake.state.lock().unwrap();
        f.reads_lag = true;
        f.order_500.push(id.clone());
        f.cancel_500.push(id.clone());
    }
    let t0 = chrono::Utc::now();
    for secs in [600, 700, 800] {
        let (list, notes) = d
            .resting_noted(t0 + chrono::Duration::seconds(secs))
            .unwrap();
        assert!(list.iter().any(|o| o.order_id == id && !o.seen));
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(
            notes[0].starts_with(&format!(
                "could not check one of this program's orders (KXFED SELL 3 YES at 80¢, made {} minutes ago): Kalshi had a problem",
                secs / 60
            )),
            "{notes:?}"
        );
    }
    assert_eq!(row_status(&w, &offer.client_order_id), "resting");
    let out = sell_all(&d, 2);
    assert!(out.iter().any(|s| !s.ok && !s.blocks), "{out:?}");
    assert!(out.iter().any(|s| s.ok && s.filled == 3.0), "{out:?}");
    w.fake.hold("KXFED", 3.0);
    w.fake.state.lock().unwrap().order_500.clear();
    let out = sell_all(&d, 2);
    assert!(out.iter().any(|s| s.blocks), "{out:?}");
    assert!(
        out.iter().any(|s| s
            .words
            .contains("not sold: an offer to sell there could not be cancelled")),
        "{out:?}"
    );
    assert_eq!(w.fake.state.lock().unwrap().positions["KXFED"], 3.0);
}

#[test]
fn an_order_answer_with_no_status_settles_nothing_and_is_never_read_as_cancelled() {
    let w = world();
    let d = w.door(Site::Demo);
    let no_status = |on: bool| w.fake.state.lock().unwrap().no_status = on;
    let t = Ticket {
        stop_cents: Some(30),
        stop_kind: Some(StopKind::Market),
        ..buy(2, 40)
    };
    let s = send(&d, &t).unwrap();
    let id = s.order_id.clone().unwrap();
    set_order(&w, &id, "executed", "2.00");
    no_status(true);
    assert!(d.resting_known().unwrap().iter().any(|o| o.order_id == id));
    assert_eq!(row_status(&w, &s.client_order_id), "resting");
    let out = look_later(&d, &w.st, 130);
    assert_eq!(w.st.kalshi_stops(&["armed"]).unwrap().len(), 1, "{out:?}");
    assert_eq!(row_status(&w, &s.client_order_id), "resting");
    no_status(false);
    d.resting_known().unwrap();
    let row = w.st.kalshi_order(&s.client_order_id).unwrap().unwrap();
    assert_eq!((row.status.as_str(), row.filled), ("executed", 2.0));
    let o = {
        let offer = w.fake.resting("KXFED", "bid", 20.0, 1.0);
        w.fake.state.lock().unwrap().cancel_500.push(offer.clone());
        d.client()
            .resting()
            .unwrap()
            .into_iter()
            .find(|o| o.order_id == offer)
            .unwrap()
    };
    no_status(true);
    let x = d.cancel(&o, "cancel");
    assert!(!x.ok && x.status == "unknown", "{x:?}");
    assert!(x.words.contains("named no status"), "{}", x.words);
    let (st, words) = d.settle(&x.client_order_id).unwrap();
    assert_eq!(st, "unknown", "{words}");
    assert!(words.contains("named no status"), "{words}");
    w.fake.state.lock().unwrap().create_then_500 = true;
    let s = send(&d, &buy(1, 45)).unwrap();
    assert_eq!(s.status, "unknown", "{}", s.words);
    assert!(d.unclear_cents() > 0);
    no_status(false);
    assert_eq!(d.settle(&s.client_order_id).unwrap().0, "resting");
    assert_eq!(d.settle(&x.client_order_id).unwrap().0, "unknown");
}

#[test]
fn a_take_now_sale_counts_as_sold_only_what_kalshi_says_filled() {
    let w = world();
    let d = w.door(Site::Demo);
    w.fake.hold("KXFED", 6.0);
    {
        let mut f = w.fake.state.lock().unwrap();
        f.fill_at_most = Some(4.0);
        f.ioc_says_left = true;
    }
    let s = send(&d, &sell(6, 61, Some(0))).unwrap();
    assert_eq!(
        (s.status.as_str(), s.asked, s.filled, s.unfilled),
        ("executed", 6.0, 4.0, 2.0)
    );
    assert!(
        s.words.ends_with("sold 4 of 6, 2 not sold at that price"),
        "{}",
        s.words
    );
    let row = w.st.kalshi_order(&s.client_order_id).unwrap().unwrap();
    assert_eq!((row.status.as_str(), row.filled), ("executed", 4.0));
    assert!(d.resting_known().unwrap().is_empty());

    let w = world();
    let d = w.door(Site::Demo);
    w.fake.hold("KXFED", 6.0);
    {
        let mut f = w.fake.state.lock().unwrap();
        f.fill_at_most = Some(4.0);
        f.ioc_says_left = true;
        f.orders_500 = true;
    }
    let s = send(&d, &sell(6, 61, Some(0))).unwrap();
    assert_eq!(
        (s.status.as_str(), s.filled, s.unfilled),
        ("executed", 4.0, 2.0)
    );
    assert!(
        s.words.contains("sold 4 of 6") && s.words.contains(crate::NOT_SEEN),
        "{}",
        s.words
    );
    assert_eq!(row_status(&w, &s.client_order_id), "executed");

    let w = world();
    let d = w.door(Site::Demo);
    w.fake.hold("KXFED", 6.0);
    {
        let mut f = w.fake.state.lock().unwrap();
        f.fill_at_most = Some(4.0);
        f.answer_no_counts = true;
    }
    let s = send(&d, &sell(6, 61, Some(0))).unwrap();
    assert_eq!(
        (s.status.as_str(), s.filled, s.unfilled),
        ("executed", 4.0, 2.0)
    );
    w.fake.hold("KXFED", 6.0);
    w.fake.state.lock().unwrap().orders_500 = true;
    let s = w.door(Site::Demo).place(
        &limits::closing_at(&d.client().open_positions().unwrap()[0], 6.0, 61).unwrap(),
        &new_coid(Site::Demo),
        "close",
    );
    assert_eq!((s.status.as_str(), s.ok, s.filled), ("unknown", false, 0.0));
    assert!(s.words.contains("did not say what filled"), "{}", s.words);
    assert_eq!(row_status(&w, &s.client_order_id), "unknown");
    let (st, words) = d.settle(&s.client_order_id).unwrap();
    assert_eq!(st, "executed", "{words}");
    assert_eq!(
        w.st.kalshi_order(&s.client_order_id)
            .unwrap()
            .unwrap()
            .filled,
        4.0
    );
}

#[test]
fn a_take_now_orders_read_by_id_never_lowers_what_its_answer_said_filled() {
    let w = world();
    let d = w.door(Site::Demo);
    w.fake.hold("KXFED", 6.0);
    {
        let mut f = w.fake.state.lock().unwrap();
        f.fill_at_most = Some(4.0);
        f.ioc_says_left = true;
        f.no_fill_count = true;
    }
    let s = send(&d, &sell(6, 61, Some(0))).unwrap();
    assert_eq!(
        (s.status.as_str(), s.filled, s.unfilled),
        ("executed", 4.0, 2.0),
        "{}",
        s.words
    );
    assert!(s.words.contains("sold 4 of 6"), "{}", s.words);
    let row = w.st.kalshi_order(&s.client_order_id).unwrap().unwrap();
    assert_eq!((row.status.as_str(), row.filled), ("executed", 4.0));

    let w = world();
    let d = w.door(Site::Demo);
    w.fake.hold("KXFED", 6.0);
    {
        let mut f = w.fake.state.lock().unwrap();
        f.answer_no_counts = true;
        f.no_fill_count = true;
    }
    let s = send(&d, &sell(6, 61, Some(0))).unwrap();
    assert_eq!((s.status.as_str(), s.ok), ("unknown", false), "{}", s.words);
    assert!(s.words.contains("did not say what filled"), "{}", s.words);
    assert_eq!(row_status(&w, &s.client_order_id), "unknown");
}

#[test]
fn a_cancels_read_back_takes_only_executed_or_canceled_as_gone() {
    let w = world();
    let d = w.door(Site::Demo);
    let offer = w.fake.resting("KXFED", "bid", 20.0, 1.0);
    let o = d
        .client()
        .resting()
        .unwrap()
        .into_iter()
        .find(|o| o.order_id == offer)
        .unwrap();
    w.fake.state.lock().unwrap().cancel_404.push(offer.clone());
    set_order(&w, &offer, "pending", "0.00");
    let x = d.cancel(&o, "cancel");
    assert!(!x.ok && x.blocks && x.status == "unknown", "{x:?}");
    assert!(
        x.words
            .contains("a status this program does not know, \"pending\""),
        "{}",
        x.words
    );
    assert_eq!(row_status(&w, &x.client_order_id), "unknown");
    set_order(&w, &offer, "canceled", "0.00");
    let x = d.cancel(&o, "cancel");
    assert!(x.ok && x.status == "gone", "{x:?}");
}

#[test]
fn no_read_of_an_order_lowers_what_its_row_says_filled() {
    let w = world();
    let d = w.door(Site::Demo);
    let filled = |coid: &str| w.st.kalshi_order(coid).unwrap().unwrap().filled;
    let no_count = |on: bool| w.fake.state.lock().unwrap().no_fill_count = on;
    let s = send(&d, &buy(5, 40)).unwrap();
    let id = s.order_id.clone().unwrap();
    set_order(&w, &id, "resting", "3.00");
    d.resting_known().unwrap();
    assert_eq!(filled(&s.client_order_id), 3.0);
    set_order(&w, &id, "executed", "5.00");
    no_count(true);
    d.resting_known().unwrap();
    let row = w.st.kalshi_order(&s.client_order_id).unwrap().unwrap();
    assert_eq!((row.status.as_str(), row.filled), ("executed", 3.0));
    no_count(false);

    let s = send(&d, &buy(5, 41)).unwrap();
    let id = s.order_id.clone().unwrap();
    set_order(&w, &id, "resting", "3.00");
    d.resting_known().unwrap();
    set_order(&w, &id, "canceled", "1.00");
    d.resting_known().unwrap();
    let row = w.st.kalshi_order(&s.client_order_id).unwrap().unwrap();
    assert_eq!((row.status.as_str(), row.filled), ("canceled", 3.0));

    w.fake.lag(u32::MAX);
    w.fake.state.lock().unwrap().create_then_500 = true;
    let unclear = send(&d, &buy(1, 45)).unwrap();
    assert_eq!(unclear.status, "unknown", "{}", unclear.words);
    w.fake.state.lock().unwrap().create_then_500 = false;
    w.fake.caught_up();
    no_count(true);
    let (st, words) = d.settle(&unclear.client_order_id).unwrap();
    assert_eq!(st, "resting");
    assert!(
        words.ends_with("its answer did not say what filled"),
        "{words}"
    );
    assert_eq!(filled(&unclear.client_order_id), 0.0);
    no_count(false);

    let w = world();
    let d = w.door(Site::Demo);
    let t = Ticket {
        stop_cents: Some(30),
        stop_kind: Some(StopKind::Market),
        ..buy(4, 40)
    };
    let s = send(&d, &t).unwrap();
    let id = s.order_id.clone().unwrap();
    set_order(&w, &id, "resting", "2.00");
    d.resting_known().unwrap();
    set_order(&w, &id, "canceled", "2.00");
    w.fake.state.lock().unwrap().no_fill_count = true;
    let out = Looks::new(&w).at(130);
    let row = w.st.kalshi_order(&s.client_order_id).unwrap().unwrap();
    assert_eq!((row.status.as_str(), row.filled), ("canceled", 2.0));
    assert_eq!(w.st.kalshi_stops(&["armed"]).unwrap().len(), 1, "{out:?}");
}

#[test]
fn a_status_word_this_program_does_not_know_is_said_and_its_cancel_stays_unknown() {
    let w = world();
    let d = w.door(Site::Demo);
    let s = send(&d, &buy(2, 40)).unwrap();
    let id = s.order_id.clone().unwrap();
    let t0 = chrono::Utc::now();
    let at = |secs: i64| t0 + chrono::Duration::seconds(secs);
    set_order(&w, &id, "pending", "0.00");
    for secs in [0, 3_600, 86_400] {
        let (list, notes) = d.resting_noted(at(secs)).unwrap();
        assert!(list.iter().any(|o| o.order_id == id && !o.seen));
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(
            notes[0].starts_with("could not check one of this program's orders")
                && notes[0].contains("a status this program does not know, \"pending\"")
                && notes[0].ends_with("it is kept as resting and read again"),
            "{notes:?}"
        );
        assert_eq!(row_status(&w, &s.client_order_id), "resting");
    }
    w.fake.state.lock().unwrap().cancel_404.push(id.clone());
    let o = d
        .resting_known()
        .unwrap()
        .into_iter()
        .find(|o| o.order_id == id)
        .unwrap();
    let x = d.cancel(&o, "cancel");
    assert!(!x.ok && x.status == "unknown", "{x:?}");
    for secs in [300, 700, 730, 770, 86_400, 86_500] {
        let (st, words) = d.settle_at(&x.client_order_id, at(secs)).unwrap();
        assert_eq!(st, "unknown", "{secs}: {words}");
        assert!(
            words.contains("a status this program does not know, \"pending\"")
                && words.contains("it stays unknown")
                && !words.contains("one more read")
                && words.ends_with("the order is not taken as gone"),
            "{words}"
        );
        assert_eq!(row_status(&w, &x.client_order_id), "unknown");
    }
    assert_eq!(row_status(&w, &s.client_order_id), "resting");
    set_order(&w, &id, "canceled", "0.00");
    let (st, _) = d.settle_at(&x.client_order_id, at(86_600)).unwrap();
    assert_eq!(st, "done");
}

#[test]
fn a_stop_whose_sale_fills_in_part_is_never_fired_and_keeps_the_rest_for_its_next_try() {
    let w = world();
    w.fake.hold("KXFED", 10.0);
    stop_on(&w, 10.0, 62.0, "");
    {
        let mut f = w.fake.state.lock().unwrap();
        f.fill_at_most = Some(6.0);
        f.ioc_says_left = true;
    }
    let mut looks = Looks::new(&w);
    looks.at(0);
    let out = looks.at(10);
    assert!(w.st.kalshi_stops(&["fired"]).unwrap().is_empty(), "{out:?}");
    assert!(
        out.tell.iter().any(
            |l| l.contains("trying to sell (1 try): 6 of 10 sold so far; ")
                && l.contains("sold 6 of 10")
        ),
        "{out:?}"
    );
    w.fake.state.lock().unwrap().fill_at_most = None;
    let out = looks.at(40);
    let posts = w.fake.posts();
    assert_eq!(posts.len(), 2, "{out:?}");
    assert_eq!(posts[1]["count"], "4.00");
    assert_eq!(w.st.kalshi_stops(&["fired"]).unwrap().len(), 1, "{out:?}");
    assert_eq!(w.fake.state.lock().unwrap().positions["KXFED"], 0.0);
}

fn close(d: &Door<'_>, count: f64) -> Result<crate::door::Sent, String> {
    let shown = d
        .client()
        .open_positions()?
        .into_iter()
        .find(|p| p.ticker == "KXFED")
        .ok_or("nothing shown")?;
    let p = d.sale_room(&shown, chrono::Utc::now()).unwrap();
    let c = limits::closing_at(&p, count, 59)?;
    Ok(d.place(&c, &new_coid(d.site()), "close"))
}

fn show(w: &World, yes: f64) {
    w.fake
        .state
        .lock()
        .unwrap()
        .positions
        .insert("KXFED".into(), yes);
}

#[test]
fn a_sale_never_asks_for_more_than_this_programs_own_sales_left_while_positions_lag() {
    let w = world();
    let d = w.door(Site::Demo);
    w.fake.hold("KXFED", 10.0);
    assert_eq!(close(&d, 10.0).unwrap().filled, 10.0);
    show(&w, 10.0);
    assert!(close(&d, 10.0).err().unwrap().starts_with("nothing held"));
    let out = sell_all(&d, 2);
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(out[0].words.ends_with(crate::door::BEHIND), "{out:?}");
    let e = send(&d, &sell(1, 61, Some(0))).err().unwrap();
    assert!(e.ends_with(crate::door::BEHIND), "{e}");
    stop_on(&w, 10.0, 62.0, "");
    let mut looks = Looks::new(&w);
    looks.at(0);
    looks.at(10);
    assert_eq!(w.fake.posts().len(), 1);
    let later = chrono::Utc::now() + chrono::Duration::seconds(121);
    let shown = d.client().open_positions().unwrap().remove(0);
    assert_eq!(d.sale_room(&shown, later).unwrap().yes, 10.0);

    for shown in [10.0, 4.0] {
        let w = world();
        let d = w.door(Site::Demo);
        w.fake.hold("KXFED", 10.0);
        w.fake.state.lock().unwrap().fill_at_most = Some(6.0);
        assert_eq!(close(&d, 10.0).unwrap().filled, 6.0);
        show(&w, shown);
        w.fake.state.lock().unwrap().fill_at_most = Some(2.0);
        let s = close(&d, 10.0).unwrap();
        assert_eq!((s.asked, s.filled), (4.0, 2.0), "{}", s.words);
        show(&w, shown);
        w.fake.state.lock().unwrap().fill_at_most = None;
        let s = close(&d, 10.0).unwrap();
        assert_eq!((s.asked, s.filled), (2.0, 2.0), "{}", s.words);
        let counts: Vec<String> = w
            .fake
            .posts()
            .iter()
            .map(|p| p["count"].to_string())
            .collect();
        assert_eq!(counts, ["\"10.00\"", "\"4.00\"", "\"2.00\""]);
    }

    let w = world();
    let d = w.door(Site::Demo);
    w.fake.hold("KXFED", 10.0);
    assert_eq!(close(&d, 10.0).unwrap().filled, 10.0);
    let s = send(
        &d,
        &Ticket {
            slippage_cents: Some(0),
            ..buy(3, 63)
        },
    )
    .unwrap();
    assert_eq!(s.filled, 3.0, "{}", s.words);
    show(&w, 13.0);
    let s = close(&d, 13.0).unwrap();
    assert_eq!((s.asked, s.filled), (3.0, 3.0), "{}", s.words);

    let w = world();
    let d = w.door(Site::Demo);
    w.fake.hold("KXFED", 10.0);
    let old = new_coid(Site::Demo);
    w.st.kalshi_intent(&store::KalshiIntent {
        site: "demo".into(),
        account: "key:test".into(),
        client_order_id: old.clone(),
        kind: "place".into(),
        product: "prediction".into(),
        ticker: "KXFED".into(),
        action: "sell".into(),
        side: "yes".into(),
        count: 10.0,
        price_cents: Some(59.0),
        opening: false,
        at_risk_cents: 0,
        via: "close".into(),
        request: "{}".into(),
    })
    .unwrap();
    w.st.kalshi_answer(&old, "executed", Some("ord-old"), Some(6.0), "{}")
        .unwrap();
    let shown = d.client().open_positions().unwrap().remove(0);
    assert_eq!(d.sale_room(&shown, chrono::Utc::now()).unwrap().yes, 4.0);
    w.st.kalshi_answer(&old, "unknown", None, None, "").unwrap();
    assert_eq!(d.sale_room(&shown, chrono::Utc::now()).unwrap().yes, 0.0);
}

#[test]
fn an_older_resting_buy_counts_only_what_it_filled_after_the_sale() {
    let w = world();
    let d = w.door(Site::Demo);
    w.fake.hold("KXFED", 10.0);
    let b = send(&d, &buy(5, 40)).unwrap();
    assert_eq!(b.status, "resting", "{}", b.words);
    let id = b.order_id.clone().unwrap();
    let filled = || {
        w.st.kalshi_order(&b.client_order_id)
            .unwrap()
            .unwrap()
            .filled
    };
    set_order(&w, &id, "resting", "2.00");
    show(&w, 12.0);
    d.resting_noted(chrono::Utc::now()).unwrap();
    assert_eq!(filled(), 2.0);
    assert_eq!(close(&d, 12.0).unwrap().filled, 12.0);
    set_order(&w, &id, "resting", "3.00");
    show(&w, 12.0);
    d.resting_noted(chrono::Utc::now()).unwrap();
    assert_eq!(filled(), 3.0);
    let shown = d.client().open_positions().unwrap().remove(0);
    assert_eq!(d.sale_room(&shown, chrono::Utc::now()).unwrap().yes, 1.0);
    let s = close(&d, 12.0).unwrap();
    assert_eq!(s.asked, 1.0, "{}", s.words);

    let w = world();
    let d = w.door(Site::Demo);
    w.fake.hold("KXFED", 10.0);
    let b = send(&d, &buy(5, 40)).unwrap();
    let id = b.order_id.clone().unwrap();
    let old = new_coid(Site::Demo);
    w.st.kalshi_intent(&store::KalshiIntent {
        site: "demo".into(),
        account: "key:test".into(),
        client_order_id: old.clone(),
        kind: "place".into(),
        product: "prediction".into(),
        ticker: "KXFED".into(),
        action: "sell".into(),
        side: "yes".into(),
        count: 10.0,
        price_cents: Some(59.0),
        opening: false,
        at_risk_cents: 0,
        via: "close".into(),
        request: json!({"held": 10.0}).to_string(),
    })
    .unwrap();
    w.st.kalshi_answer(&old, "executed", Some("ord-old"), Some(10.0), "{}")
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(5));
    set_order(&w, &id, "resting", "3.00");
    d.resting_noted(chrono::Utc::now()).unwrap();
    let shown = d.client().open_positions().unwrap().remove(0);
    assert_eq!(d.sale_room(&shown, chrono::Utc::now()).unwrap().yes, 3.0);
}

#[test]
fn a_buy_that_was_unclear_when_the_sale_was_made_is_not_counted_again_when_it_settles() {
    let w = world();
    let d = w.door(Site::Demo);
    w.fake.hold("KXFED", 10.0);
    w.fake.lag(u32::MAX);
    w.fake.state.lock().unwrap().create_then_500 = true;
    let b = send(&d, &buy(5, 40)).unwrap();
    assert_eq!(b.status, "unknown", "{}", b.words);
    w.fake.state.lock().unwrap().create_then_500 = false;
    w.fake.caught_up();
    let id = {
        let f = w.fake.state.lock().unwrap();
        let o = f
            .orders
            .iter()
            .find(|o| o["client_order_id"] == b.client_order_id.as_str());
        o.unwrap()["order_id"].as_str().unwrap().to_string()
    };
    set_order(&w, &id, "executed", "5.00");
    show(&w, 15.0);
    assert_eq!(close(&d, 15.0).unwrap().filled, 15.0);
    show(&w, 15.0);
    assert_eq!(d.settle(&b.client_order_id).unwrap().0, "executed");
    assert_eq!(
        w.st.kalshi_order(&b.client_order_id)
            .unwrap()
            .unwrap()
            .filled,
        5.0
    );
    let shown = d.client().open_positions().unwrap().remove(0);
    assert_eq!(d.sale_room(&shown, chrono::Utc::now()).unwrap().yes, 0.0);
    assert!(close(&d, 15.0).is_err());
}

/// A sale of KXFED's YES as this program keeps it, with what was held when it was made.
fn kept_sale(w: &World, via: &str, count: f64, held: f64, status: &str, filled: f64) -> String {
    let coid = new_coid(Site::Demo);
    w.st.kalshi_intent(&store::KalshiIntent {
        site: "demo".into(),
        account: "key:test".into(),
        client_order_id: coid.clone(),
        kind: "place".into(),
        product: "prediction".into(),
        ticker: "KXFED".into(),
        action: "sell".into(),
        side: "yes".into(),
        count,
        price_cents: Some(1.0),
        opening: false,
        at_risk_cents: 0,
        via: via.into(),
        request: json!({"held": held, "buys": {}}).to_string(),
    })
    .unwrap();
    w.st.kalshi_answer(&coid, status, None, Some(filled), "answered")
        .unwrap();
    coid
}

fn room(w: &World) -> f64 {
    let d = w.door(Site::Demo);
    let shown = d.client().open_positions().unwrap().remove(0);
    d.sale_room(&shown, chrono::Utc::now()).unwrap().yes
}

#[test]
fn a_sale_that_sold_nothing_never_holds_down_what_may_be_sold_next() {
    for status in ["rejected", "not_placed", "canceled"] {
        for via in ["stop", "close"] {
            let w = world();
            w.fake.hold("KXFED", 10.0);
            kept_sale(&w, via, 6.0, 6.0, status, 0.0);
            assert_eq!(room(&w), 10.0, "{status} by {via}");
        }
    }
    // One not known when the next was made, which that one could not count on.
    let w = world();
    w.fake.hold("KXFED", 10.0);
    let first = kept_sale(&w, "stop", 4.0, 10.0, "unknown", 0.0);
    kept_sale(&w, "close", 6.0, 6.0, "executed", 6.0);
    assert_eq!(room(&w), 0.0);
    w.st.kalshi_answer(
        &first,
        "canceled",
        None,
        Some(0.0),
        r#"read back: {"fill_count_fp":"0.00"}"#,
    )
    .unwrap();
    assert_eq!(room(&w), 4.0);
}

#[test]
fn a_stops_many_tries_never_hide_a_sale_that_went() {
    let w = world();
    w.fake.hold("KXFED", 10.0);
    kept_sale(&w, "close", 6.0, 10.0, "executed", 6.0);
    for k in 0..210 {
        let status = ["rejected", "not_placed", "canceled"][k % 3];
        kept_sale(&w, "stop", 4.0, 4.0, status, 0.0);
    }
    assert_eq!(room(&w), 4.0);
}

#[test]
fn an_order_kalshi_says_is_still_in_progress_is_read_back_and_never_taken_as_refused() {
    let w = world();
    let d = w.door(Site::Demo);
    w.fake.state.lock().unwrap().refuse = Some((409, "order_in_progress"));
    let s = send(&d, &buy(1, 50)).unwrap();
    assert_eq!(s.status, "unknown", "{}", s.words);
    assert_eq!(row_status(&w, &s.client_order_id), "unknown");
    assert!(d.unclear_cents() > 0);
}

fn old_stops(w: &World) -> Vec<KalshiStop> {
    let then = store::stamp(chrono::Utc::now() - chrono::Duration::seconds(600));
    w.st.kalshi_stops(&["armed", "firing"])
        .unwrap()
        .into_iter()
        .map(|s| KalshiStop {
            created_at: then.clone(),
            ..s
        })
        .collect()
}

#[test]
fn a_stop_is_never_ended_nor_read_as_fired_because_its_ask_was_cut() {
    let w = world();
    let d = w.door(Site::Demo);
    w.fake.hold("KXFED", 10.0);
    {
        let mut f = w.fake.state.lock().unwrap();
        f.refuse_503 = true;
        f.reads_lag = true;
    }
    assert_eq!(close(&d, 10.0).unwrap().status, "unknown");
    w.fake.state.lock().unwrap().reads_lag = false;
    stop_on(&w, 10.0, 62.0, "");
    let mut looks = Looks::new(&w);
    looks.at_with(&old_stops(&w), 0);
    let out = looks.at_with(&old_stops(&w), 10);
    assert_eq!(w.st.kalshi_stops(&["armed"]).unwrap().len(), 1, "{out:?}");
    assert!(out.trouble.is_empty(), "{out:?}");
    assert_eq!(out.tell.len(), 1, "{out:?}");
    assert!(
        out.tell[0].contains(
            "at market: trying to sell (nothing sent yet): Kalshi's positions may be behind"
        ),
        "{out:?}"
    );
    assert_eq!(w.fake.posts().len(), 1);
    looks.at_with(&old_stops(&w), 70);
    assert_eq!(w.fake.posts().len(), 1);
    let out = looks.at_with(&old_stops(&w), 130);
    assert!(out.tell.iter().any(|l| l.contains(": fired:")), "{out:?}");
    assert_eq!(w.fake.posts().last().unwrap()["count"], "10.00");

    let w = world();
    w.fake.hold("KXFED", 10.0);
    let old = new_coid(Site::Demo);
    w.st.kalshi_intent(&store::KalshiIntent {
        site: "demo".into(),
        account: "key:test".into(),
        client_order_id: old.clone(),
        kind: "place".into(),
        product: "prediction".into(),
        ticker: "KXFED".into(),
        action: "sell".into(),
        side: "yes".into(),
        count: 6.0,
        price_cents: Some(59.0),
        opening: false,
        at_risk_cents: 0,
        via: "close".into(),
        request: "{}".into(),
    })
    .unwrap();
    w.st.kalshi_answer(&old, "executed", Some("ord-old"), Some(6.0), "{}")
        .unwrap();
    stop_on(&w, 10.0, 62.0, "");
    let mut looks = Looks::new(&w);
    looks.at(0);
    let out = looks.at(10);
    assert_eq!(w.fake.posts()[0]["count"], "4.00", "{out:?}");
    assert!(w.st.kalshi_stops(&["fired"]).unwrap().is_empty(), "{out:?}");
    assert!(
        out.tell.iter().any(|l| l.contains("4 of 10 sold so far")),
        "{out:?}"
    );
    let out = looks.at(40);
    assert_eq!(w.fake.posts().len(), 1, "{out:?}");
    assert!(line_of(&w).contains("positions may be behind"), "{out:?}");
    looks.at(135);
    let out = looks.at(145);
    assert_eq!(w.fake.posts().last().unwrap()["count"], "6.00", "{out:?}");
    assert_eq!(w.st.kalshi_stops(&["fired"]).unwrap().len(), 1, "{out:?}");
    assert_eq!(w.fake.state.lock().unwrap().positions["KXFED"], 0.0);
}

#[test]
fn a_stops_sale_is_sent_again_only_when_no_order_can_exist_and_never_for_a_stop_taken_away() {
    let w = world();
    w.fake.hold("KXFED", 2.0);
    stop_on(&w, 2.0, 62.0, "");
    let mut looks = Looks::new(&w);
    looks.at(0);
    w.st.refuse_writes_for_tests(true).unwrap();
    looks.at(10);
    w.st.refuse_writes_for_tests(false).unwrap();
    assert!(w.fake.posts().is_empty());
    let out = looks.at(20);
    assert_eq!(w.fake.posts().len(), 1, "{out:?}");
    assert!(out.tell.iter().any(|l| l.contains(": fired:")), "{out:?}");

    let w = world();
    w.fake.hold("KXFED", 2.0);
    stop_on(&w, 2.0, 62.0, "");
    let mut looks = Looks::new(&w);
    looks.at(0);
    w.fake.state.lock().unwrap().reject_orders = true;
    let out = looks.at(10);
    assert!(
        out.tell
            .iter()
            .any(|l| l.contains("trying to sell (1 try): ")),
        "{out:?}"
    );
    w.fake.state.lock().unwrap().reject_orders = false;
    w.fake.market("KXFED", 70.0, 72.0);
    let out = looks.at(20);
    let posts = w.fake.posts();
    assert_eq!(posts.len(), 2, "{out:?}");
    assert_eq!(posts[1]["price"], "0.0100");
    assert!(
        out.tell
            .iter()
            .any(|l| l.contains(": fired after 2 tries:")),
        "{out:?}"
    );

    let w = world();
    w.fake.hold("KXFED", 2.0);
    stop_on(&w, 2.0, 62.0, "");
    let mut looks = Looks::new(&w);
    looks.at(0);
    w.fake.state.lock().unwrap().reject_orders = true;
    looks.at(10);
    w.fake.state.lock().unwrap().reject_orders = false;
    let read_before = w.st.kalshi_stops(&["armed"]).unwrap();
    let id = read_before[0].id;
    assert!(
        w.st.kalshi_stop_move(id, "armed", "cancelled", None, "taken away on the screen")
            .unwrap()
    );
    looks.at_with(&read_before, 20);
    for secs in [30, 60] {
        looks.at(secs);
    }
    assert_eq!(w.fake.posts().len(), 1);
    assert_eq!(w.fake.state.lock().unwrap().positions["KXFED"], 2.0);

    let w = world();
    w.fake.hold("KXFED", 2.0);
    stop_on(&w, 2.0, 62.0, "");
    let mut looks = Looks::new(&w);
    looks.at(0);
    {
        let mut f = w.fake.state.lock().unwrap();
        f.refuse_503 = true;
        f.reads_lag = true;
    }
    let out = looks.at(10);
    assert!(
        out.tell
            .iter()
            .any(|l| l.contains("whether it sold is not known yet")),
        "{out:?}"
    );
    assert!(w.st.kalshi_stops(&["failed"]).unwrap().is_empty());
    for secs in [20, 30] {
        looks.at(secs);
    }
    let out = looks.at(60);
    assert!(out.trouble.is_empty(), "{out:?}");
    assert!(
        out.said
            .iter()
            .any(|l| l.contains("nothing more is sold until it is")),
        "{out:?}"
    );
    assert_eq!(w.fake.posts().len(), 1);
    let out = looks.at(200);
    assert_eq!(w.fake.posts().len(), 1, "{out:?}");
    assert!(
        out.tell.iter().any(|l| l.contains(stops::NEEDS_YOU)),
        "{out:?}"
    );
}

#[test]
fn a_resting_buy_whose_read_by_id_fails_counts_at_what_it_was_checked_for() {
    let w = world();
    let d = w.door(Site::Demo);
    let first = send(&d, &buy(10, 60)).unwrap();
    assert_eq!(first.status, "resting");
    {
        let mut f = w.fake.state.lock().unwrap();
        f.reads_lag = true;
        f.orders_500 = true;
    }
    let fresh = d.fresh("KXFED", day(), "2026-01-01").unwrap();
    let (_, p) = limits::check(&buy(1, 50), &fresh.room(Site::Demo)).unwrap();
    assert_eq!(p.at_risk_now_cents, 600 + limits::fee_cents(10, 60));
    assert!(fresh.resting.iter().all(|o| !o.seen));
}

#[test]
fn a_stop_with_nothing_shown_held_two_minutes_after_its_fill_ends_and_is_told() {
    let w = world();
    let d = w.door(Site::Demo);
    w.fake.state.lock().unwrap().positions_lag = true;
    let t = Ticket {
        stop_cents: Some(55),
        stop_kind: Some(StopKind::Market),
        slippage_cents: Some(1),
        ..buy(4, 63)
    };
    assert_eq!(send(&d, &t).unwrap().status, "executed");
    let mut looks = Looks::new(&w);
    for secs in [0, 60, 115] {
        let out = looks.at(secs);
        assert!(out.tell.is_empty(), "{out:?}");
    }
    assert_eq!(w.st.kalshi_stops(&["armed"]).unwrap().len(), 1);
    let out = looks.at(125);
    assert!(w.st.kalshi_stops(&["armed"]).unwrap().is_empty(), "{out:?}");
    assert_eq!(out.tell.len(), 1, "{out:?}");
    assert!(out.tell[0].contains("ended, nothing held now"), "{out:?}");
}

/// The store as a program started again would find it: a copy of what is on the disk this moment.
fn cut_off(w: &World) -> Store {
    for end in ["", "-wal"] {
        let from = w.root.join(format!("s.db{end}"));
        if from.exists() {
            std::fs::copy(from, w.root.join(format!("cut.db{end}"))).unwrap();
        }
    }
    Store::open(&w.root.join("cut.db")).unwrap()
}

#[test]
fn a_program_that_stops_while_a_buy_is_on_its_way_still_finds_its_stop() {
    for answered in [false, true] {
        let w = world();
        {
            let mut f = w.fake.state.lock().unwrap();
            if answered {
                f.answer_no_counts = true;
                f.delay_ms = 250;
            } else {
                f.write_delay_ms = 500;
            }
        }
        let cut = std::thread::scope(|s| {
            let sending = s
                .spawn(|| send(&w.door(Site::Demo), &buy_with_stop(Side::Yes, 2, 63, 40)).unwrap());
            let began = std::time::Instant::now();
            let cut = loop {
                assert!(began.elapsed().as_secs() < 20);
                std::thread::sleep(std::time::Duration::from_millis(2));
                let now = if answered {
                    w.st.kalshi_orders("demo", "key:test", &[], 1)
                        .unwrap()
                        .first()
                        .is_some_and(|r| r.answered_at.is_some())
                } else {
                    !w.fake.arrivals("POST", "").is_empty()
                };
                if now {
                    break cut_off(&w);
                }
            };
            assert_eq!(sending.join().unwrap().status, "executed");
            cut
        });
        let stops = cut.kalshi_stops(&["armed"]).unwrap();
        assert_eq!(stops.len(), 1, "answered: {answered}: no stop in the store");
        assert_eq!(stops[0].count, 2.0);
        {
            let mut f = w.fake.state.lock().unwrap();
            f.answer_no_counts = false;
            f.delay_ms = 0;
            f.write_delay_ms = 0;
        }
        w.fake.market("KXFED", 38.0, 40.0);
        let w = World { st: cut, ..w };
        let out = look(&w);
        let posts = w.fake.posts();
        assert_eq!(posts.len(), 2, "answered: {answered}: {out:?}");
        assert_eq!(posts[1]["count"], "2.00");
        assert_eq!(w.st.kalshi_stops(&["fired"]).unwrap().len(), 1, "{out:?}");
    }
}

#[test]
fn a_stop_sells_nothing_until_its_buy_is_known_and_ends_when_it_was_never_placed() {
    let w = world();
    w.fake.hold("KXFED", 5.0);
    let d = w.door(Site::Demo);
    {
        let mut f = w.fake.state.lock().unwrap();
        f.refuse_503 = true;
        f.reads_lag = true;
    }
    let s = send(&d, &buy_with_stop(Side::Yes, 4, 63, 40)).unwrap();
    assert_eq!(s.status, "unknown", "{}", s.words);
    w.fake.market("KXFED", 38.0, 40.0);
    let mut looks = Looks::new(&w);
    looks.at(0);
    let out = looks.at(10);
    assert_eq!(
        w.fake.posts().len(),
        1,
        "it sold what its buy never bought: {out:?}"
    );
    assert!(
        out.trouble
            .iter()
            .any(|l| l.contains("hit, NOT sold: its buy's answer is not clear yet")),
        "{out:?}"
    );
    w.fake.state.lock().unwrap().reads_lag = false;
    looks.at(20);
    looks.at(610);
    assert_eq!(w.st.kalshi_stops(&["armed"]).unwrap().len(), 1);
    looks.at(672);
    assert_eq!(row_status(&w, &s.client_order_id), "not_placed");
    let out = looks.at(682);
    assert!(w.st.kalshi_stops(&["armed"]).unwrap().is_empty(), "{out:?}");
    assert_eq!(
        out.tell,
        [
            "Kalshi stop on KXFED YES at 40¢, at market: ended, nothing held now of its own buy, which filled nothing; the 5 YES held there were not bought with it; nothing watches that market"
        ]
    );
    assert_eq!(w.fake.posts().len(), 1);
    assert_eq!(w.fake.state.lock().unwrap().positions["KXFED"], 5.0);
}

#[test]
fn a_buy_that_buys_nothing_leaves_no_stop() {
    let w = world();
    let d = w.door(Site::Demo);
    let t = buy_with_stop(Side::Yes, 2, 63, 40);
    w.fake.state.lock().unwrap().reject_orders = true;
    assert_eq!(send(&d, &t).unwrap().status, "rejected");
    w.fake.state.lock().unwrap().reject_orders = false;
    w.fake.state.lock().unwrap().fill_at_most = Some(0.0);
    let s = send(&d, &t).unwrap();
    assert_eq!(s.status, "canceled", "{}", s.words);
    assert!(!s.words.contains("watched"), "{}", s.words);
    assert!(w.st.kalshi_stops(&[]).unwrap().is_empty());

    // The same order asked for twice leaves the first one's stop alone.
    w.fake.state.lock().unwrap().fill_at_most = None;
    let fresh = d.fresh("KXFED", day(), "2026-01-01").unwrap();
    let (c, _) = limits::check(&t, &fresh.room(Site::Demo)).unwrap();
    let coid = new_coid(Site::Demo);
    assert!(d.place(&c, &coid, "ticket").ok);
    let again = d.place(&c, &coid, "ticket");
    assert!(again.words.contains("sent already"), "{}", again.words);
    assert!(!again.words.contains("watched"), "{}", again.words);
    assert_eq!(w.st.kalshi_stops(&["armed"]).unwrap().len(), 1);
}

#[test]
fn a_buy_filled_in_part_has_its_stop_whatever_kalshi_calls_it() {
    let w = world();
    let d = w.door(Site::Demo);
    {
        let mut f = w.fake.state.lock().unwrap();
        f.create_then_500 = true;
        f.part_fill_canceled = true;
        f.fill_at_most = Some(3.0);
    }
    let s = send(&d, &buy_with_stop(Side::Yes, 5, 63, 40)).unwrap();
    assert_eq!((s.status.as_str(), s.filled), ("canceled", 3.0));
    let stops = w.st.kalshi_stops(&["armed"]).unwrap();
    assert_eq!(stops.len(), 1, "3 held and no stop: {}", s.words);
    assert_eq!(stops[0].count, 3.0);
    assert!(
        s.words.ends_with("; stop 40¢, at market, watched"),
        "{}",
        s.words
    );
    w.fake.market("KXFED", 38.0, 40.0);
    let out = look(&w);
    assert_eq!(w.fake.posts()[1]["count"], "3.00", "{out:?}");
    assert_eq!(w.st.kalshi_stops(&["fired"]).unwrap().len(), 1, "{out:?}");
}

#[test]
fn a_stop_sells_only_what_its_own_buy_filled_not_what_else_is_held_there() {
    let w = world();
    w.fake.hold("KXFED", 5.0);
    let d = w.door(Site::Demo);
    w.fake.state.lock().unwrap().fill_at_most = Some(3.0);
    let s = send(&d, &buy_with_stop(Side::Yes, 10, 63, 40)).unwrap();
    assert_eq!((s.status.as_str(), s.filled), ("executed", 3.0));
    w.fake.state.lock().unwrap().fill_at_most = None;
    w.fake.market("KXFED", 38.0, 40.0);
    let out = look(&w);
    let posts = w.fake.posts();
    assert_eq!(posts.len(), 2, "{out:?}");
    assert_eq!(posts[1]["count"], "3.00", "{out:?}");
    assert_eq!(w.fake.state.lock().unwrap().positions["KXFED"], 5.0);
    let fired = w.st.kalshi_stops(&["fired"]).unwrap();
    assert_eq!((fired.len(), fired[0].count), (1, 3.0), "{out:?}");
}

#[test]
fn a_stop_covers_a_resting_buy_as_far_as_it_has_filled() {
    let w = world();
    w.fake.hold("KXFED", 5.0);
    let d = w.door(Site::Demo);
    let t = Ticket {
        stop_cents: Some(55),
        stop_kind: Some(StopKind::Market),
        ..buy(4, 60)
    };
    let s = send(&d, &t).unwrap();
    assert_eq!(s.status, "resting");
    let id = s.order_id.clone().unwrap();
    w.fake.market("KXFED", 54.0, 56.0);
    let mut looks = Looks::new(&w);
    looks.at(0);
    let out = looks.at(10);
    assert_eq!(w.fake.posts().len(), 1, "none of the 5 is its own: {out:?}");
    set_order(&w, &id, "resting", "2.00");
    {
        let mut f = w.fake.state.lock().unwrap();
        let o = f.orders.iter_mut().find(|o| o["order_id"] == id.as_str());
        o.unwrap()["remaining_count_fp"] = json!("2.00");
        f.positions.insert("KXFED".into(), 7.0);
        // One more fills while the stop cancels the rest of it.
        f.fills_on_cancel = Some(1.0);
    }
    let out = looks.at(20);
    let posts = w.fake.posts();
    assert_eq!(posts.len(), 2, "{out:?}");
    assert_eq!(posts[1]["count"], "2.00", "{out:?}");
    assert!(d.client().resting().unwrap().is_empty());
    assert_eq!(
        w.st.kalshi_stops(&["armed"]).unwrap().len(),
        1,
        "the one that filled last is not watched: {out:?}"
    );
    for secs in [30, 40, 50] {
        looks.at(secs);
    }
    let posts = w.fake.posts();
    assert_eq!(posts.len(), 3);
    assert_eq!(posts[2]["count"], "1.00");
    assert_eq!(w.fake.state.lock().unwrap().positions["KXFED"], 5.0);
    assert_eq!(w.st.kalshi_stops(&["fired"]).unwrap().len(), 1);
}

/// Buys 10 with a stop at 40¢, then 5 more, and sells `by_hand` of them on Positions.
fn two_buys_and_a_hand_sale(w: &World, second_stop: bool, by_hand: f64) {
    let d = w.door(Site::Demo);
    let first = send(&d, &buy_with_stop(Side::Yes, 10, 63, 40)).unwrap();
    assert_eq!(first.filled, 10.0, "{}", first.words);
    let second = if second_stop {
        buy_with_stop(Side::Yes, 5, 63, 40)
    } else {
        Ticket {
            slippage_cents: Some(0),
            ..buy(5, 63)
        }
    };
    assert_eq!(send(&d, &second).unwrap().filled, 5.0);
    if by_hand > 0.0 {
        assert_eq!(close(&d, by_hand).unwrap().filled, by_hand);
    }
    w.fake.market("KXFED", 38.0, 40.0);
}

/// What the stops sold, by the orders sent after the first `skip`.
fn asked(w: &World, skip: usize) -> Vec<String> {
    let posts = w.fake.posts();
    posts[skip..]
        .iter()
        .map(|p| p["count"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn a_stop_never_sells_what_a_later_buy_bought_after_a_sale_by_hand() {
    let w = world();
    two_buys_and_a_hand_sale(&w, false, 8.0);
    let mut looks = Looks::new(&w);
    looks.at(130);
    let out = looks.at(140);
    assert_eq!(asked(&w, 3), ["2.00"], "{out:?}");
    assert_eq!(w.fake.state.lock().unwrap().positions["KXFED"], 5.0);
    assert_eq!(w.st.kalshi_stops(&["fired"]).unwrap().len(), 1, "{out:?}");

    // Each of two stops sells its own: together no more than is held.
    let w = world();
    two_buys_and_a_hand_sale(&w, true, 8.0);
    let mut looks = Looks::new(&w);
    looks.at(130);
    let out = looks.at(140);
    assert_eq!(asked(&w, 3), ["2.00", "5.00"], "{out:?}");
    assert_eq!(w.fake.state.lock().unwrap().positions["KXFED"], 0.0);
    assert_eq!(w.st.kalshi_stops(&["fired"]).unwrap().len(), 2, "{out:?}");
}

#[test]
fn a_stop_whose_own_buy_was_all_sold_by_hand_ends_and_leaves_the_later_buy() {
    let w = world();
    two_buys_and_a_hand_sale(&w, false, 10.0);
    let mut looks = Looks::new(&w);
    // Too soon to be sure: Kalshi's positions may not show the later buy yet.
    looks.at(0);
    looks.at(10);
    assert_eq!(w.st.kalshi_stops(&["armed"]).unwrap().len(), 1);
    let out = looks.at(130);
    looks.at(140);
    assert!(asked(&w, 3).is_empty(), "{out:?}");
    assert_eq!(w.fake.state.lock().unwrap().positions["KXFED"], 5.0);
    let ended = w.st.kalshi_stops(&["cancelled"]).unwrap();
    assert_eq!(ended.len(), 1, "{out:?}");
    assert!(
        ended[0].detail.starts_with(stops::NOTHING_HELD),
        "{}",
        ended[0].detail
    );
    assert!(
        out.tell
            .iter()
            .any(|l| l.contains("the 5 YES held there were bought later")),
        "{out:?}"
    );
}

#[test]
fn a_later_buy_that_is_sold_or_has_not_filled_takes_nothing_from_a_stop() {
    // The later buy's own stop sold it first.
    let w = world();
    let d = w.door(Site::Demo);
    send(&d, &buy_with_stop(Side::Yes, 10, 63, 40)).unwrap();
    send(&d, &buy_with_stop(Side::Yes, 5, 63, 55)).unwrap();
    w.fake.market("KXFED", 50.0, 52.0);
    let mut looks = Looks::new(&w);
    looks.at(0);
    looks.at(10);
    assert_eq!(asked(&w, 2), ["5.00"]);
    w.fake.market("KXFED", 38.0, 40.0);
    looks.at(20);
    let out = looks.at(30);
    assert_eq!(asked(&w, 3), ["10.00"], "{out:?}");

    // One resting, with none of it filled.
    let w = world();
    let d = w.door(Site::Demo);
    send(&d, &buy_with_stop(Side::Yes, 10, 63, 40)).unwrap();
    assert_eq!(send(&d, &buy(5, 30)).unwrap().status, "resting");
    w.fake.market("KXFED", 38.0, 40.0);
    let mut looks = Looks::new(&w);
    looks.at(0);
    let out = looks.at(10);
    assert_eq!(asked(&w, 2), ["10.00"], "{out:?}");
}

#[test]
fn a_later_buy_not_seen_yet_neither_holds_a_stop_up_nor_is_sold_by_it() {
    // Kalshi's positions do not show the later buy yet: the ten there are the stop's own.
    let w = world();
    two_buys_and_a_hand_sale(&w, false, 0.0);
    show(&w, 10.0);
    let mut looks = Looks::new(&w);
    looks.at(0);
    let out = looks.at(10);
    assert_eq!(asked(&w, 2), ["10.00"], "{out:?}");

    // The later buy's answer is not known, and it never got there.
    let w = world();
    let d = w.door(Site::Demo);
    send(&d, &buy_with_stop(Side::Yes, 10, 63, 40)).unwrap();
    let coid = send(&d, &buy(5, 50)).unwrap().client_order_id;
    w.fake
        .state
        .lock()
        .unwrap()
        .orders
        .retain(|o| o["client_order_id"] != coid.as_str());
    w.st.kalshi_answer(&coid, "unknown", None, None, "not read")
        .unwrap();
    w.fake.market("KXFED", 38.0, 40.0);
    let mut looks = Looks::new(&w);
    looks.at(0);
    let out = looks.at(10);
    assert_eq!(asked(&w, 2), ["10.00"], "{out:?}");

    // Seven of the fifteen left, by a sale on Kalshi's own site: five of them are the later buy's.
    let w = world();
    two_buys_and_a_hand_sale(&w, false, 0.0);
    show(&w, 7.0);
    let mut looks = Looks::new(&w);
    looks.at(0);
    let out = looks.at(10);
    assert_eq!(asked(&w, 2), ["2.00"], "{out:?}");
    assert_eq!(w.st.kalshi_stops(&["armed"]).unwrap().len(), 1, "{out:?}");
    looks.at(130);
    assert_eq!(asked(&w, 2), ["2.00"]);
    assert_eq!(w.st.kalshi_stops(&["fired"]).unwrap().len(), 1);
}

const CUT: &str = "jzk-d-cut";

/// A stop on 4 YES at 62¢ that a program which ended there left at its sale.
fn left_at_its_sale(w: &World) -> i64 {
    w.fake.hold("KXFED", 4.0);
    stop_on(w, 4.0, 62.0, "");
    let id = w.st.kalshi_stops(&["armed"]).unwrap()[0].id;
    w.st.kalshi_stop_move(
        id,
        "armed",
        "firing",
        Some(CUT),
        "the bid reached the stop on two readings",
    )
    .unwrap();
    id
}

fn sale_row(w: &World, id: i64, status: &str, filled: f64) {
    w.st.kalshi_intent(&store::KalshiIntent {
        site: "demo".into(),
        account: "key:test".into(),
        client_order_id: CUT.into(),
        kind: "place".into(),
        product: "prediction".into(),
        ticker: "KXFED".into(),
        action: "sell".into(),
        side: "yes".into(),
        count: 4.0,
        price_cents: Some(1.0),
        opening: false,
        at_risk_cents: 0,
        via: "stop".into(),
        request: json!({"held": 4.0, "buys": {}}).to_string(),
    })
    .unwrap();
    w.st.set_mark(
        &format!("kalshi_stop_tries.{id}"),
        Some(&json!([CUT]).to_string()),
    )
    .unwrap();
    if status != "sending" {
        w.st.kalshi_answer(CUT, status, None, Some(filled), "answered")
            .unwrap();
    }
    if filled > 0.0 {
        w.fake.hold("KXFED", 4.0 - filled);
    }
}

#[test]
fn a_stop_caught_at_its_sale_by_a_restart_watches_what_is_left_again() {
    for (sale, left, said) in [
        (None, "4.00", "nothing was sent"),
        (
            Some(("rejected", 0.0)),
            "4.00",
            "its sale was rejected, 0 sold",
        ),
        (
            Some(("not_placed", 0.0)),
            "4.00",
            "its sale was not placed, 0 sold",
        ),
        (
            Some(("canceled", 0.0)),
            "4.00",
            "its sale was canceled, 0 sold",
        ),
        (
            Some(("executed", 1.0)),
            "3.00",
            "its sale was executed, 1 sold",
        ),
    ] {
        let w = world();
        let id = left_at_its_sale(&w);
        if let Some((status, filled)) = sale {
            sale_row(&w, id, status, filled);
        }
        // Past the two minutes in which this program's own sale there holds back another.
        let mut looks = Looks::new(&w);
        let out = looks.at(130);
        assert_eq!(
            w.st.kalshi_stops(&["armed"]).unwrap().len(),
            1,
            "{sale:?}: nothing watches it: {out:?}"
        );
        assert_eq!(out.tell.len(), 1, "{sale:?}: {out:?}");
        assert!(
            out.tell[0].contains(said) && out.tell[0].contains("two new readings"),
            "{sale:?}: {out:?}"
        );
        looks.at(140);
        assert!(w.fake.posts().is_empty(), "{sale:?}: one reading is enough");
        let out = looks.at(150);
        let posts = w.fake.posts();
        assert_eq!(posts.len(), 1, "{sale:?}: {out:?}");
        assert_eq!(posts[0]["count"], left, "{sale:?}: {out:?}");
        assert_eq!(w.st.kalshi_stops(&["fired"]).unwrap().len(), 1, "{out:?}");
        assert_eq!(w.fake.state.lock().unwrap().positions["KXFED"], 0.0);
    }
}

#[test]
fn a_stop_caught_at_a_sale_that_went_never_sends_it_twice() {
    for (reached, marked) in [(true, true), (true, false), (false, true)] {
        let w = world();
        let id = left_at_its_sale(&w);
        {
            let mut f = w.fake.state.lock().unwrap();
            f.reads_lag = true;
            f.create_then_500 = reached;
            f.refuse_503 = !reached;
        }
        let d = w.door(Site::Demo);
        let pos = d.client().open_positions().unwrap().remove(0);
        let c = stops::sale_order(&pos, 4.0, StopSale::Market).unwrap();
        assert_eq!(d.place(&c, CUT, "stop").status, "unknown");
        if marked {
            w.st.set_mark(
                &format!("kalshi_stop_tries.{id}"),
                Some(&json!([CUT]).to_string()),
            )
            .unwrap();
        }
        // Kalshi's positions do not show the sale yet either.
        w.fake.hold("KXFED", 4.0);
        let mut looks = Looks::new(&w);
        let out = looks.at(0);
        assert_eq!(w.st.kalshi_stops(&["armed"]).unwrap().len(), 1, "{out:?}");
        for secs in [10, 20, 40, 60, 80, 100] {
            looks.at(secs);
        }
        assert_eq!(w.fake.posts().len(), 1, "sold twice");
        w.fake.state.lock().unwrap().reads_lag = false;
        if reached {
            let out = looks.at(110);
            assert_eq!(w.st.kalshi_stops(&["fired"]).unwrap().len(), 1, "{out:?}");
        } else {
            let out = looks.at(130);
            assert!(
                out.tell.iter().any(|l| l.contains(stops::NEEDS_YOU)),
                "{out:?}"
            );
        }
        looks.at(300);
        assert_eq!(w.fake.posts().len(), 1, "sold twice");
    }
}

#[test]
fn a_stop_caught_at_a_sale_that_sold_it_all_is_fired() {
    let w = world();
    let id = left_at_its_sale(&w);
    sale_row(&w, id, "executed", 4.0);
    let out = Looks::new(&w).at(0);
    let fired = w.st.kalshi_stops(&["fired"]).unwrap();
    assert_eq!(fired.len(), 1, "{out:?}");
    assert!(stops::sold_kept(&w.st, id).unwrap().starts_with("sold 4"));
    assert!(w.fake.posts().is_empty());
}

#[test]
fn a_stop_caught_at_its_sale_waits_for_a_store_that_cannot_be_read() {
    let w = world();
    left_at_its_sale(&w);
    let mut looks = Looks::new(&w);
    {
        let _u = unreadable(&["a stop's sale"]);
        let out = looks.at(0);
        assert_eq!(w.st.kalshi_stops(&["firing"]).unwrap().len(), 1, "{out:?}");
        assert!(
            out.trouble.iter().any(|l| l.contains("could not be read")),
            "{out:?}"
        );
        assert!(out.tell.is_empty(), "{out:?}");
    }
    looks.at(10);
    assert_eq!(w.st.kalshi_stops(&["armed"]).unwrap().len(), 1);
}

#[test]
fn a_stop_hit_while_the_store_cannot_write_is_said_and_sells_when_it_can_again() {
    let w = world();
    w.fake.hold("KXFED", 4.0);
    stop_on(&w, 4.0, 62.0, "");
    let mut looks = Looks::new(&w);
    looks.at(0);
    let mut watch = stops::Watch::default();
    let mut told = vec![];
    let mut printed = 0;
    w.st.refuse_writes_for_tests(true).unwrap();
    for secs in [10, 20, 30, 40, 50] {
        let out = looks.at(secs);
        assert!(
            out.trouble
                .iter()
                .any(|l| l.contains("hit, NOT sold: this program's store cannot write")),
            "at {secs} nothing is said: {out:?}"
        );
        let now = looks.t0 + chrono::Duration::seconds(secs);
        printed += watch.unsaid(Site::Demo, &out.trouble).len();
        told.extend(watch.note(Site::Demo, &out.trouble, now));
        let shown = watch.trouble(Site::Demo).unwrap();
        assert!(shown.why.contains("hit, NOT sold"), "{shown:?}");
    }
    assert_eq!((told.len(), printed), (1, 1), "{told:?}");
    assert!(w.fake.posts().is_empty());
    w.st.refuse_writes_for_tests(false).unwrap();
    let out = looks.at(60);
    assert!(out.trouble.is_empty(), "{out:?}");
    looks.at(70);
    assert_eq!(w.fake.posts().len(), 1);
    assert_eq!(w.st.kalshi_stops(&["fired"]).unwrap().len(), 1);
}

#[test]
fn a_fill_kalshis_positions_already_show_is_not_counted_twice() {
    let w = world();
    let d = w.door(Site::Demo);
    let now_buy = Ticket {
        slippage_cents: Some(0),
        ..buy(10, 63)
    };
    for n in 1..=5 {
        send(&d, &now_buy).unwrap_or_else(|e| panic!("buy {n}: {e}"));
    }
    let just = || {
        d.fresh("KXFED", day(), "2026-01-01")
            .unwrap()
            .just_filled_cents
    };
    assert_eq!(just(), 0);
    // The next fill is not among them yet: it counts, and only it.
    w.fake.lag(1000);
    send(&d, &now_buy).unwrap();
    assert_eq!(just(), 647);
    w.fake.caught_up();
    assert_eq!(just(), 0);
    w.fake.state.lock().unwrap().positions_lag = true;
    assert_eq!(just(), 6 * 647);
}

#[test]
fn the_event_cap_does_not_count_a_fill_kalshis_positions_already_show_twice() {
    let w = world();
    let d = w.door(Site::Demo);
    cap_event(&w, 2_000);
    let now_buy = Ticket {
        slippage_cents: Some(0),
        ..buy(10, 63)
    };
    for n in 1..=3 {
        send(&d, &now_buy).unwrap_or_else(|e| panic!("buy {n}: {e}"));
    }
}

#[test]
fn a_stop_whose_sale_was_unclear_still_watches_what_its_resting_buy_fills_later() {
    let w = world();
    let d = w.door(Site::Demo);
    let t = Ticket {
        stop_cents: Some(55),
        stop_kind: Some(StopKind::Market),
        ..buy(5, 60)
    };
    let id = send(&d, &t).unwrap().order_id.unwrap();
    let filled = |status: &str, n: f64, held: f64| {
        set_order(&w, &id, status, &format!("{n:.2}"));
        let mut f = w.fake.state.lock().unwrap();
        let o = f.orders.iter_mut().find(|o| o["order_id"] == id.as_str());
        o.unwrap()["remaining_count_fp"] = json!(format!("{:.2}", 5.0 - n));
        f.positions.insert("KXFED".into(), held);
    };
    filled("resting", 2.0, 2.0);
    w.fake.market("KXFED", 54.0, 56.0);
    let mut looks = Looks::new(&w);
    looks.at(0);
    {
        let mut f = w.fake.state.lock().unwrap();
        f.cancels_500 = true;
        f.create_then_500 = true;
        f.reads_lag = true;
    }
    looks.at(10);
    assert_eq!(w.fake.posts().len(), 2);
    {
        let mut f = w.fake.state.lock().unwrap();
        f.cancels_500 = false;
        f.create_then_500 = false;
        f.reads_lag = false;
    }
    let out = looks.at(20);
    assert_eq!(
        w.st.kalshi_stops(&["armed"]).unwrap().len(),
        1,
        "3 of its buy still rest and nothing watches them: {out:?}"
    );
    filled("executed", 5.0, 3.0);
    for secs in [50, 60, 70, 80] {
        looks.at(secs);
    }
    let posts = w.fake.posts();
    assert_eq!(posts.len(), 3);
    assert_eq!(
        (&posts[1]["count"], &posts[2]["count"]),
        (&json!("2.00"), &json!("3.00"))
    );
    assert_eq!(w.st.kalshi_stops(&["fired"]).unwrap().len(), 1);
}

#[test]
fn a_stop_ends_when_nothing_is_held_and_kalshi_never_says_what_its_buy_filled() {
    let w = world();
    let d = w.door(Site::Demo);
    let t = Ticket {
        stop_cents: Some(30),
        stop_kind: Some(StopKind::Market),
        ..buy(2, 40)
    };
    let id = send(&d, &t).unwrap().order_id.unwrap();
    set_order(&w, &id, "canceled", "0.00");
    w.fake.state.lock().unwrap().no_fill_count = true;
    let mut looks = Looks::new(&w);
    looks.at(0);
    assert_eq!(w.st.kalshi_stops(&["armed"]).unwrap().len(), 1);
    looks.at(130);
    let out = looks.at(140);
    assert!(w.st.kalshi_stops(&["armed"]).unwrap().is_empty(), "{out:?}");
}

#[test]
fn a_stop_covers_what_a_take_now_buy_filled_after_kalshis_answer() {
    let w = world();
    let d = w.door(Site::Demo);
    {
        let mut f = w.fake.state.lock().unwrap();
        f.fill_at_most = Some(3.0);
        f.ioc_says_left = true;
        f.orders_500 = true;
    }
    let s = send(&d, &buy_with_stop(Side::Yes, 5, 63, 40)).unwrap();
    assert_eq!((s.status.as_str(), s.filled), ("executed", 3.0));
    assert!(s.words.ends_with("; stop 40¢, at market, watched"));
    {
        let mut f = w.fake.state.lock().unwrap();
        f.fill_at_most = None;
        f.orders_500 = false;
        f.positions.insert("KXFED".into(), 5.0);
    }
    set_order(&w, &s.order_id.clone().unwrap(), "executed", "5.00");
    w.fake.market("KXFED", 38.0, 40.0);
    let out = look(&w);
    assert_eq!(w.fake.posts()[1]["count"], "5.00", "{out:?}");
    assert_eq!(w.st.kalshi_stops(&["fired"]).unwrap().len(), 1, "{out:?}");
}

#[test]
fn a_stop_whose_buy_kalshi_no_longer_lists_is_kept_while_contracts_are_held() {
    let w = world();
    let d = w.door(Site::Demo);
    let t = Ticket {
        stop_cents: Some(30),
        stop_kind: Some(StopKind::Market),
        ..buy(2, 40)
    };
    let s = send(&d, &t).unwrap();
    forget_order(&w, &s.order_id.clone().unwrap());
    w.fake.hold("KXFED", 2.0);
    let mut looks = Looks::new(&w);
    for secs in [0, 61, 130] {
        looks.at(secs);
    }
    assert_eq!(row_status(&w, &s.client_order_id), "canceled");
    let out = looks.at(140);
    assert_eq!(
        w.st.kalshi_stops(&["armed"]).unwrap().len(),
        1,
        "2 held and no stop: {out:?}"
    );
    w.fake.market("KXFED", 29.0, 31.0);
    looks.at(150);
    let out = looks.at(160);
    assert!(
        out.trouble
            .iter()
            .any(|l| l.contains("hit, NOT sold: Kalshi does not say what its buy filled")),
        "{out:?}"
    );
    assert_eq!(w.fake.posts().len(), 1);
    w.fake.state.lock().unwrap().positions.clear();
    let out = looks.at(170);
    assert!(w.st.kalshi_stops(&["armed"]).unwrap().is_empty(), "{out:?}");
}

/// The buy's row as an older version kept it: Kalshi's own answer, never read back.
fn kept_raw(w: &World, s: &crate::door::Sent, filled: f64, answer: serde_json::Value) {
    w.st.kalshi_answer(
        &s.client_order_id,
        "executed",
        s.order_id.as_deref(),
        Some(filled),
        &answer.to_string(),
    )
    .unwrap();
}

#[test]
fn a_buy_an_older_version_kept_with_some_left_keeps_its_stop_for_all_it_bought() {
    for answer in [
        json!({"order_id": "x", "fill_count": "3.00", "remaining_count": "2.00"}),
        json!({"order": {"order_id": "x", "fill_count_fp": "3.00", "remaining_count_fp": "2.00"}}),
        json!({"order_id": "x", "fill_count": "3.00"}),
    ] {
        let w = world();
        let d = w.door(Site::Demo);
        let s = send(&d, &buy_with_stop(Side::Yes, 5, 63, 40)).unwrap();
        assert_eq!(s.filled, 5.0, "{}", s.words);
        kept_raw(&w, &s, 3.0, answer.clone());
        // While its read by id fails, its stop is not cut to the count it has.
        w.fake.state.lock().unwrap().orders_500 = true;
        let mut looks = Looks::new(&w);
        looks.at(0);
        looks.at(10);
        let stops = w.st.kalshi_stops(&["armed"]).unwrap();
        assert_eq!(
            stops[0].count, 5.0,
            "cut to a count not read back: {answer}"
        );
        w.fake.state.lock().unwrap().orders_500 = false;
        w.fake.market("KXFED", 38.0, 40.0);
        looks.at(20);
        let out = looks.at(30);
        let posts = w.fake.posts();
        assert_eq!(posts.len(), 2, "{out:?}");
        assert_eq!(posts[1]["count"], "5.00", "{answer}: {out:?}");
        assert_eq!(w.st.kalshi_stops(&["fired"]).unwrap().len(), 1, "{out:?}");
    }
}

#[test]
fn a_stop_hit_while_its_buys_count_is_not_read_back_sells_what_is_known_and_stays() {
    let w = world();
    let d = w.door(Site::Demo);
    let s = send(&d, &buy_with_stop(Side::Yes, 5, 63, 40)).unwrap();
    let answer = json!({"order_id": "x", "fill_count": "3.00", "remaining_count": "2.00"});
    kept_raw(&w, &s, 3.0, answer);
    w.fake.state.lock().unwrap().orders_500 = true;
    w.fake.market("KXFED", 38.0, 40.0);
    let mut looks = Looks::new(&w);
    looks.at(0);
    let out = looks.at(10);
    let posts = w.fake.posts();
    assert_eq!(posts.len(), 2, "{out:?}");
    assert_eq!(posts[1]["count"], "3.00", "{out:?}");
    assert_eq!(
        w.st.kalshi_stops(&["armed"]).unwrap().len(),
        1,
        "2 of its own may still be held: {out:?}"
    );
    w.fake.state.lock().unwrap().orders_500 = false;
    for secs in [50, 60, 70] {
        looks.at(secs);
    }
    let posts = w.fake.posts();
    assert_eq!(posts.len(), 3);
    assert_eq!(posts[2]["count"], "2.00");
    assert_eq!(w.st.kalshi_stops(&["fired"]).unwrap().len(), 1);
}

#[test]
fn a_take_now_buy_read_back_as_bought_nothing_leaves_no_stop_though_its_answer_showed_some_left() {
    let w = world();
    let d = w.door(Site::Demo);
    {
        let mut f = w.fake.state.lock().unwrap();
        f.fill_at_most = Some(0.0);
        f.ioc_says_left = true;
    }
    let s = send(&d, &buy_with_stop(Side::Yes, 2, 63, 40)).unwrap();
    assert_eq!(s.status, "canceled", "{}", s.words);
    assert!(!s.words.contains("watched"), "{}", s.words);
    assert!(w.st.kalshi_stops(&[]).unwrap().is_empty());
}

#[test]
fn a_buy_whose_count_is_read_back_after_a_sale_never_makes_room_for_that_sale_again() {
    let w = world();
    let d = w.door(Site::Demo);
    {
        let mut f = w.fake.state.lock().unwrap();
        f.fill_at_most = Some(3.0);
        f.ioc_says_left = true;
        f.orders_500 = true;
    }
    let s = send(&d, &buy_with_stop(Side::Yes, 5, 63, 40)).unwrap();
    assert_eq!((s.status.as_str(), s.filled), ("executed", 3.0));
    {
        let mut f = w.fake.state.lock().unwrap();
        f.fill_at_most = None;
        f.orders_500 = false;
    }
    set_order(&w, &s.order_id.clone().unwrap(), "executed", "5.00");
    show(&w, 5.0);
    assert_eq!(close(&d, 5.0).unwrap().filled, 5.0);
    // Kalshi's positions do not show the sale yet, and the look reads the buy's count.
    show(&w, 5.0);
    Looks::new(&w).at(0);
    let row = w.st.kalshi_order(&s.client_order_id).unwrap().unwrap();
    assert_eq!(row.filled, 5.0);
    let shown = d.client().open_positions().unwrap().remove(0);
    assert_eq!(
        d.sale_room(&shown, chrono::Utc::now()).unwrap().yes,
        0.0,
        "the 5 sold would be sold again"
    );
}

/// A resting buy of 10 at 40¢ with a stop at 30¢, 4 of it filled as far as its row says, that
/// Kalshi's order reads then do not know any more; `held` is what its positions show.
fn gone_after_a_part(w: &World, held: f64) -> (Looks<'_>, crate::door::Sent, String) {
    let t = Ticket {
        stop_cents: Some(30),
        stop_kind: Some(StopKind::Market),
        ..buy(10, 40)
    };
    let s = send(&w.door(Site::Demo), &t).unwrap();
    let id = s.order_id.clone().unwrap();
    set_order(w, &id, "resting", "4.00");
    {
        let mut f = w.fake.state.lock().unwrap();
        let o = f.orders.iter_mut().find(|o| o["order_id"] == id.as_str());
        o.unwrap()["remaining_count_fp"] = json!("6.00");
    }
    show(w, 4.0);
    let mut looks = Looks::new(w);
    looks.at(0);
    forget_order(w, &id);
    show(w, held);
    for secs in [10, 71, 140] {
        looks.at(secs);
    }
    assert_eq!(row_status(w, &s.client_order_id), "canceled");
    (looks, s, id)
}

fn own_fill(w: &World, id: &str, n: f64) {
    let mut f = w.fake.state.lock().unwrap();
    let k = f.fills.len();
    f.fills.push(
        json!({"fill_id": format!("own-{k}"), "order_id": id, "ticker": "KXFED",
        "book_side": "bid", "count_fp": format!("{n:.2}"), "yes_price_dollars": "0.4000",
        "fee_cost": "0.0200", "created_time": chrono::Utc::now().to_rfc3339()}),
    );
}

fn count_of(w: &World, s: &crate::door::Sent) -> f64 {
    let row = w.st.kalshi_order(&s.client_order_id);
    row.unwrap().unwrap().filled
}

#[test]
fn a_buy_kalshi_no_longer_lists_has_its_stop_for_all_its_fills_say_it_bought() {
    let w = world();
    let (mut looks, s, id) = gone_after_a_part(&w, 7.0);
    // Another order's fill there is not its own.
    own_fill(&w, "someone-else", 9.0);
    own_fill(&w, &id, 4.0);
    // The store dates the row by the machine's clock, which still stands at the first look.
    looks.at(50);
    let stop = |w: &World| w.st.kalshi_stops(&["armed"]).unwrap()[0].count;
    assert_eq!(stop(&w), 10.0, "one listed late would have no stop");
    own_fill(&w, &id, 3.0);
    looks.at(60);
    assert_eq!(count_of(&w, &s), 7.0);
    looks.at(300);
    assert_eq!(stop(&w), 7.0, "its count is settled two minutes on");
    w.fake.market("KXFED", 29.0, 31.0);
    looks.at(310);
    let out = looks.at(320);
    let posts = w.fake.posts();
    assert_eq!(posts.len(), 2, "{out:?}");
    assert_eq!(posts[1]["count"], "7.00", "{out:?}");
    assert_eq!(w.st.kalshi_stops(&["fired"]).unwrap().len(), 1, "{out:?}");
}

#[test]
fn a_stop_hit_before_kalshis_fills_can_be_read_sells_what_is_known_and_stays_for_the_rest() {
    let w = world();
    let (mut looks, _, id) = gone_after_a_part(&w, 7.0);
    own_fill(&w, &id, 7.0);
    w.fake.state.lock().unwrap().fills_500 = true;
    w.fake.market("KXFED", 29.0, 31.0);
    looks.at(300);
    let out = looks.at(310);
    let posts = w.fake.posts();
    assert_eq!(posts.len(), 2, "{out:?}");
    assert_eq!(posts[1]["count"], "4.00", "{out:?}");
    assert_eq!(
        w.st.kalshi_stops(&["armed"]).unwrap().len(),
        1,
        "3 of its own are held and nothing watches them: {out:?}"
    );
    w.fake.state.lock().unwrap().fills_500 = false;
    for secs in [350, 360, 370] {
        looks.at(secs);
    }
    let posts = w.fake.posts();
    assert_eq!(posts.len(), 3);
    assert_eq!(posts[2]["count"], "3.00");
}

#[test]
fn a_count_raised_by_kalshis_fills_never_makes_room_for_a_sale_made_before() {
    let w = world();
    let (mut looks, s, id) = gone_after_a_part(&w, 7.0);
    let d = w.door(Site::Demo);
    assert_eq!(close(&d, 7.0).unwrap().filled, 7.0);
    // Kalshi's positions do not show the sale yet, and the look reads the buy's fills.
    show(&w, 7.0);
    own_fill(&w, &id, 7.0);
    looks.at(150);
    assert_eq!(count_of(&w, &s), 7.0);
    let shown = d.client().open_positions().unwrap().remove(0);
    assert_eq!(
        d.sale_room(&shown, chrono::Utc::now()).unwrap().yes,
        0.0,
        "the 7 sold would be sold again"
    );
}
