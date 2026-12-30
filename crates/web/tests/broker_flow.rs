use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use alerts::FakeMessenger;
use axum::Json;
use axum::response::IntoResponse;
use chrono::NaiveDate;
use engine::calendar;
use engine::sessions::Session;
use serde_json::{Value, json};
use store::{FuturesCap, Store};
use web::broker::{
    Account, Answer, Asset, Broker, CancelOutcome, Caps, Cleared, Contracts, Flow, FlowState,
    Found, Held, HoldStore, Instrument, Mode, NewOrder, Order, OrderRow, Placed, Position,
    PreviewBody, QuoteFuture, Refusal, RemoteOrder, Routes, SendBody, Side, Taken,
};

#[path = "common/world.rs"]
#[allow(dead_code)]
mod common;
use common::Port;

type TestApp = common::App;

static FLOW: Flow = Flow {
    id: "fake",
    name: "Fake",
    paper_name: "Fake paper",
    live_name: "Fake LIVE",
    client_prefix: |_| "fk-",
    table: |_| "fake_orders",
    risk_book: |_| store::TicketGuardBook::AlpacaPaper,
    routes: Routes {
        preview: |_| "/fake/preview",
        send: |_| "/fake/send",
        arm: "/fake/arm",
        cancel: |_| "/fake/cancel",
        end: |_| "/fake/end",
    },
    preview_keys: &[],
    arm_json: |_| Value::Null,
    crypto_tif: |_| "day",
};

#[derive(Default)]
struct FakeBroker {
    shorts: bool,
    futures: Mutex<Option<FuturesCap>>,
    positions: Mutex<Vec<Position>>,
    open: Mutex<Vec<RemoteOrder>>,
    equity: Mutex<Option<(String, String)>>,
    placed: Mutex<Vec<Order>>,
    dollars: bool,
    places: u32,
    /// None: $100,000.
    buying_power: Mutex<Option<String>>,
    /// What the account read answers instead of the account.
    account_refused: Mutex<Option<Refusal>>,
    account_reads: Mutex<usize>,
}

impl Broker for FakeBroker {
    fn id(&self) -> &'static str {
        "fake"
    }

    fn caps(&self, _mode: Mode) -> Option<Caps> {
        Some(Caps {
            order_types: &["market", "limit"],
            sessions: &[Session::Regular],
            quoted: false,
            shorts: self.shorts,
            futures: *self.futures.lock().unwrap(),
            dollars: self.dollars,
            places: self.places,
            crypto: false,
        })
    }

    fn held(&self, _mode: Mode, _account: Option<&str>) -> Result<Held, String> {
        Err("read in check".into())
    }

    fn quote(&self, _mode: Mode, _i: &Instrument, _side: Side) -> QuoteFuture<'_> {
        Box::pin(async { None })
    }

    fn check(&self, _mode: Mode, _order: &Order, held: &Held) -> Result<(), Refusal> {
        if !held.can_read() {
            return Ok(());
        }
        held.write(|h| {
            h.positions = self.positions.lock().unwrap().clone();
            h.open = self.open.lock().unwrap().clone();
        });
        Ok(())
    }

    fn account(&self, _mode: Mode, _order: &Order, held: &Held) -> Result<(), Refusal> {
        *self.account_reads.lock().unwrap() += 1;
        if let Some(r) = self.account_refused.lock().unwrap().clone() {
            return Err(r);
        }
        let equity = self.equity.lock().unwrap().clone();
        let bp = self.buying_power.lock().unwrap().clone();
        held.write(|h| {
            h.account = Some(Account {
                buying_power: bp.unwrap_or_else(|| "100000".into()),
                equity: equity.as_ref().map(|e| e.0.clone()),
                last_equity: equity.map(|e| e.1),
                ..Default::default()
            });
        });
        Ok(())
    }

    fn place(&self, _mode: Mode, _account: Option<&str>, cleared: Cleared) -> Placed {
        let o = cleared.order().clone();
        self.placed.lock().unwrap().push(o.clone());
        Placed::Accepted(RemoteOrder {
            broker_ref: format!("b-{}", o.client_ref),
            client_ref: o.client_ref,
            symbol: o.symbol,
            side: Some(o.side),
            qty: o.qty,
            filled_qty: "0".into(),
            state: "new".into(),
            ..Default::default()
        })
    }

    fn find(&self, _mode: Mode, _account: Option<&str>, _client_ref: &str) -> Found {
        Found::None
    }

    fn cancel(&self, _m: Mode, _a: Option<&str>, _b: &str, _c: &str) -> CancelOutcome {
        CancelOutcome {
            asked: false,
            words: String::new(),
        }
    }
}

struct FakeRows {
    store: Arc<Store>,
    rows: Mutex<Vec<OrderRow>>,
    broken: AtomicBool,
    /// The LIVE rows cannot be read: a paper Send's look at the other mode fails.
    live_unread: AtomicBool,
    takes: Mutex<Vec<Option<Contracts>>>,
}

impl FakeRows {
    fn set(&self, id: i64, f: impl FnOnce(&mut OrderRow)) {
        if let Some(r) = self.rows.lock().unwrap().iter_mut().find(|r| r.id == id) {
            f(r);
        }
    }
}

impl HoldStore for FakeRows {
    fn on(&self, _mode: Mode) -> bool {
        true
    }

    fn cap(&self) -> anyhow::Result<i64> {
        Ok(5000)
    }

    fn hold(&self, _mode: Mode, o: &NewOrder) -> anyhow::Result<Option<i64>> {
        if self.broken.load(Ordering::SeqCst) {
            anyhow::bail!("the store takes no write");
        }
        let mut rows = self.rows.lock().unwrap();
        let id = rows.len() as i64 + 1;
        rows.push(OrderRow {
            id,
            preview_ref: o.preview_ref.clone(),
            order: o.order.clone(),
            status: "previewed".into(),
            broker_ref: None,
            state: None,
            filled_qty: None,
            filled_avg_price: None,
            answer: None,
            created_at: o.created_at.clone(),
            expires_at: o.expires_at.clone(),
            read_at: None,
            cancel_asked_at: None,
        });
        Ok(Some(id))
    }

    fn arm(&self, _m: Mode, _p: &str, _n: &str, _u: &str) -> anyhow::Result<Option<bool>> {
        Ok(Some(false))
    }

    fn status(
        &self,
        m: Mode,
        preview_ref: &str,
    ) -> anyhow::Result<Option<(String, Option<String>)>> {
        if m == Mode::Live && self.live_unread.load(Ordering::SeqCst) {
            anyhow::bail!("the live rows cannot be read");
        }
        Ok(self
            .rows
            .lock()
            .unwrap()
            .iter()
            .find(|r| r.preview_ref == preview_ref)
            .map(|r| (r.status.clone(), r.answer.clone())))
    }

    fn take(
        &self,
        mode: Mode,
        preview_ref: &str,
        now: &str,
        _cost: Option<i128>,
        contracts: Option<Contracts>,
    ) -> anyhow::Result<Taken> {
        self.takes.lock().unwrap().push(contracts);
        let mut rows = self.rows.lock().unwrap();
        let Some(r) = rows.iter_mut().find(|r| r.preview_ref == preview_ref) else {
            return Ok(Taken::Unknown);
        };
        if r.status != "previewed" {
            return Ok(Taken::Spent(r.status.clone()));
        }
        if r.expires_at.as_str() <= now {
            return Ok(Taken::Expired);
        }
        if let Some(c) = contracts
            && let Some(w) = c.over(self.store.futures_cap("fake", mode.word())?)
        {
            return Ok(Taken::OverContracts(w));
        }
        r.status = "sending".into();
        Ok(Taken::Sending(Box::new(r.clone())))
    }

    fn spend(&self, _m: Mode, preview_ref: &str, words: &str, _at: &str) -> anyhow::Result<bool> {
        let id = self
            .rows
            .lock()
            .unwrap()
            .iter()
            .find(|r| r.preview_ref == preview_ref)
            .map(|r| r.id);
        if let Some(id) = id {
            self.set(id, |r| {
                r.status = "not_sent".into();
                r.answer = Some(words.into());
            });
        }
        Ok(id.is_some())
    }

    fn end(&self, _m: Mode, preview_ref: &str, words: &str, _at: &str) -> anyhow::Result<bool> {
        let id = self
            .rows
            .lock()
            .unwrap()
            .iter()
            .find(|r| r.preview_ref == preview_ref && r.status == "previewed")
            .map(|r| r.id);
        if let Some(id) = id {
            self.set(id, |r| {
                r.status = "ended".into();
                r.answer = Some(words.into());
            });
        }
        Ok(id.is_some())
    }

    fn keep(&self, _m: Mode, id: i64, a: &Answer, _at: &str) -> anyhow::Result<()> {
        self.set(id, |r| {
            r.status = a.status.clone();
            r.broker_ref = a.broker_ref.clone();
            r.state = a.state.clone();
            r.filled_qty = a.filled_qty.clone();
            r.answer = Some(a.words.clone());
        });
        Ok(())
    }

    fn read(
        &self,
        _m: Mode,
        _id: i64,
        _s: &str,
        _f: &str,
        _p: Option<&str>,
        _at: &str,
    ) -> anyhow::Result<()> {
        Ok(())
    }

    fn cancel_asked(&self, _m: Mode, _id: i64, _at: &str) -> anyhow::Result<()> {
        Ok(())
    }

    fn row(&self, _m: Mode, id: i64) -> anyhow::Result<Option<OrderRow>> {
        Ok(self
            .rows
            .lock()
            .unwrap()
            .iter()
            .find(|r| r.id == id)
            .cloned())
    }

    fn with(&self, _m: Mode, status: &str) -> anyhow::Result<Vec<OrderRow>> {
        Ok(self
            .rows
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r.status == status)
            .cloned()
            .collect())
    }

    fn held(&self, _m: Mode, now: &str) -> anyhow::Result<Vec<OrderRow>> {
        Ok(self
            .rows
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r.status == "previewed" && r.expires_at.as_str() > now)
            .cloned()
            .collect())
    }

    fn stopped(&self, _m: Mode, _w: &str, _at: &str) -> anyhow::Result<Vec<OrderRow>> {
        Ok(vec![])
    }

    fn note_listed(&self, _m: Mode, _o: &[RemoteOrder], _s: &[OrderRow], _at: &str) {}
}

const OVER_5_000: &str = "Over $5,000 in one order: check the size.";

struct World {
    app: TestApp,
    store: Arc<Store>,
    broker: Arc<FakeBroker>,
    rows: Arc<FakeRows>,
    state: Arc<FlowState>,
    dir: tempfile::TempDir,
}

fn world(broker: FakeBroker) -> World {
    let dir = tempfile::tempdir().unwrap();
    common::project(dir.path());
    std::fs::write(dir.path().join(".env"), "").unwrap();
    let at = calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 4).unwrap(), 10, 0);
    let clock: engine::Clock = Arc::new(move || at);
    let store = Arc::new(Store::open_in_memory().unwrap());
    let msgs = Arc::new(FakeMessenger::new(1));
    let app = common::app(dir.path(), &store, &Arc::new(Port::default()), &msgs, clock);
    store.set_ticket_guards(true, true, None, None).unwrap();
    let rows = Arc::new(FakeRows {
        store: store.clone(),
        rows: Mutex::new(vec![]),
        broken: AtomicBool::new(false),
        live_unread: AtomicBool::new(false),
        takes: Mutex::new(vec![]),
    });
    World {
        app,
        store,
        broker: Arc::new(broker),
        rows,
        state: Arc::new(FlowState::new(Duration::ZERO)),
        dir,
    }
}

fn pos(symbol: &str, qty: &str) -> Position {
    Position {
        symbol: symbol.into(),
        qty: qty.into(),
        long: !qty.starts_with('-'),
        ..Default::default()
    }
}

fn ticket(symbol: &str, side: &str, qty: &str, stop: Option<&str>) -> PreviewBody {
    PreviewBody {
        symbol: symbol.into(),
        side: side.into(),
        order_type: "limit".into(),
        qty: Some(qty.into()),
        notional: None,
        percent: None,
        limit_price: Some("100".into()),
        session: None,
        stop_price: stop.map(Into::into),
        account_id: None,
        asset: None,
        account_key: None,
        follows_quote: None,
        quote_price: None,
        exit: None,
    }
}

fn future(side: &str, qty: &str, stop: Option<&str>) -> PreviewBody {
    PreviewBody {
        asset: Some("future".into()),
        ..ticket("ESZ6", side, qty, stop)
    }
}

fn pct(
    symbol: &str,
    side: &str,
    order_type: &str,
    percent: &str,
    stop: Option<&str>,
) -> PreviewBody {
    PreviewBody {
        order_type: order_type.into(),
        qty: None,
        percent: Some(percent.into()),
        limit_price: (order_type == "limit").then(|| "100".into()),
        ..ticket(symbol, side, "1", stop)
    }
}

async fn said(r: Result<Json<Value>, web::ApiError>) -> Result<Value, String> {
    match r {
        Ok(Json(v)) => Ok(v),
        Err(e) => {
            let body = e.into_response().into_body();
            let bytes = axum::body::to_bytes(body, usize::MAX).await.unwrap();
            let v: Value = serde_json::from_slice(&bytes).unwrap();
            Err(v["error"].as_str().unwrap_or_default().to_string())
        }
    }
}

fn peer() -> SocketAddr {
    "127.0.0.1:9".parse().unwrap()
}

impl World {
    async fn preview(&self, b: PreviewBody) -> Result<Value, String> {
        said(
            web::broker::preview(
                &self.app,
                &FLOW,
                self.broker.clone(),
                self.rows.clone(),
                Mode::Paper,
                peer(),
                b,
                true,
            )
            .await,
        )
        .await
    }

    async fn send(&self, preview: &Value) -> Result<Value, String> {
        let preview_ref = preview["ref"].as_str().unwrap().to_string();
        said(
            web::broker::send(
                &self.app,
                &FLOW,
                self.state.clone(),
                self.broker.clone(),
                self.rows.clone(),
                Mode::Paper,
                peer(),
                SendBody { preview_ref },
            )
            .await,
        )
        .await
    }

    fn trip_daily_loss(&self) {
        *self.broker.equity.lock().unwrap() = Some(("9000".into(), "10000".into()));
        self.store
            .set_ticket_guard_risk(&store::TicketGuardRiskInput {
                daily_loss_on: true,
                daily_loss_dollars: Some("500"),
                ..Default::default()
            })
            .unwrap();
    }
}

#[tokio::test]
async fn an_opening_short_meets_every_guard() {
    let w = world(FakeBroker {
        shorts: true,
        ..Default::default()
    });
    let e = w
        .preview(ticket("AAA", "sell", "10", None))
        .await
        .unwrap_err();
    assert!(e.contains("SELL requires a stop price"), "{e}");
    let e = w
        .preview(ticket("AAA", "sell", "10", Some("95")))
        .await
        .unwrap_err();
    assert!(e.contains("SELL stop must be above the entry price"), "{e}");
    *w.broker.buying_power.lock().unwrap() = Some("5999".into());
    let e = w
        .preview(ticket("AAA", "sell", "60", Some("105")))
        .await
        .unwrap_err();
    assert!(
        e.contains("This SELL comes to $6,000.00: over the cap of $5,999.00 (the paper account's buying power)"),
        "{e}"
    );
    *w.broker.buying_power.lock().unwrap() = None;
    w.trip_daily_loss();
    let e = w
        .preview(ticket("AAA", "sell", "10", Some("105")))
        .await
        .unwrap_err();
    assert!(e.contains("daily loss lockout"), "{e}");
    *w.broker.equity.lock().unwrap() = None;

    // A short added to an existing short opens more: guarded too.
    w.broker.positions.lock().unwrap().push(pos("AAA", "-5"));
    let e = w
        .preview(ticket("AAA", "sell", "1", None))
        .await
        .unwrap_err();
    assert!(e.contains("SELL requires a stop price"), "{e}");

    let p = w
        .preview(ticket("AAA", "sell", "10", Some("105")))
        .await
        .unwrap();
    let s = w.send(&p).await.unwrap();
    assert_eq!(s["status"], "sent", "{s}");
    assert_eq!(w.broker.placed.lock().unwrap().len(), 1);

    // Where the broker cannot short, a sale beyond what is held is refused as before.
    let w = world(FakeBroker::default());
    let e = w
        .preview(ticket("AAA", "sell", "10", Some("105")))
        .await
        .unwrap_err();
    assert!(e.starts_with("Over what is free to sell: 0 held"), "{e}");
}

#[tokio::test]
async fn an_opening_short_over_5_000_is_noted_and_sent() {
    let w = world(FakeBroker {
        shorts: true,
        ..Default::default()
    });
    let p = w
        .preview(ticket("AAA", "sell", "60", Some("105")))
        .await
        .unwrap();
    assert!(p["facts"].to_string().contains(OVER_5_000), "{p}");
    assert_eq!(w.send(&p).await.unwrap()["status"], "sent");
}

#[tokio::test]
async fn an_exit_skips_limits_and_pause_but_not_a_reconcile_halt() {
    let w = world(FakeBroker::default());
    *w.broker.buying_power.lock().unwrap() = Some("5000".into());
    w.broker
        .positions
        .lock()
        .unwrap()
        .extend([pos("AAA", "60"), pos("BBB", "-60")]);
    std::fs::write(w.dir.path().join("PAUSE"), "").unwrap();
    w.trip_daily_loss();

    // The same size opening is held back by the cap and the guards.
    let e = w
        .preview(ticket("CCC", "buy", "60", None))
        .await
        .unwrap_err();
    assert!(e.contains("over the cap"), "{e}");
    let e = w
        .preview(ticket("CCC", "buy", "1", None))
        .await
        .unwrap_err();
    assert!(e.contains("requires a stop price"), "{e}");

    // $6,000 sale of what is held: over the buying power, no stop, daily loss tripped, PAUSE present.
    let p = w.preview(ticket("AAA", "sell", "60", None)).await.unwrap();
    assert!(!p["facts"].to_string().contains(OVER_5_000), "{p}");
    assert_eq!(w.send(&p).await.unwrap()["status"], "sent");

    // A buy that only covers the short: the same.
    let p = w.preview(ticket("BBB", "buy", "60", None)).await.unwrap();
    assert!(
        p["facts"].to_string().contains("Buys back 60 of 60 short"),
        "{p}"
    );
    assert_eq!(w.send(&p).await.unwrap()["status"], "sent");
    assert_eq!(w.rows.takes.lock().unwrap().as_slice(), [None, None]);

    // A buy beyond the short opens a long: guarded.
    let e = w
        .preview(ticket("BBB", "buy", "1", None))
        .await
        .unwrap_err();
    assert!(e.contains("requires a stop price"), "{e}");

    // The shared ticket flow has no reconcile halt; the store-write check still stops an exit.
    w.broker.positions.lock().unwrap().push(pos("DDD", "5"));
    w.rows.broken.store(true, Ordering::SeqCst);
    let e = w
        .preview(ticket("DDD", "sell", "5", None))
        .await
        .unwrap_err();
    assert!(e.contains("the store takes no write"), "{e}");
}

#[tokio::test]
async fn the_contracts_cap_refuses_at_preview_and_at_send() {
    let w = world(FakeBroker {
        futures: Mutex::new(Some(FuturesCap::default())),
        ..Default::default()
    });
    w.broker.positions.lock().unwrap().push(pos("ESZ6", "1"));
    let e = w.preview(future("buy", "2", Some("95"))).await.unwrap_err();
    assert!(
        e.contains("2 contracts is over the cap of 1 per order"),
        "{e}"
    );
    let first = w.preview(future("buy", "1", Some("95"))).await.unwrap();
    let e = w.preview(future("buy", "1", Some("95"))).await.unwrap_err();
    assert!(
        e.contains("3 contracts open after it is over the cap of 2 open"),
        "{e}"
    );

    // The cap lowered on the store after the Preview: the take refuses at Send.
    w.store
        .set_futures_cap(
            "fake",
            "paper",
            FuturesCap {
                per_order: 1,
                open: 1,
            },
            "test",
        )
        .unwrap();
    let e = w.send(&first).await.unwrap_err();
    assert!(
        e.contains("2 contracts open after it is over the cap of 1 open"),
        "{e}"
    );
    assert_eq!(
        w.rows.takes.lock().unwrap().as_slice(),
        [Some(Contracts {
            order: 1_000_000_000,
            open_after: 2_000_000_000
        })]
    );
    assert!(w.broker.placed.lock().unwrap().is_empty());

    // Seen by the broker's own caps at Send too.
    w.store
        .set_futures_cap("fake", "paper", FuturesCap::default(), "test")
        .unwrap();
    let p = w.preview(future("buy", "1", Some("95"))).await.unwrap();
    *w.broker.futures.lock().unwrap() = Some(FuturesCap {
        per_order: 1,
        open: 1,
    });
    let e = w.send(&p).await.unwrap_err();
    assert!(
        e.contains("This BUY no longer fits: 2 contracts open"),
        "{e}"
    );
    assert!(w.broker.placed.lock().unwrap().is_empty());

    // A broker that offers no futures takes none.
    let w = world(FakeBroker::default());
    let e = w.preview(future("buy", "1", Some("95"))).await.unwrap_err();
    assert!(e.contains("Fake takes no futures here"), "{e}");
}

#[tokio::test]
async fn an_exit_is_never_stopped_by_the_contracts_cap() {
    let w = world(FakeBroker {
        futures: Mutex::new(Some(FuturesCap::default())),
        ..Default::default()
    });
    w.broker.positions.lock().unwrap().push(pos("ESZ6", "3"));
    let p = w.preview(future("sell", "3", None)).await.unwrap();
    assert_eq!(w.send(&p).await.unwrap()["status"], "sent");
    assert_eq!(w.rows.takes.lock().unwrap().as_slice(), [None]);
    assert_eq!(w.broker.placed.lock().unwrap().len(), 1);
}

fn futures_pos(symbol: &str, qty: &str) -> Position {
    Position {
        asset: Asset::Future,
        ..pos(symbol, qty)
    }
}

fn futures_working(symbol: &str, side: Side, qty: Option<&str>) -> RemoteOrder {
    RemoteOrder {
        broker_ref: format!("b-{symbol}"),
        client_ref: format!("x-{symbol}"),
        symbol: symbol.into(),
        asset: Asset::Future,
        side: Some(side),
        qty: qty.map(Into::into),
        filled_qty: "0".into(),
        state: "new".into(),
        ..Default::default()
    }
}

#[tokio::test]
async fn the_open_contracts_cap_counts_the_whole_account() {
    let w = world(FakeBroker {
        futures: Mutex::new(Some(FuturesCap::default())),
        ..Default::default()
    });
    // A stock position is not a contract.
    w.broker.positions.lock().unwrap().push(pos("NQZ6", "50"));
    w.preview(future("buy", "1", Some("95"))).await.unwrap();

    // Contracts held in another symbol count.
    let w = world(FakeBroker {
        futures: Mutex::new(Some(FuturesCap::default())),
        ..Default::default()
    });
    w.broker
        .positions
        .lock()
        .unwrap()
        .push(futures_pos("NQZ6", "-2"));
    let e = w.preview(future("buy", "1", Some("95"))).await.unwrap_err();
    assert!(
        e.contains("3 contracts open after it is over the cap of 2 open"),
        "{e}"
    );

    // A working futures order in another symbol counts at its worst.
    let w = world(FakeBroker {
        futures: Mutex::new(Some(FuturesCap::default())),
        ..Default::default()
    });
    w.broker
        .open
        .lock()
        .unwrap()
        .push(futures_working("NQZ6", Side::Sell, Some("1")));
    let p = w.preview(future("buy", "1", Some("95"))).await.unwrap();
    w.broker
        .open
        .lock()
        .unwrap()
        .push(futures_working("YMZ6", Side::Buy, Some("1")));
    let e = w.send(&p).await.unwrap_err();
    assert!(
        e.contains("This BUY no longer fits: 3 contracts open after it is over the cap of 2 open"),
        "{e}"
    );
    assert!(w.broker.placed.lock().unwrap().is_empty());

    // One whose contracts are not known leaves the count unknown: refused.
    w.broker.open.lock().unwrap().clear();
    w.broker
        .open
        .lock()
        .unwrap()
        .push(futures_working("NQZ6", Side::Buy, None));
    let e = w.preview(future("buy", "1", Some("95"))).await.unwrap_err();
    assert!(e.contains("contracts in NQZ6 are not known"), "{e}");
}

#[tokio::test]
async fn a_futures_cap_is_clamped_to_zero_and_a_hundred_and_never_stops_an_exit() {
    let w = world(FakeBroker {
        futures: Mutex::new(Some(FuturesCap {
            per_order: 0,
            open: -4,
        })),
        ..Default::default()
    });
    let e = w.preview(future("buy", "1", Some("95"))).await.unwrap_err();
    assert!(
        e.contains("1 contracts is over the cap of 0 per order"),
        "{e}"
    );
    w.broker
        .positions
        .lock()
        .unwrap()
        .push(futures_pos("ESZ6", "2"));
    let p = w.preview(future("sell", "2", None)).await.unwrap();
    assert_eq!(w.send(&p).await.unwrap()["status"], "sent");

    // A cap below 1 on the store passes nothing at the take either.
    let w = world(FakeBroker {
        futures: Mutex::new(Some(FuturesCap::default())),
        ..Default::default()
    });
    let p = w.preview(future("buy", "1", Some("95"))).await.unwrap();
    w.store
        .set_futures_cap(
            "fake",
            "paper",
            FuturesCap {
                per_order: -1,
                open: 2,
            },
            "test",
        )
        .unwrap();
    let e = w.send(&p).await.unwrap_err();
    assert!(
        e.contains("1 contracts is over the cap of 0 per order"),
        "{e}"
    );
    assert!(w.broker.placed.lock().unwrap().is_empty());

    let w = world(FakeBroker {
        futures: Mutex::new(Some(FuturesCap {
            per_order: 500,
            open: 500,
        })),
        ..Default::default()
    });
    let e = w
        .preview(future("buy", "101", Some("95")))
        .await
        .unwrap_err();
    assert!(
        e.contains("101 contracts is over the cap of 100 per order"),
        "{e}"
    );
}

#[tokio::test]
async fn a_fraction_of_a_contract_is_refused() {
    let w = world(FakeBroker {
        futures: Mutex::new(Some(FuturesCap::default())),
        ..Default::default()
    });
    for q in ["0.5", "1.5"] {
        let e = w.preview(future("buy", q, Some("95"))).await.unwrap_err();
        assert!(e.contains("a futures order is by whole contracts"), "{e}");
    }
    assert!(w.rows.rows.lock().unwrap().is_empty());
}

fn sell_working(symbol: &str, qty: &str) -> RemoteOrder {
    RemoteOrder {
        broker_ref: format!("b-{symbol}"),
        client_ref: format!("other-{symbol}"),
        symbol: symbol.into(),
        side: Some(Side::Sell),
        qty: Some(qty.into()),
        filled_qty: "0".into(),
        state: "new".into(),
        ..Default::default()
    }
}

#[tokio::test]
async fn a_buy_percent_is_that_share_of_buying_power() {
    let w = world(FakeBroker {
        dollars: true,
        ..Default::default()
    });
    let p = w
        .preview(pct("AAA", "buy", "market", "2.5", Some("90")))
        .await
        .unwrap();
    assert!(
        p["facts"]
            .to_string()
            .contains("2.5% of buying power $100,000.00 = $2,500.00"),
        "{p}"
    );
    assert!(
        p["words"]
            .as_str()
            .unwrap()
            .starts_with("BUY $2,500.00 of AAA"),
        "{p}"
    );
    assert_eq!(w.send(&p).await.unwrap()["status"], "sent");
    let o = w.broker.placed.lock().unwrap()[0].clone();
    assert_eq!(
        (o.notional.as_deref(), o.qty.as_deref()),
        (Some("2500"), None)
    );

    // Where a dollar order is not taken: whole shares at the price the Preview reads.
    let w = world(FakeBroker::default());
    let p = w
        .preview(pct("AAA", "buy", "limit", "1", Some("90")))
        .await
        .unwrap();
    assert!(
        p["facts"].to_string().contains(
            "1% of buying power $100,000.00 = $1,000.00 = 10 shares at $100.00 (Fake takes whole shares here)"
        ),
        "{p}"
    );
    assert_eq!(w.send(&p).await.unwrap()["status"], "sent");
    let o = w.broker.placed.lock().unwrap()[0].clone();
    assert_eq!(
        (o.qty.as_deref(), o.notional.as_deref()),
        (Some("10"), None)
    );
}

#[tokio::test]
async fn a_buy_percent_over_5_000_is_noted_like_dollars() {
    let w = world(FakeBroker {
        dollars: true,
        ..Default::default()
    });
    let percent = w
        .preview(pct("AAA", "buy", "market", "10", Some("90")))
        .await
        .unwrap();
    let dollars = w
        .preview(PreviewBody {
            qty: None,
            notional: Some("10000".into()),
            order_type: "market".into(),
            limit_price: None,
            ..ticket("AAA", "buy", "1", Some("90"))
        })
        .await
        .unwrap();
    for p in [percent, dollars] {
        let facts = p["facts"].to_string();
        assert!(facts.contains("Comes to $10,000.00"), "{p}");
        assert!(facts.contains(OVER_5_000), "{p}");
    }
}

#[tokio::test]
async fn a_sell_percent_is_that_share_of_free_shares_rounded_down() {
    let w = world(FakeBroker::default());
    w.broker.positions.lock().unwrap().push(pos("AAA", "10"));
    w.broker.open.lock().unwrap().push(sell_working("AAA", "3"));
    let p = w
        .preview(pct("AAA", "sell", "limit", "50", None))
        .await
        .unwrap();
    assert!(
        p["facts"]
            .to_string()
            .contains("50% of 7 free = 3 shares (3.5 rounded down to what Fake takes)"),
        "{p}"
    );
    assert!(
        p["words"].as_str().unwrap().starts_with("SELL 3 AAA"),
        "{p}"
    );

    // A broker that takes fractions keeps them, to its decimals.
    let w = world(FakeBroker {
        places: 2,
        ..Default::default()
    });
    w.broker.positions.lock().unwrap().push(pos("AAA", "10"));
    let p = w
        .preview(pct("AAA", "sell", "limit", "33.333", None))
        .await
        .unwrap();
    assert!(
        p["facts"]
            .to_string()
            .contains("33.333% of 10 free = 3.33 shares (3.3333 rounded down to what Fake takes)"),
        "{p}"
    );
    assert_eq!(w.send(&p).await.unwrap()["status"], "sent");
    assert_eq!(
        w.broker.placed.lock().unwrap()[0].qty.as_deref(),
        Some("3.33")
    );
}

#[tokio::test]
async fn a_sell_of_100_percent_sells_every_free_share() {
    let w = world(FakeBroker::default());
    w.broker.positions.lock().unwrap().push(pos("AAA", "10"));
    w.preview(ticket("AAA", "sell", "4", None)).await.unwrap();
    let p = w
        .preview(pct("AAA", "sell", "market", "100", None))
        .await
        .unwrap();
    assert!(
        p["facts"]
            .to_string()
            .contains("100% of 6 free = 6 shares\""),
        "{p}"
    );
    assert_eq!(w.send(&p).await.unwrap()["status"], "sent");
    let placed = w.broker.placed.lock().unwrap();
    assert_eq!(placed.len(), 1);
    assert_eq!(placed[0].qty.as_deref(), Some("6"));
}

#[tokio::test]
async fn a_percent_that_rounds_to_nothing_is_refused() {
    let w = world(FakeBroker::default());
    w.broker.positions.lock().unwrap().push(pos("AAA", "1"));
    let e = w
        .preview(pct("AAA", "sell", "limit", "50", None))
        .await
        .unwrap_err();
    assert!(
        e.contains("50% of 1 free shares rounds to nothing to sell"),
        "{e}"
    );
    let e = w
        .preview(pct("BBB", "sell", "limit", "100", None))
        .await
        .unwrap_err();
    assert!(
        e.contains("100% of 0 free shares rounds to nothing to sell"),
        "{e}"
    );
    let e = w
        .preview(pct("AAA", "buy", "limit", "0.05", Some("90")))
        .await
        .unwrap_err();
    assert!(
        e.contains("0.05% of buying power $100,000.00 = $50.00: under one share at $100.00"),
        "{e}"
    );
    assert!(w.rows.rows.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_percent_outside_0_to_100_is_refused() {
    let w = world(FakeBroker {
        dollars: true,
        ..Default::default()
    });
    w.broker.positions.lock().unwrap().push(pos("AAA", "10"));
    for t in ["0", "0.0", "-5", "100.01", "150", "abc"] {
        for side in ["buy", "sell"] {
            let e = w
                .preview(pct("AAA", side, "market", t, Some("90")))
                .await
                .unwrap_err();
            assert!(
                e.contains("A percent is more than 0 and at most 100"),
                "{t} {side}: {e}"
            );
        }
    }
    let e = w
        .preview(PreviewBody {
            percent: Some("10".into()),
            ..ticket("AAA", "sell", "1", None)
        })
        .await
        .unwrap_err();
    assert!(e.contains("Give one size"), "{e}");
    assert!(w.rows.rows.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_percent_buy_without_buying_power_is_refused() {
    for bp in ["", "0", "-50", "n/a"] {
        let w = world(FakeBroker {
            dollars: true,
            buying_power: Mutex::new(Some(bp.into())),
            ..Default::default()
        });
        let e = w
            .preview(pct("AAA", "buy", "market", "10", Some("90")))
            .await
            .unwrap_err();
        assert!(
            e.contains("Fake's buying power did not read: a percent buy needs it"),
            "{bp}: {e}"
        );
        assert!(w.rows.rows.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn a_covering_buy_is_not_held_back_by_the_account_read() {
    for refused in [
        Refusal::Read("timed out".into()),
        Refusal::Rule("Fake says trading is blocked.".into()),
    ] {
        let w = world(FakeBroker::default());
        w.broker.positions.lock().unwrap().push(pos("BBB", "-60"));
        *w.broker.account_refused.lock().unwrap() = Some(refused.clone());
        let p = w.preview(ticket("BBB", "buy", "60", None)).await.unwrap();
        assert!(
            p["facts"].to_string().contains("Buys back 60 of 60 short"),
            "{refused:?} {p}"
        );
        assert_eq!(w.send(&p).await.unwrap()["status"], "sent", "{refused:?}");
        assert_eq!(*w.broker.account_reads.lock().unwrap(), 0, "{refused:?}");
        assert_eq!(w.broker.placed.lock().unwrap().len(), 1, "{refused:?}");
    }
}

#[tokio::test]
async fn an_opening_buy_still_needs_the_account_read() {
    let w = world(FakeBroker::default());
    w.broker.positions.lock().unwrap().push(pos("BBB", "-60"));
    *w.broker.account_refused.lock().unwrap() = Some(Refusal::Read("timed out".into()));
    for b in [
        ticket("CCC", "buy", "1", Some("95")),
        ticket("BBB", "buy", "61", Some("95")),
    ] {
        let e = w.preview(b).await.unwrap_err();
        assert!(
            e.contains("The paper account could not be read: timed out"),
            "{e}"
        );
    }
    *w.broker.account_refused.lock().unwrap() = Some(Refusal::Rule("Fake says no.".into()));
    let e = w
        .preview(ticket("CCC", "buy", "1", Some("95")))
        .await
        .unwrap_err();
    assert_eq!(e, "Fake says no.");
    assert!(w.rows.rows.lock().unwrap().is_empty());

    // At Send: a failed read keeps the Preview, a refusal spends it.
    *w.broker.account_refused.lock().unwrap() = None;
    let p = w
        .preview(ticket("CCC", "buy", "1", Some("95")))
        .await
        .unwrap();
    *w.broker.account_refused.lock().unwrap() = Some(Refusal::Read("timed out".into()));
    let e = w.send(&p).await.unwrap_err();
    assert!(
        e.contains("could not be read: timed out. This Send stopped before Fake was asked; the Preview is still held: send again."),
        "{e}"
    );
    assert_eq!(w.rows.rows.lock().unwrap()[0].status, "previewed");
    *w.broker.account_refused.lock().unwrap() = Some(Refusal::Rule("Fake says no.".into()));
    let e = w.send(&p).await.unwrap_err();
    assert_eq!(e, "Fake says no. Nothing was sent.");
    assert_eq!(w.rows.rows.lock().unwrap()[0].status, "not_sent");
    assert!(w.broker.placed.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_ref_not_here_whose_other_mode_cannot_be_read_is_answered_unknown() {
    let w = world(FakeBroker::default());
    w.rows.live_unread.store(true, Ordering::SeqCst);
    let e = w
        .send(&json!({"ref": "0123456789abcdef"}))
        .await
        .unwrap_err();
    assert_eq!(
        e,
        "No Preview has this ref here: look at the order on the ticket it was made on."
    );
    assert!(!e.to_lowercase().contains("nothing was sent"), "{e}");
    assert!(w.broker.placed.lock().unwrap().is_empty());
}
