use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use alerts::FakeMessenger;
use broker::{LinkConfig, OrderKind, OrderSpec};
use engine::{Engine, Intent, LinkPort, OrderPort, Outcome, calendar, start_link};
use station_core::{Limits, Mode, ModeAutonomy, Settings, Side};
use store::Store;

const START_CASH: f64 = 1000.0;

fn setup(strategy: &str) -> (Engine<LinkPort, Arc<FakeMessenger>>, Arc<Store>, String) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut settings = Settings::load(&root).unwrap();
    let switch = settings.live_switch();
    assert_eq!(switch.mode, Mode::Paper, "this test runs on paper only");
    settings.system.autonomy.insert(
        strategy.into(),
        ModeAutonomy {
            paper: station_core::Autonomy::Auto,
            live: station_core::Autonomy::Alerts,
        },
    );
    settings
        .system
        .paper_money
        .insert(strategy.into(), START_CASH);
    settings.system.limits.insert(
        strategy.into(),
        Limits {
            per_order: START_CASH,
            per_day: 4.0 * START_CASH,
        },
    );
    let version = station_core::version_id(&serde_json::json!({
        "strategy": strategy, "test": "fix2 real fill"
    }));
    let dir = tempfile::tempdir().unwrap().keep();
    let store = Arc::new(Store::open(&dir.join("station.db")).unwrap());
    let port = start_link(LinkConfig::from_env(&settings.env, Mode::Paper));
    let engine = Engine::new(
        &settings,
        &switch,
        store.clone(),
        port,
        Arc::new(FakeMessenger::new(0)),
        Arc::new(chrono::Utc::now),
    )
    .unwrap();
    (engine, store, version)
}

async fn broker_qqqm(engine: &Engine<LinkPort, Arc<FakeMessenger>>) -> f64 {
    engine
        .port()
        .broker
        .positions()
        .await
        .unwrap()
        .iter()
        .filter(|p| p.symbol == "QQQM")
        .map(|p| p.shares)
        .sum()
}

async fn last_price(engine: &Engine<LinkPort, Arc<FakeMessenger>>) -> f64 {
    match engine.port().broker.minute_bars("QQQM").await {
        Ok(b) if !b.is_empty() => {
            let p = b[b.len() - 1].close;
            println!("QQQM last 1-minute close {p:.2} at {}", b[b.len() - 1].time);
            return p;
        }
        other => println!("no 1-minute bars ({:?})", other.err()),
    }
    let b = engine
        .port()
        .broker
        .daily_bars("QQQM", 5)
        .await
        .expect("no QQQM price from the broker");
    let p = b.last().expect("no bars").close;
    println!("QQQM last daily close {p:.2}");
    p
}

async fn sync_until_filled(
    engine: &Engine<LinkPort, Arc<FakeMessenger>>,
    store: &Store,
    order_ref: &str,
) -> Result<(), String> {
    for i in 0..20 {
        let r = engine.sync().await.map_err(|e| e.to_string())?;
        let row = store.order_by_ref(Mode::Paper, order_ref).unwrap().unwrap();
        println!("sync {i}: {r:?}, {order_ref} is {}", row.status);
        if row.status == "filled" {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
    Err(format!(
        "{order_ref} was not booked as filled within a minute"
    ))
}

#[tokio::test]
#[ignore = "needs the paper Gateway and the market open"]
async fn real_fill() {
    assert!(
        calendar::is_open(chrono::Utc::now()),
        "the market is closed: this test needs it open"
    );
    let strategy = format!("fx2fill{}", chrono::Utc::now().format("%H%M%S"));
    let (engine, store, version) = setup(&strategy);
    let account = engine.port().account().await.unwrap();
    println!(
        "strategy {strategy}, account {} (paper)",
        station_core::live::mask(&account)
    );
    let before = broker_qqqm(&engine).await;
    println!("broker QQQM position before: {before}");

    let result = body(&engine, &store, &version, &strategy).await;

    let open = engine.port().open_orders().await.unwrap_or_default();
    for o in open
        .iter()
        .filter(|o| o.order_ref.starts_with(&strategy) && o.is_working())
    {
        println!("cleanup: cancelling {} ({})", o.order_id, o.order_ref);
        let _ = engine.port().cancel_order(o.order_id).await;
    }
    tokio::time::sleep(Duration::from_secs(3)).await;
    let left: Vec<_> = engine
        .port()
        .open_orders()
        .await
        .unwrap()
        .into_iter()
        .filter(|o| o.order_ref.starts_with(&strategy) && o.is_working())
        .collect();
    println!("working orders of {strategy} at the broker: {}", left.len());
    let after = broker_qqqm(&engine).await;
    println!("broker QQQM position after: {after}");
    result.unwrap();
    assert!(left.is_empty(), "{left:?}");
    assert_eq!(
        after, before,
        "the broker's QQQM position did not come back"
    );
}

async fn body(
    engine: &Engine<LinkPort, Arc<FakeMessenger>>,
    store: &Store,
    version: &str,
    strategy: &str,
) -> Result<(), String> {
    let key = engine.claim(strategy).map_err(|e| e.to_string())?;
    let price = last_price(engine).await;
    let round = |p: f64| (p * 100.0).round() / 100.0;

    let buy = Intent {
        strategy: strategy.into(),
        version: version.into(),
        symbol: "QQQM".into(),
        side: Side::Buy,
        shares: 1,
        kind: OrderKind::Limit(round(price * 1.02)),
        est_price: round(price * 1.02),
        stop: None,
        sleeve: false,
        slot: None,
    };
    let out = engine.submit(&key, &buy).await.map_err(|e| e.to_string())?;
    println!("buy: {out:?}");
    let Outcome::Sent { order_ref, .. } = out else {
        return Err(format!("buy not sent: {out:?}"));
    };
    sync_until_filled(engine, store, &order_ref).await?;
    let fills = store.fills(Mode::Paper, &order_ref).unwrap();
    println!("buy fills: {fills:?}");
    if fills.len() != 1 {
        return Err(format!("{} buy fills", fills.len()));
    }
    let f = &fills[0];
    if f.side != Side::Buy || f.order_ref != order_ref || f.shares != 1.0 || f.symbol != "QQQM" {
        return Err("buy fill side, reference, shares or symbol wrong".into());
    }
    if f.commission <= 0.0 {
        return Err(format!("buy commission {}", f.commission));
    }
    let book = store.book(strategy, Mode::Paper).unwrap().unwrap();
    let want = START_CASH - f.price - f.commission;
    println!(
        "book after buy: cash {:.4} (want {want:.4}), position {}",
        book.cash,
        store.position(strategy, Mode::Paper, "QQQM").unwrap()
    );
    if (book.cash - want).abs() > 1e-6 {
        return Err("cash after the buy is wrong".into());
    }
    if store.position(strategy, Mode::Paper, "QQQM").unwrap() != 1.0 {
        return Err("position after the buy is not 1".into());
    }
    let buy_cost = f.price + f.commission;

    let sell = Intent {
        side: Side::Sell,
        kind: OrderKind::Limit(round(price * 0.98)),
        est_price: round(price * 0.98),
        ..buy.clone()
    };
    let out = engine
        .submit(&key, &sell)
        .await
        .map_err(|e| e.to_string())?;
    println!("sell: {out:?}");
    let Outcome::Sent {
        order_ref: sell_ref,
        ..
    } = out
    else {
        return Err(format!("sell not sent: {out:?}"));
    };
    sync_until_filled(engine, store, &sell_ref).await?;
    let fills = store.fills(Mode::Paper, &sell_ref).unwrap();
    println!("sell fills: {fills:?}");
    let s = fills.first().ok_or("no sell fill")?;
    if fills.len() != 1 || s.side != Side::Sell || s.order_ref != sell_ref || s.commission <= 0.0 {
        return Err("sell fill wrong".into());
    }
    let book = store.book(strategy, Mode::Paper).unwrap().unwrap();
    let want = START_CASH - buy_cost + s.price - s.commission;
    let pos = store.position(strategy, Mode::Paper, "QQQM").unwrap();
    println!(
        "book after sell: cash {:.4} (want {want:.4}), position {pos}",
        book.cash
    );
    if (book.cash - want).abs() > 1e-6 || pos != 0.0 {
        return Err("cash or position after the sell is wrong".into());
    }
    let working = store
        .orders_with_status(Mode::Paper, store::WORKING)
        .unwrap();
    println!("orders working in the store: {}", working.len());
    if !working.is_empty() {
        return Err(format!("{working:?}"));
    }
    Ok(())
}

#[tokio::test]
#[ignore = "needs the paper Gateway"]
async fn moo_preview() {
    let (engine, _store, _) = setup("fx2moo");
    let held = engine.port().positions().await.expect("positions");
    println!("paper account positions ({}):", held.len());
    for p in &held {
        println!("  {} {}", p.symbol, p.shares);
    }
    let spec = OrderSpec {
        symbol: "QQQM".into(),
        side: Side::Buy,
        shares: 1,
        kind: OrderKind::MarketOnOpen,
        order_ref: "fx2moo-preview".into(),
        stop: None,
    };
    let p = engine
        .port()
        .preview_order(&spec)
        .await
        .expect("the what-if got no answer");
    println!("what-if of a market-on-open buy of 1 QQQM:");
    println!("  status: {}", p.status);
    println!("  commission: {:?}", p.commission);
    println!("  initial margin change: {:?}", p.initial_margin_change);
    println!("  warning text: {:?}", p.warning);
    println!("  reject reason: {:?}", p.reject_reason);
    println!("  notices ({}):", p.notices.len());
    for n in &p.notices {
        println!("    {n}");
    }
    println!("  passes the engine's preview check: {}", p.ok());
    assert!(
        p.ok(),
        "the broker refused the what-if: {}",
        p.reject_reason
    );
}

#[tokio::test]
#[ignore = "needs the paper Gateway and the market open"]
async fn real_stops() {
    assert!(
        calendar::is_open(chrono::Utc::now()),
        "the market is closed: this test needs it open"
    );
    let strategy = format!("fx2stop{}", chrono::Utc::now().format("%H%M%S"));
    let (engine, store, version) = setup(&strategy);
    let before = broker_qqqm(&engine).await;
    println!("strategy {strategy}; broker QQQM position before: {before}");

    let result = stops_body(&engine, &store, &version, &strategy).await;

    let open = engine.port().open_orders().await.unwrap_or_default();
    for o in open
        .iter()
        .filter(|o| o.order_ref.starts_with(&strategy) && o.is_working())
    {
        println!("cleanup: cancelling {} ({})", o.order_id, o.order_ref);
        let _ = engine.port().cancel_order(o.order_id).await;
    }
    tokio::time::sleep(Duration::from_secs(3)).await;
    let left: Vec<_> = engine
        .port()
        .open_orders()
        .await
        .unwrap()
        .into_iter()
        .filter(|o| o.order_ref.starts_with(&strategy) && o.is_working())
        .collect();
    let after = broker_qqqm(&engine).await;
    println!(
        "working orders of {strategy} at the broker: {}; broker QQQM position after: {after}",
        left.len()
    );
    if after != before {
        println!("cleanup: the share is still held; selling it directly");
    }
    result.unwrap();
    assert!(left.is_empty(), "{left:?}");
    assert_eq!(after, before);
}

async fn broker_stop(
    engine: &Engine<LinkPort, Arc<FakeMessenger>>,
    r: &str,
) -> Option<broker::OpenOrder> {
    engine
        .port()
        .open_orders()
        .await
        .unwrap()
        .into_iter()
        .find(|o| o.order_ref == r && o.is_working())
}

async fn stops_body(
    engine: &Engine<LinkPort, Arc<FakeMessenger>>,
    store: &Store,
    version: &str,
    strategy: &str,
) -> Result<(), String> {
    let key = engine.claim(strategy).map_err(|e| e.to_string())?;
    let price = last_price(engine).await;
    let round = |p: f64| (p * 100.0).round() / 100.0;
    let est = round(price * 1.02);
    let buy = Intent {
        strategy: strategy.into(),
        version: version.into(),
        symbol: "QQQM".into(),
        side: Side::Buy,
        shares: 1,
        kind: OrderKind::Limit(est),
        est_price: est,
        stop: Some(round(est * 0.92)),
        sleeve: false,
        slot: None,
    };
    let out = engine.submit(&key, &buy).await.map_err(|e| e.to_string())?;
    println!("buy with stop: {out:?}");
    let Outcome::Sent { order_ref, .. } = out else {
        return Err(format!("not sent: {out:?}"));
    };
    let child = format!("{order_ref}-STOP");
    sync_until_filled(engine, store, &order_ref).await?;
    let fill = store.fills(Mode::Paper, &order_ref).unwrap()[0].clone();
    let want = round(fill.price * (1.0 - (1.0 - round(est * 0.92) / est)));
    engine.sync().await.map_err(|e| e.to_string())?;
    let row = store.order_by_ref(Mode::Paper, &child).unwrap().unwrap();
    let at = broker_stop(engine, &child)
        .await
        .ok_or("the attached stop is not working at the broker")?;
    println!(
        "fill {:.2}; stop was {:.2} (8% under the estimate {est:.2}); now store {:?} broker {:?} (want {want:.2}), broker parent id {}",
        fill.price,
        round(est * 0.92),
        row.stop_price,
        at.aux_price,
        at.parent_id
    );
    if row.stop_price.map(round) != Some(want) || at.aux_price.map(round) != Some(want) {
        return Err("the attached stop was not re-priced off the fill".into());
    }

    let a = engine.cancel(&child).await.map_err(|e| e.to_string())?;
    println!("cancel attached stop: {a}");
    if a != "cancelled" {
        return Err(format!("attached stop cancel answered {a}"));
    }
    let stop = Intent {
        side: Side::Sell,
        kind: OrderKind::Stop(round(fill.price * 0.90)),
        est_price: round(fill.price * 0.90),
        stop: None,
        ..buy.clone()
    };
    let out = engine
        .submit(&key, &stop)
        .await
        .map_err(|e| e.to_string())?;
    println!("stop on its own: {out:?}");
    let Outcome::Sent {
        order_ref: sref, ..
    } = out
    else {
        return Err(format!("stop not sent: {out:?}"));
    };
    let moved = round(fill.price * 0.85);
    let st = engine
        .modify_stop(&sref, moved)
        .await
        .map_err(|e| e.to_string())?;
    tokio::time::sleep(Duration::from_secs(2)).await;
    let at = broker_stop(engine, &sref)
        .await
        .ok_or("the stop is not working at the broker")?;
    println!(
        "stop moved to {moved:.2}: answer {st}, broker {:?}",
        at.aux_price
    );
    if at.aux_price.map(round) != Some(moved) {
        return Err("the stop's price did not change at the broker".into());
    }

    let sell = Intent {
        side: Side::Sell,
        kind: OrderKind::Limit(round(price * 0.98)),
        est_price: round(price * 0.98),
        stop: None,
        ..buy.clone()
    };
    let out = engine
        .submit(&key, &sell)
        .await
        .map_err(|e| e.to_string())?;
    println!("exit: {out:?}");
    let srow = store.order_by_ref(Mode::Paper, &sref).unwrap().unwrap();
    println!("stop after the exit was sent: {}", srow.status);
    if srow.status != "cancelled" {
        return Err("the stop was not cancelled before the exit".into());
    }
    let Outcome::Sent {
        order_ref: xref, ..
    } = out
    else {
        return Err(format!("exit not sent: {out:?}"));
    };
    sync_until_filled(engine, store, &xref).await?;
    let pos = store.position(strategy, Mode::Paper, "QQQM").unwrap();
    let working = store
        .orders_with_status(Mode::Paper, store::WORKING)
        .unwrap();
    let halts = store.halts(None, Mode::Paper).unwrap();
    println!(
        "position {pos}; working in the store {}; halts {:?}",
        working.len(),
        halts
    );
    if pos != 0.0 || !working.is_empty() || !halts.is_empty() {
        return Err("not flat and clean at the end".into());
    }
    Ok(())
}
