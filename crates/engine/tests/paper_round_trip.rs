use std::path::Path;
use std::sync::Arc;

use alerts::FakeMessenger;
use broker::{LinkConfig, OrderKind};
use engine::{Engine, Intent, OrderPort, Outcome, calendar, start_link};
use station_core::{Limits, Mode, ModeAutonomy, Settings, Side, SkipReason};
use store::Store;

#[tokio::test]
#[ignore = "needs the paper Gateway and the market open"]
async fn paper_round_trip() {
    round_trip("p2test", false).await;
}

#[tokio::test]
#[ignore = "needs the paper Gateway and the market open"]
async fn paper_round_trip_with_stop() {
    round_trip("p2stop", true).await;
}

async fn round_trip(strategy: &'static str, with_stop: bool) {
    let now = chrono::Utc::now();
    assert!(
        calendar::is_open(now),
        "the market is closed: this test needs it open"
    );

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
    settings.system.paper_money.insert(strategy.into(), 1000.0);
    settings.system.limits.insert(
        strategy.into(),
        Limits {
            per_order: 1000.0,
            per_day: 2000.0,
        },
    );
    let version = station_core::version_id(&serde_json_value(strategy));

    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(&dir.path().join("station.db")).unwrap());
    let port = start_link(LinkConfig::from_env(&settings.env, Mode::Paper));
    let msgs = Arc::new(FakeMessenger::new(0));
    let engine = Engine::new(
        &settings,
        &switch,
        store.clone(),
        port,
        msgs,
        Arc::new(chrono::Utc::now),
    )
    .unwrap();

    let result = body(&engine, &store, &version, strategy, with_stop).await;

    let open = engine.port().open_orders().await.unwrap_or_default();
    for o in open
        .iter()
        .filter(|o| o.order_ref.starts_with(strategy) && o.is_working())
    {
        println!("cleanup: cancelling {} ({})", o.order_id, o.order_ref);
        let _ = engine.port().cancel_order(o.order_id).await;
    }
    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    let left: Vec<_> = engine
        .port()
        .open_orders()
        .await
        .unwrap()
        .into_iter()
        .filter(|o| o.order_ref.starts_with(strategy) && o.is_working())
        .collect();
    println!(
        "working orders of {strategy} left at the broker: {}",
        left.len()
    );
    assert!(left.is_empty(), "{left:?}");
    result.unwrap();
}

fn serde_json_value(s: &str) -> serde_json::Value {
    serde_json::json!({ "strategy": s, "test": "pack prompt 2 round trip" })
}

async fn body(
    engine: &Engine<engine::LinkPort, Arc<FakeMessenger>>,
    store: &Store,
    version: &str,
    strategy: &str,
    with_stop: bool,
) -> Result<(), String> {
    let key = engine.claim(strategy).map_err(|e| e.to_string())?;
    let account = engine.port().account().await.map_err(|e| e.to_string())?;
    println!("account {} (paper)", station_core::live::mask(&account));
    let limit = match engine.port().broker.daily_bars("QQQM", 10).await {
        Ok(bars) if !bars.is_empty() => {
            let close = bars[bars.len() - 1].close;
            println!("QQQM last close {close:.2}");
            (close * 0.95 * 100.0).round() / 100.0
        }
        other => {
            println!("no QQQM close ({:?}); using a fixed limit", other.err());
            150.0
        }
    };
    println!("limit {limit:.2}");

    let intent = Intent {
        strategy: strategy.into(),
        version: version.into(),
        symbol: "QQQM".into(),
        side: Side::Buy,
        shares: 1,
        kind: OrderKind::Limit(limit),
        est_price: limit,
        stop: with_stop.then(|| (limit * 0.9 * 100.0).round() / 100.0),
        sleeve: false,
        slot: None,
    };
    let out = engine
        .submit(&key, &intent)
        .await
        .map_err(|e| e.to_string())?;
    println!("submit: {out:?}");
    let Outcome::Sent {
        order_ref,
        broker_order_id,
        status,
    } = out
    else {
        return Err(format!("not sent: {out:?}"));
    };
    if status != "working" {
        return Err(format!("status {status}"));
    }

    let row = store
        .order_by_ref(Mode::Paper, &order_ref)
        .map_err(|e| e.to_string())?
        .ok_or("order not in the store")?;
    println!(
        "store: {} {} {} {} {} x{} status={} broker id={:?} version={}",
        row.strategy,
        row.mode,
        row.order_ref,
        row.side,
        row.symbol,
        row.shares,
        row.status,
        row.broker_order_id,
        row.version
    );
    if row.broker_order_id != Some(broker_order_id as i64)
        || row.strategy != strategy
        || row.version != version
    {
        return Err("store row does not match".into());
    }
    let open = engine
        .port()
        .open_orders()
        .await
        .map_err(|e| e.to_string())?;
    let at_broker = open
        .iter()
        .find(|o| o.order_ref == order_ref)
        .ok_or("not in the broker's open orders")?;
    println!(
        "broker: order {} {} ref '{}'",
        at_broker.order_id, at_broker.status, at_broker.order_ref
    );
    if with_stop {
        let stop_ref = format!("{order_ref}-STOP");
        let child = open
            .iter()
            .find(|o| o.order_ref == stop_ref)
            .ok_or("the stop is not in the broker's open orders")?;
        println!(
            "broker: stop {} {} {} {} parent {} ref '{}'",
            child.order_id,
            child.side,
            child.order_type,
            child.status,
            child.parent_id,
            child.order_ref
        );
        if child.parent_id != at_broker.order_id || child.side != "SELL" {
            return Err("the stop is not a SELL child of the order".into());
        }
        let srow = store
            .order_by_ref(Mode::Paper, &stop_ref)
            .map_err(|e| e.to_string())?
            .ok_or("stop not in the store")?;
        println!(
            "store: stop status={} parent_ref={:?}",
            srow.status, srow.parent_ref
        );
    }

    let answer = engine.cancel(&order_ref).await.map_err(|e| e.to_string())?;
    println!("cancel: {answer}");
    let row = store
        .order_by_ref(Mode::Paper, &order_ref)
        .unwrap()
        .unwrap();
    println!("store after cancel: status={}", row.status);
    if row.status != "cancelled" {
        return Err(format!("store status {}", row.status));
    }
    if with_stop {
        let srow = store
            .order_by_ref(Mode::Paper, &format!("{order_ref}-STOP"))
            .unwrap()
            .unwrap();
        println!("store after cancel: stop status={}", srow.status);
        if srow.status != "cancelled" {
            return Err(format!("stop store status {}", srow.status));
        }
    }

    let again = engine
        .submit(&key, &intent)
        .await
        .map_err(|e| e.to_string())?;
    println!("same order again: {again:?}");
    match again {
        Outcome::Skipped {
            reason: SkipReason::WorkingOrder,
            ..
        } => {}
        other => return Err(format!("the repeat was not refused: {other:?}")),
    }
    let (fills, updated) = engine.sync().await.map_err(|e| e.to_string())?;
    println!("sync: {fills} fills booked, {updated} orders updated");
    Ok(())
}
