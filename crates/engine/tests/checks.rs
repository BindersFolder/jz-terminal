use std::path::Path;
use std::sync::atomic::Ordering::SeqCst;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use alerts::{APPROVAL, FakeMessenger};
use broker::{
    BrokerError, BrokerExecution, BrokerPosition, BrokerResult, Change, OpenOrder, OrderKind,
    OrderSpec, Placed, Preview,
};
use chrono::{NaiveDate, Utc};
use engine::{Engine, Intent, OrderPort, Outcome, calendar};
use station_core::{Mode, Settings, Side, SkipReason};
use store::Store;

#[derive(Default)]
struct FakePort {
    account: Mutex<Option<BrokerError>>,
    account_id: Mutex<Option<String>>,
    preview_reject: Mutex<Option<String>>,
    preview_error: Mutex<Option<BrokerError>>,
    place_error: Mutex<Option<BrokerError>>,
    previews: AtomicUsize,
    after_preview: Mutex<Option<Arc<std::sync::atomic::AtomicBool>>>,
    placed: Mutex<Vec<OrderSpec>>,
    open: Mutex<Vec<OpenOrder>>,
    execs: Mutex<Vec<BrokerExecution>>,
    completed: Mutex<Vec<OpenOrder>>,
    positions: Mutex<Vec<BrokerPosition>>,
    open_error: Mutex<Option<BrokerError>>,
    cancel_answer: Mutex<Option<String>>,
    modified: Mutex<Vec<Change>>,
    cancels: AtomicUsize,
    modify_error: Mutex<Option<BrokerError>>,
    modify_status: Mutex<Option<String>>,
    modify_answers_id: Mutex<Option<i32>>,
    limits: Mutex<std::collections::BTreeMap<i32, f64>>,
    modify_keeps_price: std::sync::atomic::AtomicBool,
    modify_drops: std::sync::atomic::AtomicBool,
    limits_error: Mutex<Option<BrokerError>>,
    limits_fail_after_modify: std::sync::atomic::AtomicBool,
    next: AtomicUsize,
    land_at_positions: Mutex<Vec<BrokerExecution>>,
    exec_reads: AtomicUsize,
    land_on_read: AtomicUsize,
    positions_reads: AtomicUsize,
    positions_gate: Mutex<Option<Arc<tokio::sync::Notify>>>,
    positions_error: Mutex<Option<BrokerError>>,
    positions_fail_at: std::sync::atomic::AtomicUsize,
    place_status: Mutex<Option<String>>,
    full_after_place: Mutex<Option<Arc<Store>>>,
    hold_next: Mutex<Option<Arc<tokio::sync::Notify>>>,
    quote: Mutex<Option<broker::Quote>>,
}

impl FakePort {
    async fn held(&self) {
        let gate = self.hold_next.lock().unwrap().take();
        if let Some(g) = gate {
            g.notified().await;
        }
    }
}

impl OrderPort for FakePort {
    async fn quote(&self, _symbol: &str) -> BrokerResult<broker::Quote> {
        self.quote
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| BrokerError::Broker("no quotes on this port".into()))
    }
    async fn daily_bars(&self, _symbol: &str, days: u32) -> BrokerResult<Vec<station_core::Bar>> {
        match broker::days_refusal(days) {
            Some(e) => Err(e),
            None => Ok(vec![]),
        }
    }
    async fn adjusted_daily_bars(
        &self,
        _symbol: &str,
        span: broker::BarSpan,
    ) -> BrokerResult<Vec<station_core::Bar>> {
        match broker::span_refusal(span) {
            Some(e) => Err(e),
            None => Ok(vec![]),
        }
    }
    async fn account(&self) -> BrokerResult<String> {
        match self.account.lock().unwrap().clone() {
            Some(e) => Err(e),
            None => Ok(self
                .account_id
                .lock()
                .unwrap()
                .clone()
                .unwrap_or_else(|| "DU0000001".into())),
        }
    }
    async fn preview_order(&self, _spec: &OrderSpec) -> BrokerResult<Preview> {
        self.previews.fetch_add(1, Ordering::SeqCst);
        if let Some(f) = self.after_preview.lock().unwrap().as_ref() {
            f.store(true, Ordering::SeqCst);
        }
        if let Some(e) = self.preview_error.lock().unwrap().clone() {
            return Err(e);
        }
        Ok(Preview {
            status: "PreSubmitted".into(),
            commission: Some(1.0),
            initial_margin_change: None,
            warning: String::new(),
            reject_reason: self
                .preview_reject
                .lock()
                .unwrap()
                .clone()
                .unwrap_or_default(),
            notices: vec![],
        })
    }
    async fn place_order(&self, spec: &OrderSpec) -> BrokerResult<Placed> {
        self.held().await;
        if let Some(e) = self.place_error.lock().unwrap().clone() {
            return Err(e);
        }
        let id = 100 + self.next.fetch_add(2, Ordering::SeqCst) as i32;
        self.placed.lock().unwrap().push(spec.clone());
        if let OrderKind::Limit(p) = spec.kind {
            self.limits.lock().unwrap().insert(id, p);
        }
        if let Some(s) = self.full_after_place.lock().unwrap().as_ref() {
            s.refuse_writes_for_tests(true).unwrap();
        }
        self.open.lock().unwrap().push(OpenOrder {
            order_id: id,
            parent_id: 0,
            order_ref: spec.order_ref.clone(),
            symbol: spec.symbol.clone(),
            side: spec.side.as_str().into(),
            shares: spec.shares as f64,
            order_type: "LMT".into(),
            status: "PreSubmitted".into(),
            aux_price: None,
        });
        if let Some((_, stop_ref)) = &spec.stop {
            self.open.lock().unwrap().push(OpenOrder {
                order_id: id + 1,
                parent_id: id,
                order_ref: stop_ref.clone(),
                symbol: spec.symbol.clone(),
                side: spec.side.opposite().as_str().into(),
                shares: spec.shares as f64,
                order_type: "STP".into(),
                status: "PreSubmitted".into(),
                aux_price: None,
            });
        }
        let status = self
            .place_status
            .lock()
            .unwrap()
            .take()
            .unwrap_or_else(|| "working".into());
        if status == "rejected" {
            self.open.lock().unwrap().retain(|o| o.order_id != id);
        }
        Ok(Placed {
            order_id: id,
            stop_order_id: spec.stop.as_ref().map(|_| id + 1),
            status,
            detail: "PreSubmitted".into(),
        })
    }
    async fn cancel_order(&self, order_id: i32) -> BrokerResult<String> {
        self.cancels.fetch_add(1, SeqCst);
        if let Some(a) = self.cancel_answer.lock().unwrap().clone() {
            return Ok(a);
        }
        self.open.lock().unwrap().retain(|o| o.order_id != order_id);
        Ok("cancelled".into())
    }
    async fn modify_order(&self, change: &Change) -> BrokerResult<Placed> {
        self.held().await;
        self.modified.lock().unwrap().push(change.clone());
        if let Some(e) = self.modify_error.lock().unwrap().clone() {
            return Err(e);
        }
        if self.modify_drops.load(SeqCst) {
            self.open
                .lock()
                .unwrap()
                .retain(|o| o.order_id != change.order_id);
        }
        let status = self.modify_status.lock().unwrap().clone();
        if let OrderKind::Limit(p) = change.spec.kind
            && !self.modify_keeps_price.load(SeqCst)
            && status.as_deref().is_none_or(|s| s == "working")
        {
            self.limits.lock().unwrap().insert(change.order_id, p);
        }
        Ok(Placed {
            order_id: self
                .modify_answers_id
                .lock()
                .unwrap()
                .unwrap_or(change.order_id),
            stop_order_id: None,
            status: self
                .modify_status
                .lock()
                .unwrap()
                .clone()
                .unwrap_or_else(|| "working".into()),
            detail: "PreSubmitted".into(),
        })
    }
    async fn open_orders(&self) -> BrokerResult<Vec<OpenOrder>> {
        if let Some(e) = self.open_error.lock().unwrap().clone() {
            return Err(e);
        }
        Ok(self.open.lock().unwrap().clone())
    }
    async fn open_order_limits(&self) -> BrokerResult<Vec<broker::OpenLimit>> {
        if let Some(e) = self.limits_error.lock().unwrap().clone() {
            return Err(e);
        }
        if self.limits_fail_after_modify.load(SeqCst) && !self.modified.lock().unwrap().is_empty() {
            return Err(BrokerError::Timeout("open orders: no end marker".into()));
        }
        let limits = self.limits.lock().unwrap().clone();
        Ok(self
            .open
            .lock()
            .unwrap()
            .iter()
            .map(|o| broker::OpenLimit {
                order_id: o.order_id,
                order_ref: o.order_ref.clone(),
                status: o.status.clone(),
                limit_price: limits.get(&o.order_id).copied(),
            })
            .collect())
    }
    async fn completed_orders(&self) -> BrokerResult<Vec<OpenOrder>> {
        Ok(self.completed.lock().unwrap().clone())
    }
    async fn executions(&self) -> BrokerResult<Vec<BrokerExecution>> {
        self.exec_reads.fetch_add(1, Ordering::SeqCst);
        Ok(self.execs.lock().unwrap().clone())
    }
    async fn positions(&self) -> BrokerResult<Vec<BrokerPosition>> {
        let n = self.positions_reads.fetch_add(1, SeqCst) + 1;
        let gate = self.positions_gate.lock().unwrap().clone();
        if let Some(g) = gate {
            g.notified().await;
        }
        if let Some(e) = self.positions_error.lock().unwrap().clone() {
            return Err(e);
        }
        if self.positions_fail_at.load(SeqCst) == n {
            return Err(BrokerError::Timeout("no answer".into()));
        }
        let at = self.land_on_read.load(SeqCst);
        if at == 0 || at == n {
            let landed: Vec<_> = self.land_at_positions.lock().unwrap().drain(..).collect();
            self.execs.lock().unwrap().extend(landed);
        }
        Ok(self.positions.lock().unwrap().clone())
    }
}

const SYSTEM: &str = r#"
mode: paper
claude_money: own_book
autonomy:
  bot1: {paper: auto, live: alerts}
  bot1_ai: {paper: alerts, live: alerts}
  claude: {paper: approve, live: alerts}
  lonely: {paper: auto, live: auto}
paper_money: {bot1: 5000, bot1_ai: 5000, claude: 5000, lonely: 1000}
limits:
  bot1: {per_order: 3000, per_day: 4000}
  bot1_ai: {per_order: 3000, per_day: 4000}
  claude: {per_order: 3000, per_day: 4000}
"#;

struct World {
    keys: Mutex<std::collections::BTreeMap<String, Arc<engine::BookKey>>>,
    dir: tempfile::TempDir,
    engine: Engine<Arc<FakePort>, Arc<FakeMessenger>>,
    port: Arc<FakePort>,
    msgs: Arc<FakeMessenger>,
    store: Arc<Store>,
}

fn day() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 11, 27).unwrap()
}

fn world_at(h: u32, m: u32) -> World {
    world_with(h, m, SYSTEM, |_| {})
}

fn world_with(h: u32, m: u32, system: &str, prepare: impl Fn(&Path)) -> World {
    world_on(day(), h, m, system, prepare)
}

fn world_on(d: NaiveDate, h: u32, m: u32, system: &str, prepare: impl Fn(&Path)) -> World {
    let at = calendar::ny_time(d, h, m);
    world_clocked(system, prepare, Arc::new(move || at))
}

fn world_clocked(system: &str, prepare: impl Fn(&Path), clock: engine::Clock) -> World {
    let dir = tempfile::tempdir().unwrap();
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    std::fs::create_dir_all(dir.path().join("config")).unwrap();
    std::fs::write(dir.path().join("config/system.yaml"), system).unwrap();
    prepare(dir.path());
    std::fs::copy(
        project.join("config/research.yaml"),
        dir.path().join("config/research.yaml"),
    )
    .unwrap();
    std::fs::write(
        dir.path().join("config/exclusions.yaml"),
        "items:\n  - {name: \"Companies I keep out\", tickers: [MSFT], \"on\": true}\n",
    )
    .unwrap();
    let settings = Settings::load(dir.path()).unwrap();
    let switch = settings.live_switch();
    let store = Arc::new(Store::open_in_memory().unwrap());
    let port = Arc::new(FakePort::default());
    let msgs = Arc::new(FakeMessenger::new(42));
    let mut engine = Engine::new(
        &settings,
        &switch,
        store.clone(),
        port.clone(),
        msgs.clone(),
        clock,
    )
    .unwrap();
    engine.confirm_after = std::time::Duration::ZERO;
    World {
        keys: Default::default(),
        dir,
        engine,
        port,
        msgs,
        store,
    }
}

impl World {
    async fn submit(&self, i: &Intent) -> anyhow::Result<Outcome> {
        let key = {
            let mut keys = self.keys.lock().unwrap();
            keys.entry(i.strategy.clone())
                .or_insert_with(|| Arc::new(self.engine.claim(&i.strategy).unwrap()))
                .clone()
        };
        self.engine.submit(&key, i).await
    }
}

fn world() -> World {
    world_at(10, 0)
}

fn limit(strategy: &str, symbol: &str, side: Side, shares: u32, price: f64) -> Intent {
    Intent {
        strategy: strategy.into(),
        version: "0123456789abcdef".into(),
        symbol: symbol.into(),
        side,
        shares,
        kind: OrderKind::Limit(price),
        est_price: price,
        stop: None,
        sleeve: false,
        slot: None,
    }
}

fn pos(symbol: &str, shares: f64) -> BrokerPosition {
    BrokerPosition {
        symbol: symbol.into(),
        shares,
        average_cost: 100.0,
        sec_type: "STK".into(),
        currency: "USD".into(),
    }
}

fn buy(shares: u32) -> Intent {
    limit("bot1", "QQQM", Side::Buy, shares, 100.0)
}

fn reason(o: &Outcome) -> SkipReason {
    match o {
        Outcome::Skipped { reason, .. } => *reason,
        other => panic!("expected a skip, got {other:?}"),
    }
}

fn saved_reasons(w: &World, strategy: &str) -> Vec<String> {
    w.store
        .skips(strategy, Mode::Paper)
        .unwrap()
        .into_iter()
        .map(|(_, r, _)| r)
        .collect()
}

fn hold(w: &World, shares: f64) {
    w.store
        .insert_order(&store::NewOrder {
            strategy: "bot1".into(),
            mode: Mode::Paper,
            version: "v".into(),
            order_ref: "seed".into(),
            parent_ref: None,
            session_day: "2026-11-25".into(),
            symbol: "QQQM".into(),
            side: Side::Buy,
            shares,
            order_type: "LMT".into(),
            limit_price: Some(100.0),
            stop_price: None,
            est_price: 100.0,
        })
        .unwrap();
    w.store
        .record_fill(&store::Fill {
            mode: Mode::Paper,
            order_ref: "seed".into(),
            exec_id: "seed-exec".into(),
            symbol: "QQQM".into(),
            side: Side::Buy,
            shares,
            price: 100.0,
            commission: 1.0,
            filled_at: "2026-11-25".into(),
        })
        .unwrap();
}

#[tokio::test]
async fn sends_when_every_check_passes() {
    let w = world();
    let out = w.submit(&buy(3)).await.unwrap();
    let Outcome::Sent {
        order_ref, status, ..
    } = out
    else {
        panic!("{out:?}")
    };
    assert_eq!(order_ref, "bot1-20261127-QQQM-BUY");
    assert_eq!(status, "working");
    let row = w
        .store
        .order_by_ref(Mode::Paper, &order_ref)
        .unwrap()
        .unwrap();
    assert_eq!(
        (row.strategy.as_str(), row.mode, row.version.as_str()),
        ("bot1", Mode::Paper, "0123456789abcdef")
    );
    assert_eq!(row.status, "working");
    assert_eq!(w.port.previews.load(Ordering::SeqCst), 1);
    assert_eq!(w.port.placed.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn check_1_pause() {
    let w = world();
    std::fs::write(w.dir.path().join("PAUSE"), "").unwrap();
    assert_eq!(reason(&w.submit(&buy(1)).await.unwrap()), SkipReason::Pause);
    assert_eq!(saved_reasons(&w, "bot1"), vec!["pause"]);
    assert!(w.port.placed.lock().unwrap().is_empty());
}

#[tokio::test]
async fn check_2_mode_mismatch_account() {
    let w = world();
    *w.port.account.lock().unwrap() = Some(BrokerError::AccountMismatch("U… is not paper".into()));
    assert_eq!(
        reason(&w.submit(&buy(1)).await.unwrap()),
        SkipReason::ModeMismatch
    );
}

#[tokio::test]
async fn the_live_file_and_the_mode_line_change_nothing() {
    let w = world_with(10, 0, &SYSTEM.replace("mode: paper", "mode: live"), |p| {
        std::fs::write(p.join("LIVE"), "U1234567\n").unwrap();
        std::fs::write(p.join(".env"), "IBKR_LIVE_ACCOUNT=U1234567\n").unwrap();
    });
    assert_eq!(w.engine.mode(), Mode::Paper);
    assert!(
        w.msgs.sent().iter().any(|m| m.contains("retired")),
        "{:?}",
        w.msgs.sent()
    );
    for s in ["bot1", "bot1_ai", "claude", "lonely", "me"] {
        assert_eq!(w.engine.strategy_mode(s).unwrap(), Mode::Paper, "{s}");
    }
    assert_eq!(
        w.engine.settings_now().autonomy_for("lonely", Mode::Live),
        station_core::Autonomy::Alerts
    );
    assert!(matches!(
        w.submit(&buy(1)).await.unwrap(),
        Outcome::Sent { .. }
    ));
}

#[tokio::test]
async fn a_position_left_behind_by_a_switch_keeps_its_exits() {
    let w = world();
    hold(&w, 5.0);
    w.engine
        .set_strategy_mode("bot1", Mode::Live, "test")
        .unwrap();
    assert_eq!(
        reason(&w.submit(&buy(1)).await.unwrap()),
        SkipReason::ModeMismatch,
        "no buy on the side it left"
    );
    assert!(matches!(
        w.submit(&limit("bot1", "QQQM", Side::Sell, 5, 100.0))
            .await
            .unwrap(),
        Outcome::Sent { .. }
    ));
    w.engine
        .set_strategy_mode("bot1", Mode::Paper, "test")
        .unwrap();
}

#[tokio::test]
async fn a_strategy_is_sent_only_to_the_gateway_of_its_mode() {
    let w = world();
    let settings = Settings::load(w.dir.path()).unwrap();
    let live_port = Arc::new(FakePort::default());
    *live_port.account_id.lock().unwrap() = Some("U7654321".into());
    let at = calendar::ny_time(day(), 10, 0);
    let mut live = Engine::new(
        &settings,
        &station_core::LiveSwitch {
            mode: Mode::Live,
            mismatch: None,
        },
        w.store.clone(),
        live_port.clone(),
        w.msgs.clone(),
        Arc::new(move || at),
    )
    .unwrap();
    live.confirm_after = std::time::Duration::ZERO;
    let lkey = |s: &str| live.claim(s).unwrap();
    let bot1_live = lkey("bot1");
    let ai_live = lkey("bot1_ai");
    assert_eq!(
        reason(&live.submit(&bot1_live, &buy(1)).await.unwrap()),
        SkipReason::ModeMismatch
    );
    w.engine
        .set_strategy_mode("bot1", Mode::Live, "test")
        .unwrap();
    assert_eq!(w.engine.strategy_mode("bot1").unwrap(), Mode::Live);
    assert_eq!(
        reason(&w.submit(&buy(1)).await.unwrap()),
        SkipReason::ModeMismatch,
        "the paper Gateway never takes a live strategy's order"
    );
    assert_eq!(
        reason(&live.submit(&bot1_live, &buy(1)).await.unwrap()),
        SkipReason::AutonomyAlerts
    );
    assert!(
        w.engine
            .set_live_autonomy("bot1", station_core::Autonomy::Approve, "test")
            .is_err()
    );
    w.engine
        .set_live_autonomy("bot1", station_core::Autonomy::Auto, "test")
        .unwrap();
    assert_eq!(
        w.store.book("bot1", Mode::Live).unwrap().unwrap().money,
        0.0
    );
    assert_eq!(
        reason(&live.submit(&bot1_live, &buy(1)).await.unwrap()),
        SkipReason::NoMoney
    );
    w.engine
        .set_live_book_money("bot1", 2000.0, "test")
        .unwrap();
    assert!(matches!(
        live.submit(&bot1_live, &buy(1)).await.unwrap(),
        Outcome::Sent { .. }
    ));
    assert_eq!(live_port.placed.lock().unwrap().len(), 1);
    assert!(w.port.placed.lock().unwrap().is_empty(), "nothing on paper");
    assert_eq!(
        w.store.live_account().unwrap().unwrap().0,
        "U7654321",
        "the live account first seen is kept"
    );
    assert_eq!(
        reason(
            &live
                .submit(&bot1_live, &limit("bot1", "XLC", Side::Buy, 40, 100.0))
                .await
                .unwrap()
        ),
        SkipReason::OverOrderLimit
    );
    assert_eq!(
        reason(
            &live
                .submit(&ai_live, &limit("bot1_ai", "QQQM", Side::Buy, 1, 100.0))
                .await
                .unwrap()
        ),
        SkipReason::ModeMismatch
    );
    *live_port.account_id.lock().unwrap() = Some("U0000009".into());
    assert_eq!(
        reason(
            &live
                .submit(&bot1_live, &limit("bot1", "XLY", Side::Buy, 1, 100.0))
                .await
                .unwrap()
        ),
        SkipReason::ModeMismatch
    );
    *live_port.account_id.lock().unwrap() = Some("DU1111111".into());
    assert_eq!(
        reason(
            &live
                .submit(&bot1_live, &limit("bot1", "XLY", Side::Buy, 1, 100.0))
                .await
                .unwrap()
        ),
        SkipReason::ModeMismatch
    );
    assert_eq!(live_port.placed.lock().unwrap().len(), 1);
    w.engine
        .set_strategy_mode("bot1", Mode::Paper, "test")
        .unwrap();
    assert!(matches!(
        w.submit(&buy(1)).await.unwrap(),
        Outcome::Sent { .. }
    ));
}

#[tokio::test]
async fn jeszies_own_live_holdings_never_halt_a_live_book() {
    let w = world();
    let settings = Settings::load(w.dir.path()).unwrap();
    let live_port = Arc::new(FakePort::default());
    *live_port.account_id.lock().unwrap() = Some("U7654321".into());
    *live_port.positions.lock().unwrap() = vec![
        BrokerPosition {
            symbol: "AAPL".into(),
            shares: 50.0,
            average_cost: 100.0,
            sec_type: "STK".into(),
            currency: "USD".into(),
        },
        BrokerPosition {
            symbol: "QQQM".into(),
            shares: 7.0,
            average_cost: 100.0,
            sec_type: "STK".into(),
            currency: "USD".into(),
        },
    ];
    let at = calendar::ny_time(day(), 10, 0);
    let live = Engine::new(
        &settings,
        &station_core::LiveSwitch {
            mode: Mode::Live,
            mismatch: None,
        },
        w.store.clone(),
        live_port.clone(),
        w.msgs.clone(),
        Arc::new(move || at),
    )
    .unwrap();
    w.engine
        .set_strategy_mode("bot1", Mode::Live, "test")
        .unwrap();
    live_port.open.lock().unwrap().push(OpenOrder {
        order_id: 9001,
        parent_id: 0,
        order_ref: String::new(),
        symbol: "AAPL".into(),
        side: "SELL".into(),
        shares: 10.0,
        order_type: "LMT".into(),
        status: "Submitted".into(),
        aux_price: None,
    });
    live_port.execs.lock().unwrap().push(BrokerExecution {
        exec_id: "own1".into(),
        order_id: 9002,
        order_ref: String::new(),
        symbol: "QQQM".into(),
        side: Side::Buy,
        shares: 2.0,
        price: 100.0,
        commission: Some(1.0),
        time: day().to_string(),
    });
    live.connect_check().await.unwrap();
    assert!(w.store.halts(None, Mode::Live).unwrap().is_empty());
    assert_eq!(
        live_port.open.lock().unwrap().len(),
        1,
        "Your own working order is left alone"
    );
    assert!(
        w.store
            .query_json("SELECT id FROM fills WHERE mode = 'live'", &[])
            .unwrap()
            .is_empty(),
        "Your own fill is not booked to any book"
    );
    let base = w.store.live_baseline().unwrap().unwrap();
    assert_eq!(base.get("QQQM"), Some(&7.0));
    assert_eq!(base.get("AAPL"), Some(&50.0));
    assert!(
        live_port.placed.lock().unwrap().is_empty(),
        "nothing foreign was touched"
    );
    live.connect_check().await.unwrap();
    assert!(w.store.halts(None, Mode::Live).unwrap().is_empty());
}

#[tokio::test]
async fn paper_with_a_stray_live_file_trades_paper_and_alerts() {
    let w = world_with(10, 0, SYSTEM, |p| {
        std::fs::write(p.join("LIVE"), "U1234567\n").unwrap()
    });
    assert_eq!(w.engine.mode(), Mode::Paper);
    assert!(w.msgs.sent()[0].contains("Live switch mismatch"));
    assert!(matches!(
        w.submit(&buy(1)).await.unwrap(),
        Outcome::Sent { .. }
    ));
}

#[tokio::test]
async fn check_2_mode_mismatch_not_connected() {
    let w = world();
    *w.port.account.lock().unwrap() = Some(BrokerError::NotConnected("down".into()));
    assert_eq!(
        reason(&w.submit(&buy(1)).await.unwrap()),
        SkipReason::ModeMismatch
    );
}

#[tokio::test]
async fn check_3_autonomy_alerts() {
    let w = world();
    let out = w
        .submit(&limit("bot1_ai", "QQQM", Side::Buy, 3, 261.05))
        .await
        .unwrap();
    assert_eq!(reason(&out), SkipReason::AutonomyAlerts);
    let sent = w.msgs.sent();
    assert_eq!(sent.len(), 1);
    assert!(
        sent[0].contains("BUY 3.0000 shares of QQQM = about $783.15"),
        "{}",
        sent[0]
    );
    assert!(w.port.placed.lock().unwrap().is_empty());
}

#[tokio::test]
async fn check_3_awaiting_approval_then_yes_then_no() {
    let w = world();
    let i = limit("claude", "QQQM", Side::Buy, 2, 100.0);
    assert_eq!(
        reason(&w.submit(&i).await.unwrap()),
        SkipReason::AwaitingApproval
    );
    assert_eq!(
        reason(&w.submit(&i).await.unwrap()),
        SkipReason::AwaitingApproval
    );
    assert_eq!(w.msgs.sent().len(), 1, "asks once");
    assert!(w.msgs.sent()[0].contains("Reply YES claude-20261127-QQQM-BUY"));
    w.msgs.push_reply(1, 42, "YES claude-20261127-QQQM-BUY");
    let reader = alerts::ApprovalReader {
        messenger: w.msgs.clone(),
        store: w.store.clone(),
    };
    reader.poll().unwrap();
    assert!(matches!(w.submit(&i).await.unwrap(), Outcome::Sent { .. }));

    let s = limit("claude", "QQQM", Side::Sell, 1, 100.0);
    w.store
        .insert_note(
            "claude",
            Mode::Paper,
            APPROVAL,
            "claude-20261127-QQQM-SELL",
            "NO",
        )
        .unwrap();
    let out = w.submit(&s).await.unwrap();
    assert_eq!(reason(&out), SkipReason::AwaitingApproval);
}

#[tokio::test]
async fn check_4_excluded() {
    let w = world();
    assert_eq!(
        reason(
            &w.submit(&limit("bot1", "MSFT", Side::Buy, 1, 100.0))
                .await
                .unwrap()
        ),
        SkipReason::Excluded
    );
}

#[tokio::test]
async fn check_4_unreadable_checklist_blocks_everything() {
    let w = world();
    std::fs::remove_file(w.dir.path().join("config/exclusions.yaml")).unwrap();
    assert_eq!(
        reason(&w.submit(&buy(1)).await.unwrap()),
        SkipReason::Excluded
    );
}

#[tokio::test]
async fn check_4_checklist_read_at_order_time() {
    let w = world();
    std::fs::write(
        w.dir.path().join("config/exclusions.yaml"),
        "items:\n  - {name: \"new\", tickers: [QQQM], \"on\": true}\n",
    )
    .unwrap();
    assert_eq!(
        reason(&w.submit(&buy(1)).await.unwrap()),
        SkipReason::Excluded
    );
}

#[tokio::test]
async fn check_5_over_order_limit() {
    let w = world();
    assert_eq!(
        reason(&w.submit(&buy(31)).await.unwrap()),
        SkipReason::OverOrderLimit
    );
}

#[tokio::test]
async fn check_5_no_limit_set_refuses() {
    let w = world();
    let out = w
        .submit(&limit("lonely", "QQQM", Side::Buy, 1, 100.0))
        .await
        .unwrap();
    assert_eq!(reason(&out), SkipReason::OverOrderLimit);
    let Outcome::Skipped { detail, .. } = out else {
        unreachable!()
    };
    assert!(detail.contains("no limits set"), "{detail}");
    let mut i = buy(1);
    i.strategy = "stranger".into();
    let out = w.submit(&i).await.unwrap();
    assert_eq!(
        reason(&out),
        SkipReason::AutonomyAlerts,
        "a strategy with no autonomy line is alerts-only"
    );
}

#[tokio::test]
async fn check_5_over_day_limit() {
    let w = world();
    assert!(matches!(
        w.submit(&buy(25)).await.unwrap(),
        Outcome::Sent { .. }
    ));
    let out = w
        .submit(&limit("bot1", "XLC", Side::Buy, 20, 100.0))
        .await
        .unwrap();
    assert_eq!(reason(&out), SkipReason::OverDayLimit);
}

#[tokio::test]
async fn check_6_working_buys_tie_up_money_and_the_day_limit_comes_first() {
    let w = world();
    assert!(matches!(
        w.submit(&buy(29)).await.unwrap(),
        Outcome::Sent { .. }
    ));
    let out = w
        .submit(&limit("bot1", "XLY", Side::Buy, 22, 50.0))
        .await
        .unwrap();
    assert!(matches!(out, Outcome::Sent { .. }), "1,100 fits");
    let out = w
        .submit(&limit("bot1", "GLDM", Side::Buy, 10, 100.0))
        .await
        .unwrap();
    assert_eq!(
        reason(&out),
        SkipReason::OverDayLimit,
        "day limit 4,000 comes before money"
    );
}

#[tokio::test]
async fn check_6_no_money_alone() {
    let w = world();
    hold(&w, 48.0);
    let cash = w.store.book("bot1", Mode::Paper).unwrap().unwrap().cash;
    assert!(cash < 200.0, "the book holds {cash} cash");
    let out = w
        .submit(&limit("bot1", "XLC", Side::Buy, 2, 100.0))
        .await
        .unwrap();
    assert_eq!(reason(&out), SkipReason::NoMoney);
}

#[tokio::test]
async fn check_6_no_shares() {
    let w = world();
    let out = w
        .submit(&limit("bot1", "QQQM", Side::Sell, 1, 100.0))
        .await
        .unwrap();
    assert_eq!(reason(&out), SkipReason::NoShares);
    hold(&w, 5.0);
    let out = w
        .submit(&limit("bot1", "QQQM", Side::Sell, 6, 100.0))
        .await
        .unwrap();
    assert_eq!(reason(&out), SkipReason::NoShares);
}

#[tokio::test]
async fn check_7_working_order_from_an_earlier_day() {
    let w = world();
    w.store
        .insert_order(&store::NewOrder {
            strategy: "bot1".into(),
            mode: Mode::Paper,
            version: "v".into(),
            order_ref: "bot1-20261125-QQQM-BUY".into(),
            parent_ref: None,
            session_day: "2026-11-25".into(),
            symbol: "QQQM".into(),
            side: Side::Buy,
            shares: 1.0,
            order_type: "LMT".into(),
            limit_price: Some(100.0),
            stop_price: None,
            est_price: 100.0,
        })
        .unwrap();
    let out = w.submit(&buy(1)).await.unwrap();
    assert_eq!(reason(&out), SkipReason::WorkingOrder);
    assert_eq!(w.port.previews.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn duplicate_reference_refused_while_working() {
    let w = world();
    assert!(matches!(
        w.submit(&buy(1)).await.unwrap(),
        Outcome::Sent { .. }
    ));
    let out = w.submit(&buy(1)).await.unwrap();
    assert_eq!(reason(&out), SkipReason::WorkingOrder);
    let Outcome::Skipped { detail, .. } = out else {
        unreachable!()
    };
    assert!(
        detail.contains("already used") && detail.contains("working"),
        "{detail}"
    );
    assert_eq!(w.port.placed.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn duplicate_reference_refused_after_cancel() {
    let w = world();
    let Outcome::Sent { order_ref, .. } = w.submit(&buy(1)).await.unwrap() else {
        panic!()
    };
    assert_eq!(
        w.engine.cancel(&w.key("bot1"), &order_ref).await.unwrap(),
        "cancelled"
    );
    assert_eq!(
        w.store
            .order_by_ref(Mode::Paper, &order_ref)
            .unwrap()
            .unwrap()
            .status,
        "cancelled"
    );
    let out = w.submit(&buy(1)).await.unwrap();
    assert_eq!(reason(&out), SkipReason::WorkingOrder);
    let Outcome::Skipped { detail, .. } = out else {
        unreachable!()
    };
    assert!(detail.contains("cancelled"), "{detail}");
    assert_eq!(w.port.placed.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn duplicate_reference_refused_after_fill() {
    let w = world();
    let Outcome::Sent {
        order_ref,
        broker_order_id,
        ..
    } = w.submit(&buy(2)).await.unwrap()
    else {
        panic!()
    };
    w.port.open.lock().unwrap().clear();
    w.port.execs.lock().unwrap().push(BrokerExecution {
        exec_id: "0001.01".into(),
        order_id: broker_order_id,
        order_ref: order_ref.clone(),
        symbol: "QQQM".into(),
        side: Side::Buy,
        shares: 2.0,
        price: 99.5,
        commission: Some(1.0),
        time: "20261127 10:00:01".into(),
    });
    w.port.positions.lock().unwrap().push(pos("QQQM", 2.0));
    assert_eq!(w.engine.sync().await.unwrap().0, 1);
    assert_eq!(
        w.store
            .order_by_ref(Mode::Paper, &order_ref)
            .unwrap()
            .unwrap()
            .status,
        "filled"
    );
    let out = w.submit(&buy(2)).await.unwrap();
    assert_eq!(reason(&out), SkipReason::WorkingOrder);
    let Outcome::Skipped { detail, .. } = out else {
        unreachable!()
    };
    assert!(detail.contains("filled"), "{detail}");
    assert_eq!(w.port.placed.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn check_8_preview_failed() {
    let w = world();
    *w.port.preview_reject.lock().unwrap() = Some("insufficient equity".into());
    assert_eq!(
        reason(&w.submit(&buy(1)).await.unwrap()),
        SkipReason::PreviewFailed
    );
    *w.port.preview_reject.lock().unwrap() = None;
    *w.port.preview_error.lock().unwrap() = Some(BrokerError::Broker("[321] Read-Only".into()));
    assert_eq!(
        reason(&w.submit(&buy(1)).await.unwrap()),
        SkipReason::PreviewFailed
    );
    assert!(w.port.placed.lock().unwrap().is_empty());
    assert!(
        w.store
            .order_by_ref(Mode::Paper, "bot1-20261127-QQQM-BUY")
            .unwrap()
            .is_none(),
        "a failed preview does not use up the reference"
    );
}

#[tokio::test]
async fn market_closed_for_limit_before_open_and_moo_after_cutoff() {
    let w = world_at(9, 0);
    assert_eq!(
        reason(&w.submit(&buy(1)).await.unwrap()),
        SkipReason::MarketClosed
    );
    let mut moo = buy(1);
    moo.kind = OrderKind::MarketOnOpen;
    assert!(
        matches!(w.submit(&moo).await.unwrap(), Outcome::Sent { .. }),
        "MOO before 9:15 goes"
    );

    let w = world_at(9, 20);
    assert_eq!(
        reason(&w.submit(&moo).await.unwrap()),
        SkipReason::MarketClosed
    );

    let w = world_at(13, 5);
    assert_eq!(
        reason(&w.submit(&buy(1)).await.unwrap()),
        SkipReason::MarketClosed
    );
    let out = w.submit(&moo).await.unwrap();
    let Outcome::Sent { order_ref, .. } = out else {
        panic!("{out:?}")
    };
    assert_eq!(
        order_ref, "bot1-20261130-QQQM-BUY",
        "after the close a MOO is for Monday"
    );
}

#[tokio::test]
async fn checks_run_in_order() {
    let w = world();
    std::fs::write(w.dir.path().join("PAUSE"), "").unwrap();
    let out = w
        .submit(&limit("bot1", "MSFT", Side::Sell, 999, 100.0))
        .await
        .unwrap();
    assert_eq!(reason(&out), SkipReason::Pause);
    let w = world();
    let out = w
        .submit(&limit("bot1", "MSFT", Side::Sell, 999, 100.0))
        .await
        .unwrap();
    assert_eq!(reason(&out), SkipReason::Excluded);
    let out = w
        .submit(&limit("bot1", "QQQM", Side::Sell, 999, 100.0))
        .await
        .unwrap();
    assert_eq!(reason(&out), SkipReason::OverOrderLimit);
    let w = world_at(8, 0);
    let out = w
        .submit(&limit("bot1", "QQQM", Side::Sell, 1, 100.0))
        .await
        .unwrap();
    assert_eq!(reason(&out), SkipReason::NoShares);
    let w = world();
    *w.port.account.lock().unwrap() = Some(BrokerError::AccountMismatch("x".into()));
    let out = w
        .submit(&limit("bot1_ai", "QQQM", Side::Buy, 1, 100.0))
        .await
        .unwrap();
    assert_eq!(reason(&out), SkipReason::ModeMismatch);
    assert!(w.msgs.sent().is_empty());
    let w = world_at(8, 0);
    *w.port.preview_reject.lock().unwrap() = Some("no".into());
    assert_eq!(
        reason(&w.submit(&buy(1)).await.unwrap()),
        SkipReason::MarketClosed
    );
    assert_eq!(w.port.previews.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn stop_is_attached_as_a_child() {
    let w = world();
    let mut i = buy(2);
    i.stop = Some(90.0);
    let Outcome::Sent { order_ref, .. } = w.submit(&i).await.unwrap() else {
        panic!()
    };
    let spec = w.port.placed.lock().unwrap()[0].clone();
    assert_eq!(spec.stop, Some((90.0, format!("{order_ref}-STOP"))));
    let child = w
        .store
        .order_by_ref(Mode::Paper, &format!("{order_ref}-STOP"))
        .unwrap()
        .unwrap();
    assert_eq!(
        (
            child.side,
            child.parent_ref.as_deref(),
            child.status.as_str()
        ),
        (Side::Sell, Some(order_ref.as_str()), "working")
    );
    w.engine.cancel(&w.key("bot1"), &order_ref).await.unwrap();
    assert_eq!(
        w.store
            .order_by_ref(Mode::Paper, &format!("{order_ref}-STOP"))
            .unwrap()
            .unwrap()
            .status,
        "cancelled"
    );
}

#[tokio::test]
async fn no_answer_is_unknown_and_never_resent() {
    let w = world();
    *w.port.place_error.lock().unwrap() = Some(BrokerError::Timeout("no status".into()));
    let out = w.submit(&buy(1)).await.unwrap();
    assert!(matches!(out, Outcome::Unknown { .. }), "{out:?}");
    *w.port.place_error.lock().unwrap() = None;
    assert_eq!(
        reason(&w.submit(&buy(1)).await.unwrap()),
        SkipReason::WorkingOrder
    );
    assert!(w.port.placed.lock().unwrap().is_empty());
    assert!(
        w.msgs
            .sent()
            .iter()
            .any(|m| m.contains("will not be resent"))
    );
}

#[tokio::test]
async fn fills_are_read_back_once_and_strays_are_booked_to_nobody() {
    let w = world();
    let Outcome::Sent {
        order_ref,
        broker_order_id,
        ..
    } = w.submit(&buy(3)).await.unwrap()
    else {
        panic!()
    };
    let exec = |id: &str, r: &str, shares: f64, commission: Option<f64>| BrokerExecution {
        exec_id: id.into(),
        order_id: broker_order_id,
        order_ref: r.into(),
        symbol: "QQQM".into(),
        side: Side::Buy,
        shares,
        price: 100.0,
        commission,
        time: "t".into(),
    };
    w.port.execs.lock().unwrap().extend([
        exec("e1", &order_ref, 1.0, Some(1.0)),
        exec("e2", &order_ref, 2.0, None),
        exec("e9", "someone-else", 5.0, Some(1.0)),
    ]);
    assert_eq!(w.engine.sync().await.unwrap().0, 1);
    assert_eq!(w.engine.sync().await.unwrap().0, 0);
    w.port.execs.lock().unwrap()[1].commission = Some(0.5);
    assert_eq!(w.engine.sync().await.unwrap().0, 1);
    assert_eq!(w.store.position("bot1", Mode::Paper, "QQQM").unwrap(), 3.0);
    let cash = w.store.book("bot1", Mode::Paper).unwrap().unwrap().cash;
    assert!((cash - (5000.0 - 300.0 - 1.5)).abs() < 1e-9, "{cash}");
    assert_eq!(w.store.notes("unbooked_fill", None).unwrap().len(), 1);
}

#[tokio::test]
async fn three_books_from_config() {
    let w = world();
    let books = w.store.books(Mode::Paper).unwrap();
    let names: Vec<_> = books
        .iter()
        .map(|b| (b.strategy.as_str(), b.cash))
        .collect();
    assert_eq!(
        names,
        vec![
            ("bot1", 5000.0),
            ("bot1_ai", 5000.0),
            ("claude", 5000.0),
            ("lonely", 1000.0)
        ]
    );
}

#[test]
fn only_the_engine_calls_order_functions() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let found = engine::guard::scan(&root);
    assert!(
        found.is_empty(),
        "order calls outside the engine: {found:?}"
    );
    engine::guard::library_test_is_paper_only(&root).unwrap();
    assert!(engine::guard::paper_feature_outside_engine(&root).is_empty());
}

#[test]
fn no_path_sends_a_reconcile_order_on_live() {
    let src =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/reconcile.rs"))
            .unwrap();
    let code: String = src
        .lines()
        .map(|l| l.split("//").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n");
    let guard = "if self.mode == Mode::Live {\n            bail!(LIVE_ORDER_CLOSED);";
    let mut calls = 0;
    for f in code.split("fn ").skip(1) {
        let name = f.split('(').next().unwrap_or("").trim();
        for call in [".place_order(", ".preview_order(", ".cancel_order("] {
            if let Some(at) = f.find(call) {
                calls += 1;
                let g = f.find(guard);
                assert!(
                    g.is_some_and(|g| g < at),
                    "{name} reaches {call} without the live refusal first"
                );
            }
        }
        if name == "reconcile_order_preview" || name == "reconcile_order_send" {
            assert!(f.contains(guard), "{name}");
        }
    }
    assert_eq!(calls, 2, "one preview and one place in the reconcile code");
}

#[test]
fn the_raw_port_feature_is_caught_outside_the_engine() {
    let dir = tempfile::tempdir().unwrap();
    for (rel, text) in [
        ("crates/engine/Cargo.toml", "[features]\npaper-tests = []\n"),
        (
            "crates/web/Cargo.toml",
            "engine = { path = \"../engine\", features = [\"paper-tests\"] }\n",
        ),
        (
            "crates/host/Cargo.toml",
            "engine = { path = \"../engine\" }\n",
        ),
    ] {
        let p = dir.path().join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    let found = engine::guard::paper_feature_outside_engine(dir.path());
    assert_eq!(found, vec![dir.path().join("crates/web/Cargo.toml")]);
}

#[test]
fn the_guard_catches_a_planted_order_call() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("crates/web/src");
    std::fs::create_dir_all(&f).unwrap();
    std::fs::write(
        f.join("lib.rs"),
        "fn x(d: &D) { d.place_order(&s); }\n// d.cancel_order(1) in a comment\n",
    )
    .unwrap();
    let g = dir.path().join("crates/engine/src");
    std::fs::create_dir_all(&g).unwrap();
    std::fs::write(g.join("lib.rs"), "fn y(d: &D) { d.place_order(&s); }\n").unwrap();
    let found = engine::guard::scan(dir.path());
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].file, Path::new("crates/web/src/lib.rs"));
    assert_eq!(found[0].pattern, ".place_order(");
}

fn exercise_calls(root: &Path) -> Vec<(std::path::PathBuf, usize)> {
    use std::path::PathBuf;
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            if p.is_dir() {
                if name == "target" || name.starts_with('.') || name == "node_modules" {
                    continue;
                }
                walk(&p, out);
            } else if name.ends_with(".rs") {
                out.push(p);
            }
        }
    }
    let needle = ".exercise_options(";
    let mut files = vec![];
    walk(root, &mut files);
    let mut found = vec![];
    for f in files {
        let Ok(text) = std::fs::read_to_string(&f) else {
            continue;
        };
        for (n, line) in text.lines().enumerate() {
            let code = line.split("//").next().unwrap_or("");
            let called = code
                .match_indices(needle)
                .any(|(at, _)| !code[..at].ends_with('"'));
            if called {
                found.push((f.strip_prefix(root).unwrap_or(&f).to_path_buf(), n + 1));
            }
        }
    }
    found
}

#[test]
fn nothing_exercises_an_option() {
    assert!(engine::guard::FORBIDDEN.contains(&".exercise_options("));
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let found = exercise_calls(&root);
    assert!(found.is_empty(), "an option exercised: {found:?}");
}

#[test]
fn the_guard_catches_a_planted_exercise() {
    use std::path::PathBuf;
    let dir = tempfile::tempdir().unwrap();
    let call = format!("fn x(d: &D) {{ d{}(&c); }}\n", ".exercise_options");
    for rel in ["crates/web/src", "crates/engine/src", "crates/broker/src"] {
        let p = dir.path().join(rel);
        std::fs::create_dir_all(&p).unwrap();
        std::fs::write(p.join("lib.rs"), &call).unwrap();
    }
    let found = engine::guard::scan(dir.path());
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].file, Path::new("crates/web/src/lib.rs"));
    assert_eq!(found[0].pattern, ".exercise_options(");
    let mut all: Vec<PathBuf> = exercise_calls(dir.path())
        .into_iter()
        .map(|(f, _)| f)
        .collect();
    all.sort();
    assert_eq!(
        all,
        vec![
            PathBuf::from("crates/broker/src/lib.rs"),
            PathBuf::from("crates/engine/src/lib.rs"),
            PathBuf::from("crates/web/src/lib.rs"),
        ]
    );
}

const MONEY: &str = r#"
mode: paper
claude_money: own_book
autonomy:
  bot1: {paper: auto, live: alerts}
  bot1_ai: {paper: auto, live: alerts}
  claude: {paper: auto, live: alerts}
paper_money: {bot1: 5000, bot1_ai: 5000, claude: 5000}
limits:
  bot1: {per_order: 7500, per_day: 20000}
  bot1_ai: {per_order: 7500, per_day: 20000}
  claude: {per_order: 7500, per_day: 20000}
borrow:
  bot1: sleeve_slots
  bot1_ai: sleeve_slots
bot1:
  core: {engine: QQQ, safe: GLD, line_days: 200}
  slot: 0.20
  margin_rate: 0.055
  trade_as: {GLD: GLDM, QQQ: QQQM}
  sleeves:
    - {name: XLC dip-buy, ticker: XLC, family: DIP-BUY, enabled: true, rsi_below: 10}
    - {name: XLY dip-buy, ticker: XLY, family: DIP-BUY, enabled: true, rsi_below: 10}
"#;

fn money_world(h: u32, m: u32) -> World {
    world_with(h, m, MONEY, |_| {})
}

fn hold_at(w: &World, strategy: &str, symbol: &str, shares: f64, price: f64) {
    let r = format!("seed-{strategy}-{symbol}");
    w.store
        .insert_order(&store::NewOrder {
            strategy: strategy.into(),
            mode: Mode::Paper,
            version: "v".into(),
            order_ref: r.clone(),
            parent_ref: None,
            session_day: "2026-11-25".into(),
            symbol: symbol.into(),
            side: Side::Buy,
            shares,
            order_type: "LMT".into(),
            limit_price: Some(price),
            stop_price: None,
            est_price: price,
        })
        .unwrap();
    w.store
        .record_fill(&store::Fill {
            mode: Mode::Paper,
            order_ref: r.clone(),
            exec_id: format!("{r}-exec"),
            symbol: symbol.into(),
            side: Side::Buy,
            shares,
            price,
            commission: 1.0,
            filled_at: "2026-11-25".into(),
        })
        .unwrap();
}

fn moo(strategy: &str, symbol: &str, side: Side, shares: u32, price: f64, sleeve: bool) -> Intent {
    Intent {
        kind: OrderKind::MarketOnOpen,
        sleeve,
        ..limit(strategy, symbol, side, shares, price)
    }
}

fn exec(
    r: &str,
    symbol: &str,
    side: Side,
    shares: f64,
    price: f64,
    c: Option<f64>,
) -> BrokerExecution {
    BrokerExecution {
        exec_id: format!("x-{r}-{shares}"),
        order_id: 0,
        order_ref: r.into(),
        symbol: symbol.into(),
        side,
        shares,
        price,
        commission: c,
        time: "20261127 10:00:01".into(),
    }
}

fn finished(r: &str, status: &str) -> OpenOrder {
    OpenOrder {
        order_id: 0,
        parent_id: 0,
        order_ref: r.into(),
        symbol: "QQQM".into(),
        side: "BUY".into(),
        shares: 2.0,
        order_type: "LMT".into(),
        status: status.into(),
        aux_price: None,
    }
}

fn status(w: &World, r: &str) -> String {
    w.store
        .order_by_ref(Mode::Paper, r)
        .unwrap()
        .unwrap()
        .status
}

fn sent_ref(o: &Outcome) -> String {
    match o {
        Outcome::Sent { order_ref, .. } => order_ref.clone(),
        other => panic!("expected a send, got {other:?}"),
    }
}

#[tokio::test]
async fn a_read_that_does_not_finish_changes_nothing() {
    let w = world();
    let r = sent_ref(&w.submit(&buy(2)).await.unwrap());
    w.port.open.lock().unwrap().clear();
    w.port
        .execs
        .lock()
        .unwrap()
        .push(exec(&r, "QQQM", Side::Buy, 2.0, 100.0, Some(1.0)));
    *w.port.open_error.lock().unwrap() = Some(BrokerError::Timeout("open orders".into()));
    assert!(w.engine.sync().await.is_err());
    assert_eq!(status(&w, &r), "working");
    assert_eq!(w.store.count("fills").unwrap(), 0);
    assert_eq!(w.store.position("bot1", Mode::Paper, "QQQM").unwrap(), 0.0);
}

#[tokio::test]
async fn a_vanished_order_that_filled_is_not_marked_cancelled() {
    let w = world();
    let r = sent_ref(&w.submit(&buy(2)).await.unwrap());
    w.port.open.lock().unwrap().clear();
    w.port
        .completed
        .lock()
        .unwrap()
        .push(finished(&r, "Filled"));
    w.port
        .execs
        .lock()
        .unwrap()
        .push(exec(&r, "QQQM", Side::Buy, 2.0, 100.0, None));
    w.port.positions.lock().unwrap().push(pos("QQQM", 2.0));
    w.engine.sync().await.unwrap();
    assert_eq!(status(&w, &r), "working");
    assert!(w.store.halts(None, Mode::Paper).unwrap().is_empty());
    w.port.execs.lock().unwrap()[0].commission = Some(1.0);
    assert_eq!(w.engine.sync().await.unwrap().0, 1);
    assert_eq!(status(&w, &r), "filled");
    assert!(w.store.halts(None, Mode::Paper).unwrap().is_empty());
}

#[tokio::test]
async fn a_vanished_order_the_broker_cancelled_is_cancelled() {
    let w = world();
    let r = sent_ref(&w.submit(&buy(2)).await.unwrap());
    w.port.open.lock().unwrap().clear();
    w.port
        .completed
        .lock()
        .unwrap()
        .push(finished(&r, "Cancelled"));
    w.engine.sync().await.unwrap();
    assert_eq!(status(&w, &r), "cancelled");
}

#[tokio::test]
async fn a_mismatch_halts_the_strategies_involved_and_clears_when_they_agree() {
    let w = money_world(10, 0);
    hold_at(&w, "bot1", "QQQM", 10.0, 100.0);
    hold_at(&w, "bot1_ai", "QQQM", 5.0, 100.0);
    hold_at(&w, "claude", "XLC", 3.0, 100.0);
    *w.port.positions.lock().unwrap() = vec![pos("QQQM", 14.0), pos("XLC", 3.0)];
    w.engine.sync().await.unwrap();
    let halted: Vec<String> = w
        .store
        .halts(None, Mode::Paper)
        .unwrap()
        .into_iter()
        .map(|h| h.strategy)
        .collect();
    assert_eq!(halted, vec!["bot1", "bot1_ai"]);
    assert!(w.msgs.sent().iter().any(|m| m.contains("halted")));
    let out = w
        .submit(&limit("bot1", "XLY", Side::Buy, 1, 100.0))
        .await
        .unwrap();
    assert_eq!(reason(&out), SkipReason::BooksMismatch);
    let out = w
        .submit(&limit("claude", "XLY", Side::Buy, 1, 100.0))
        .await
        .unwrap();
    assert!(matches!(out, Outcome::Sent { .. }), "{out:?}");
    *w.port.positions.lock().unwrap() = vec![pos("QQQM", 15.0), pos("XLC", 3.0)];
    w.engine.sync().await.unwrap();
    assert!(w.store.halts(None, Mode::Paper).unwrap().is_empty());
}

#[tokio::test]
async fn shares_held_outside_every_book_alert_without_a_halt() {
    let w = world();
    *w.port.positions.lock().unwrap() = vec![pos("AAPL", 7.0)];
    w.engine.sync().await.unwrap();
    assert!(w.store.halts(None, Mode::Paper).unwrap().is_empty());
    assert!(w.msgs.sent().iter().any(|m| m.contains("AAPL")));
    w.engine.sync().await.unwrap();
    assert_eq!(
        w.msgs.sent().iter().filter(|m| m.contains("AAPL")).count(),
        1,
        "told once a day"
    );
}

#[tokio::test]
async fn connect_check_reconciles_before_any_order() {
    let w = world();
    hold(&w, 4.0);
    w.engine.connect_check().await.unwrap();
    assert_eq!(w.store.halts(Some("bot1"), Mode::Paper).unwrap().len(), 1);
}

#[tokio::test]
async fn a_core_switch_goes_through_as_a_pair_at_the_same_open() {
    let w = money_world(9, 0);
    hold_at(&w, "bot1", "QQQM", 49.0, 100.0);
    let buy_safe = moo("bot1", "GLDM", Side::Buy, 49, 100.0, false);
    let out = w.submit(&buy_safe).await.unwrap();
    assert_eq!(reason(&out), SkipReason::NoMoney);
    let w = money_world(9, 0);
    hold_at(&w, "bot1", "QQQM", 49.0, 100.0);
    let sell = w
        .submit(&moo("bot1", "QQQM", Side::Sell, 49, 100.0, false))
        .await
        .unwrap();
    assert!(matches!(sell, Outcome::Sent { .. }), "{sell:?}");
    let out = w.submit(&buy_safe).await.unwrap();
    assert!(matches!(out, Outcome::Sent { .. }), "{out:?}");
}

#[tokio::test]
async fn two_sleeves_on_a_full_core_go_through_and_a_third_is_refused() {
    let w = money_world(9, 0);
    hold_at(&w, "bot1", "QQQM", 49.0, 100.0);
    for t in ["XLC", "XLY"] {
        let out = w
            .submit(&moo("bot1", t, Side::Buy, 10, 100.0, true))
            .await
            .unwrap();
        assert!(matches!(out, Outcome::Sent { .. }), "{t}: {out:?}");
    }
    let out = w
        .submit(&moo("bot1", "XLB", Side::Buy, 10, 100.0, true))
        .await
        .unwrap();
    assert_eq!(reason(&out), SkipReason::NoMoney);
    let w = money_world(9, 0);
    hold_at(&w, "bot1", "QQQM", 49.0, 100.0);
    let out = w
        .submit(&moo("bot1", "XLC", Side::Buy, 10, 100.0, false))
        .await
        .unwrap();
    assert_eq!(reason(&out), SkipReason::NoMoney);
}

#[tokio::test]
async fn the_claude_book_cannot_borrow() {
    let w = money_world(9, 0);
    let out = w
        .submit(&moo("claude", "XLC", Side::Buy, 60, 100.0, true))
        .await
        .unwrap();
    assert_eq!(reason(&out), SkipReason::NoMoney);
    let out = w
        .submit(&moo("bot1", "XLC", Side::Buy, 60, 100.0, true))
        .await
        .unwrap();
    assert_eq!(reason(&out), SkipReason::NoMoney);
    let out = w
        .submit(&moo("bot1", "XLY", Side::Buy, 10, 100.0, true))
        .await
        .unwrap();
    assert!(matches!(out, Outcome::Sent { .. }), "{out:?}");
}

#[tokio::test]
async fn borrowed_money_is_tracked_and_charged_once_a_night() {
    let w = money_world(10, 0);
    hold_at(&w, "bot1", "QQQM", 60.0, 100.0);
    let book = w.store.book("bot1", Mode::Paper).unwrap().unwrap();
    assert!((book.borrowed() - 1001.0).abs() < 1e-9);
    let charged = w.engine.charge_margin_nights(day(), 1).unwrap();
    assert_eq!(charged.len(), 1);
    assert!((charged[0].1 - 1001.0 * 0.055 / 360.0).abs() < 1e-12);
    assert!(w.engine.charge_margin_nights(day(), 1).unwrap().is_empty());
}

#[tokio::test]
async fn a_closing_sell_passes_the_limits() {
    let w = money_world(10, 0);
    hold_at(&w, "bot1", "QQQM", 100.0, 100.0);
    let big_buy = limit("bot1", "XLC", Side::Buy, 100, 100.0);
    assert_eq!(
        reason(&w.submit(&big_buy).await.unwrap()),
        SkipReason::OverOrderLimit
    );
    let out = w
        .submit(&limit("bot1", "QQQM", Side::Sell, 100, 100.0))
        .await
        .unwrap();
    assert!(matches!(out, Outcome::Sent { .. }), "{out:?}");
}

#[tokio::test]
async fn the_starting_limits_are_jeszies() {
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let s = Settings::load(&project).unwrap();
    for st in ["bot1", "bot1_ai", "claude"] {
        let l = s.system.limits.get(st).unwrap();
        assert_eq!((l.per_order, l.per_day), (7500.0, 20000.0), "{st}");
    }
    assert_eq!(
        s.system.borrow.get("bot1"),
        Some(&station_core::Borrow::SleeveSlots)
    );
    assert_eq!(
        s.system.borrow.get("bot1_ai"),
        Some(&station_core::Borrow::SleeveSlots)
    );
    assert_eq!(s.system.borrow.get("claude"), None);
}

#[tokio::test]
async fn an_attached_stop_is_repriced_off_the_real_fill() {
    let w = world();
    let mut i = buy(10);
    i.stop = Some(92.0);
    let r = sent_ref(&w.submit(&i).await.unwrap());
    let stop_ref = format!("{r}-STOP");
    w.port.open.lock().unwrap().retain(|o| o.order_ref != r);
    w.port
        .execs
        .lock()
        .unwrap()
        .push(exec(&r, "QQQM", Side::Buy, 10.0, 101.0, Some(1.0)));
    w.port.positions.lock().unwrap().push(pos("QQQM", 10.0));
    w.engine.sync().await.unwrap();
    let m = w.port.modified.lock().unwrap().clone();
    assert_eq!(m.len(), 1);
    assert_eq!(m[0].spec.kind, OrderKind::Stop(92.92));
    assert_eq!(m[0].spec.order_ref, stop_ref);
    let row = w
        .store
        .order_by_ref(Mode::Paper, &stop_ref)
        .unwrap()
        .unwrap();
    assert_eq!(row.stop_price, Some(92.92));
    w.engine.sync().await.unwrap();
    assert_eq!(w.port.modified.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_stop_can_be_placed_by_itself_and_the_exit_cancels_it_first() {
    let w = world();
    hold(&w, 10.0);
    let stop = Intent {
        kind: OrderKind::Stop(90.0),
        est_price: 90.0,
        ..limit("bot1", "QQQM", Side::Sell, 10, 90.0)
    };
    let sr = sent_ref(&w.submit(&stop).await.unwrap());
    assert_eq!(sr, "bot1-20261127-QQQM-STOP");
    let again = Intent {
        kind: OrderKind::Stop(80.0),
        ..stop.clone()
    };
    assert_eq!(
        reason(&w.submit(&again).await.unwrap()),
        SkipReason::NoShares
    );

    let exit = limit("bot1", "QQQM", Side::Sell, 10, 100.0);
    let out = w.submit(&exit).await.unwrap();
    assert!(matches!(out, Outcome::Sent { .. }), "{out:?}");
    assert_eq!(status(&w, &sr), "cancelled");
}

#[tokio::test]
async fn no_exit_while_the_stop_cancel_is_unconfirmed() {
    let w = world();
    hold(&w, 10.0);
    let stop = Intent {
        kind: OrderKind::Stop(90.0),
        est_price: 90.0,
        ..limit("bot1", "QQQM", Side::Sell, 10, 90.0)
    };
    w.submit(&stop).await.unwrap();
    *w.port.cancel_answer.lock().unwrap() = Some("cancel sent".into());
    let placed = w.port.placed.lock().unwrap().len();
    let out = w
        .submit(&limit("bot1", "QQQM", Side::Sell, 10, 100.0))
        .await
        .unwrap();
    assert_eq!(reason(&out), SkipReason::WorkingOrder);
    assert_eq!(w.port.placed.lock().unwrap().len(), placed);
}

#[tokio::test]
async fn a_fill_that_would_go_below_zero_is_refused_and_halts() {
    let w = world();
    hold(&w, 2.0);
    w.store
        .insert_order(&store::NewOrder {
            strategy: "bot1".into(),
            mode: Mode::Paper,
            version: "v".into(),
            order_ref: "bot1-stray-STOP".into(),
            parent_ref: None,
            session_day: "2026-11-26".into(),
            symbol: "QQQM".into(),
            side: Side::Sell,
            shares: 5.0,
            order_type: "STP".into(),
            limit_price: None,
            stop_price: Some(90.0),
            est_price: 90.0,
        })
        .unwrap();
    w.port.execs.lock().unwrap().push(exec(
        "bot1-stray-STOP",
        "QQQM",
        Side::Sell,
        5.0,
        90.0,
        Some(1.0),
    ));
    w.port.positions.lock().unwrap().push(pos("QQQM", -3.0));
    w.engine.sync().await.unwrap();
    assert_eq!(w.store.position("bot1", Mode::Paper, "QQQM").unwrap(), 2.0);
    assert_eq!(w.store.halts(Some("bot1"), Mode::Paper).unwrap().len(), 1);
    assert!(w.msgs.sent().iter().any(|m| m.contains("holds 2")));
}

#[tokio::test]
async fn a_stop_left_with_no_position_is_cancelled() {
    let w = world();
    let stop_row = store::NewOrder {
        strategy: "bot1".into(),
        mode: Mode::Paper,
        version: "v".into(),
        order_ref: "bot1-20261126-QQQM-STOP".into(),
        parent_ref: None,
        session_day: "2026-11-26".into(),
        symbol: "QQQM".into(),
        side: Side::Sell,
        shares: 5.0,
        order_type: "STP".into(),
        limit_price: None,
        stop_price: Some(90.0),
        est_price: 90.0,
    };
    w.store.insert_order(&stop_row).unwrap();
    w.store
        .update_order(Mode::Paper, &stop_row.order_ref, "working", Some(500), "")
        .unwrap();
    w.port.open.lock().unwrap().push(OpenOrder {
        order_id: 500,
        parent_id: 0,
        order_ref: stop_row.order_ref.clone(),
        symbol: "QQQM".into(),
        side: "SELL".into(),
        shares: 5.0,
        order_type: "STP".into(),
        status: "PreSubmitted".into(),
        aux_price: Some(90.0),
    });
    w.engine.sync().await.unwrap();
    assert_eq!(status(&w, &stop_row.order_ref), "cancelled");
}

#[tokio::test]
async fn a_send_error_is_unknown_not_rejected() {
    let w = world();
    *w.port.place_error.lock().unwrap() = Some(BrokerError::Broker("socket closed".into()));
    let out = w.submit(&buy(2)).await.unwrap();
    let Outcome::Unknown { order_ref, .. } = out else {
        panic!("{out:?}")
    };
    assert_eq!(status(&w, &order_ref), "unknown");
}

#[tokio::test]
async fn an_unknown_order_is_resolved_from_the_broker() {
    let w = world();
    *w.port.place_error.lock().unwrap() = Some(BrokerError::Timeout("no status".into()));
    let Outcome::Unknown { order_ref: r, .. } = w.submit(&buy(2)).await.unwrap() else {
        panic!()
    };
    w.port.open.lock().unwrap().push(OpenOrder {
        order_id: 77,
        ..finished(&r, "Submitted")
    });
    w.engine.sync().await.unwrap();
    assert_eq!(status(&w, &r), "working");

    let w = world();
    *w.port.place_error.lock().unwrap() = Some(BrokerError::Timeout("no status".into()));
    let Outcome::Unknown { order_ref: r, .. } = w.submit(&buy(2)).await.unwrap() else {
        panic!()
    };
    w.port
        .completed
        .lock()
        .unwrap()
        .push(finished(&r, "Inactive"));
    w.engine.sync().await.unwrap();
    assert_eq!(status(&w, &r), "rejected");

    let mut w = world();
    *w.port.place_error.lock().unwrap() = Some(BrokerError::Timeout("no status".into()));
    let Outcome::Unknown { order_ref: r, .. } = w.submit(&buy(2)).await.unwrap() else {
        panic!()
    };
    w.engine.sync().await.unwrap();
    assert_eq!(status(&w, &r), "unknown", "still inside the grace time");
    w.engine.gone_after = chrono::Duration::zero();
    w.engine.sync().await.unwrap();
    assert_eq!(status(&w, &r), "gone");
    assert!(
        w.store
            .working_order("bot1", Mode::Paper, "QQQM", Side::Buy)
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn a_core_switch_goes_through_with_two_sleeves_open_on_margin() {
    let w = money_world(9, 0);
    hold_at(&w, "bot1", "QQQM", 49.0, 100.0);
    hold_at(&w, "bot1", "XLC", 10.0, 100.0);
    hold_at(&w, "bot1", "XLY", 10.0, 100.0);
    w.store.set_sleeve(Mode::Paper, "seed-bot1-XLC").unwrap();
    w.store.set_sleeve(Mode::Paper, "seed-bot1-XLY").unwrap();
    let book = w.store.book("bot1", Mode::Paper).unwrap().unwrap();
    assert!((book.cash + 1903.0).abs() < 1e-9);
    let sell = w
        .submit(&moo("bot1", "QQQM", Side::Sell, 49, 100.0, false))
        .await
        .unwrap();
    assert!(matches!(sell, Outcome::Sent { .. }), "{sell:?}");
    let buy = w
        .submit(&moo("bot1", "GLDM", Side::Buy, 49, 100.0, false))
        .await
        .unwrap();
    assert!(matches!(buy, Outcome::Sent { .. }), "{buy:?}");
}

#[tokio::test]
async fn a_core_buy_borrows_no_more_than_the_sleeves_value() {
    let w = money_world(9, 0);
    hold_at(&w, "bot1", "XLC", 10.0, 100.0);
    w.store.set_sleeve(Mode::Paper, "seed-bot1-XLC").unwrap();
    let out = w
        .submit(&moo("bot1", "QQQM", Side::Buy, 50, 100.0, false))
        .await
        .unwrap();
    assert_eq!(reason(&out), SkipReason::NoMoney);
    let out = w
        .submit(&moo("bot1", "QQQM", Side::Buy, 49, 100.0, false))
        .await
        .unwrap();
    assert!(matches!(out, Outcome::Sent { .. }), "{out:?}");
}

#[tokio::test]
async fn an_exit_passes_pause_exclusions_and_limits() {
    let w = money_world(10, 0);
    hold_at(&w, "bot1", "MSFT", 100.0, 100.0);
    std::fs::write(w.dir.path().join("PAUSE"), "").unwrap();
    assert_eq!(
        reason(
            &w.submit(&limit("bot1", "QQQM", Side::Buy, 1, 100.0))
                .await
                .unwrap()
        ),
        SkipReason::Pause
    );
    let out = w
        .submit(&limit("bot1", "MSFT", Side::Sell, 100, 100.0))
        .await
        .unwrap();
    assert!(matches!(out, Outcome::Sent { .. }), "{out:?}");
    let w = money_world(10, 0);
    hold_at(&w, "bot1", "QQQM", 5.0, 100.0);
    std::fs::write(w.dir.path().join("PAUSE"), "").unwrap();
    assert_eq!(
        reason(
            &w.submit(&limit("bot1", "QQQM", Side::Sell, 6, 100.0))
                .await
                .unwrap()
        ),
        SkipReason::Pause
    );
}

#[tokio::test]
async fn jeszies_own_trades_pass_pause() {
    let sys = format!(
        "{MONEY}\n"
    )
    .replace("paper_money: {bot1: 5000, bot1_ai: 5000, claude: 5000}", "paper_money: {bot1: 5000, bot1_ai: 5000, claude: 5000, me: 5000}")
    .replace("  claude: {per_order: 7500, per_day: 20000}\n", "  claude: {per_order: 7500, per_day: 20000}\n  me: {per_order: 7500, per_day: 20000}\n")
    .replace("  claude: {paper: auto, live: alerts}\n", "  claude: {paper: auto, live: alerts}\n  me: {paper: auto, live: alerts}\n");
    let w = world_with(10, 0, &sys, |_| {});
    std::fs::write(w.dir.path().join("PAUSE"), "").unwrap();
    let out = w
        .submit(&limit("me", "QQQM", Side::Buy, 1, 100.0))
        .await
        .unwrap();
    assert!(matches!(out, Outcome::Sent { .. }), "{out:?}");
}

#[tokio::test]
async fn a_key_sends_only_for_its_own_book_and_is_handed_out_once() {
    let w = world();
    let key = w.engine.claim("bot1").unwrap();
    assert_eq!(key.strategy(), "bot1");
    assert!(w.engine.claim("bot1").is_err());
    let err = w
        .engine
        .submit(&key, &limit("claude", "QQQM", Side::Buy, 1, 100.0))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("cannot send for claude"), "{err}");
    assert!(w.port.placed.lock().unwrap().is_empty());
    assert!(w.store.skips("claude", Mode::Paper).unwrap().is_empty());
}

#[tokio::test]
async fn a_sleeves_slot_is_20_percent_of_equity_at_the_signal_closes() {
    let sleeve = moo("bot1", "XLC", Side::Buy, 10, 100.0, true);
    let w = money_world(9, 0);
    hold_at(&w, "bot1", "QQQM", 49.0, 100.0);
    let out = w.submit(&sleeve).await.unwrap();
    assert!(matches!(out, Outcome::Sent { .. }), "{out:?}");
    let w = money_world(9, 0);
    hold_at(&w, "bot1", "QQQM", 49.0, 100.0);
    w.engine
        .set_marks(&[("QQQM".to_string(), 50.0)].into_iter().collect());
    assert_eq!(
        reason(&w.submit(&sleeve).await.unwrap()),
        SkipReason::NoMoney
    );
    let out = w
        .submit(&moo("bot1", "XLC", Side::Buy, 5, 100.0, true))
        .await
        .unwrap();
    assert!(matches!(out, Outcome::Sent { .. }), "{out:?}");
}

#[tokio::test]
async fn two_sleeves_open_while_the_book_falls_and_the_core_is_overdrawn() {
    let w = money_world(9, 0);
    hold_at(&w, "bot1", "QQQM", 49.0, 100.0);
    hold_at(&w, "bot1", "XLC", 10.0, 100.0);
    w.store.set_sleeve(Mode::Paper, "seed-bot1-XLC").unwrap();
    w.store
        .insert_order(&store::NewOrder {
            strategy: "bot1".into(),
            mode: Mode::Paper,
            version: "v".into(),
            order_ref: "gap".into(),
            parent_ref: None,
            session_day: "2026-11-26".into(),
            symbol: "QQQM".into(),
            side: Side::Buy,
            shares: 1.0,
            order_type: "MOO".into(),
            limit_price: None,
            stop_price: None,
            est_price: 100.0,
        })
        .unwrap();
    w.store
        .record_fill(&store::Fill {
            mode: Mode::Paper,
            order_ref: "gap".into(),
            exec_id: "gap-1".into(),
            symbol: "QQQM".into(),
            side: Side::Buy,
            shares: 1.0,
            price: 100.0,
            commission: 1.0,
            filled_at: "2026-11-26".into(),
        })
        .unwrap();
    w.engine.set_marks(
        &[("QQQM".to_string(), 80.0), ("XLC".to_string(), 90.0)]
            .into_iter()
            .collect(),
    );
    let out = w
        .submit(&moo("bot1", "XLY", Side::Buy, 7, 100.0, true))
        .await
        .unwrap();
    assert!(matches!(out, Outcome::Sent { .. }), "{out:?}");
    let w2 = money_world(9, 0);
    hold_at(&w2, "bot1", "QQQM", 50.0, 100.0);
    hold_at(&w2, "bot1", "XLC", 10.0, 100.0);
    w2.store.set_sleeve(Mode::Paper, "seed-bot1-XLC").unwrap();
    w2.engine.set_marks(
        &[("QQQM".to_string(), 80.0), ("XLC".to_string(), 90.0)]
            .into_iter()
            .collect(),
    );
    assert_eq!(
        reason(
            &w2.submit(&moo("bot1", "XLY", Side::Buy, 8, 100.0, true))
                .await
                .unwrap()
        ),
        SkipReason::NoMoney
    );
    assert_eq!(
        reason(
            &w.submit(&moo("bot1", "XLC", Side::Buy, 1, 100.0, true))
                .await
                .unwrap()
        ),
        SkipReason::NoMoney
    );
    assert_eq!(
        reason(
            &w.submit(&moo("bot1", "XLB", Side::Buy, 1, 100.0, true))
                .await
                .unwrap()
        ),
        SkipReason::NoMoney
    );
}

#[tokio::test]
async fn a_core_fill_over_its_close_is_an_overdraft_alerted_and_charged() {
    let w = money_world(9, 0);
    let r = sent_ref(
        &w.submit(&moo("bot1", "QQQM", Side::Buy, 49, 100.0, false))
            .await
            .unwrap(),
    );
    w.port.execs.lock().unwrap().push(BrokerExecution {
        exec_id: "x1".into(),
        order_id: 100,
        order_ref: r,
        symbol: "QQQM".into(),
        side: Side::Buy,
        shares: 49.0,
        price: 103.0,
        commission: Some(1.0),
        time: "20261127 09:30:01".into(),
    });
    *w.port.positions.lock().unwrap() = vec![pos("QQQM", 49.0)];
    w.engine.sync().await.unwrap();
    assert!((w.engine.overdraft("bot1").unwrap() - 48.0).abs() < 1e-9);
    let notes = w.store.notes("overdraft", Some("x1")).unwrap();
    assert_eq!(notes.len(), 1);
    assert!(notes[0].text.contains("$48.00 below"), "{}", notes[0].text);
    assert!(w.msgs.sent().iter().any(|m| m.contains("overdrew")));
    w.engine.sync().await.unwrap();
    assert_eq!(w.store.notes("overdraft", None).unwrap().len(), 1);
    hold_at(&w, "claude", "XLC", 51.0, 100.0);
    let charged = w.engine.charge_margin_nights(day(), 1).unwrap();
    assert_eq!(charged.len(), 2, "{charged:?}");
    assert!((charged[0].1 - 48.0 * 0.055 / 360.0).abs() < 1e-12);
    assert_eq!(charged[1].0, "claude");
    let w = money_world(9, 0);
    hold_at(&w, "bot1", "XLC", 10.0, 100.0);
    w.store.set_sleeve(Mode::Paper, "seed-bot1-XLC").unwrap();
    hold_at(&w, "bot1", "QQQM", 39.0, 100.0);
    assert_eq!(w.engine.overdraft("bot1").unwrap(), 0.0);
}

#[tokio::test]
async fn a_partial_exit_leaves_a_stop_on_the_rest() {
    let w = world();
    hold(&w, 10.0);
    let stop = Intent {
        kind: OrderKind::Stop(90.0),
        est_price: 90.0,
        ..limit("bot1", "QQQM", Side::Sell, 10, 90.0)
    };
    let first = sent_ref(&w.submit(&stop).await.unwrap());
    let out = w
        .submit(&limit("bot1", "QQQM", Side::Sell, 4, 100.0))
        .await
        .unwrap();
    assert!(matches!(out, Outcome::Sent { .. }), "{out:?}");
    assert_eq!(status(&w, &first), "cancelled");
    let again = w
        .store
        .order_by_ref(Mode::Paper, &format!("{first}-2"))
        .unwrap()
        .expect("a new stop");
    assert_eq!(again.order_type, "STP");
    assert_eq!(again.shares, 6.0);
    assert_eq!(again.stop_price, Some(90.0));
    assert_eq!(again.status, "working");
    let out = w
        .submit(&Intent {
            kind: OrderKind::Limit(100.0),
            ..limit("bot1", "QQQM", Side::Sell, 6, 100.0)
        })
        .await
        .unwrap();
    assert_eq!(reason(&out), SkipReason::WorkingOrder);
    assert_eq!(status(&w, &format!("{first}-2")), "working");
}

#[tokio::test]
async fn a_weekend_is_charged_three_nights_on_fridays_loan() {
    let w = money_world(16, 30);
    hold_at(&w, "bot1", "QQQM", 60.0, 100.0);
    let charged = w.engine.charge_margin_nights(day(), 3).unwrap();
    assert!((charged[0].1 - 1001.0 * 0.055 / 360.0 * 3.0).abs() < 1e-12);
    assert!(w.engine.charge_margin_nights(day(), 3).unwrap().is_empty());
}

#[tokio::test]
async fn approve_mode_never_holds_back_an_exit_but_a_halt_still_does() {
    let w = world();
    hold_at(&w, "claude", "QQQM", 10.0, 100.0);
    let out = w
        .submit(&limit("claude", "QQQM", Side::Sell, 4, 100.0))
        .await
        .unwrap();
    assert!(matches!(out, Outcome::Sent { .. }), "{out:?}");
    assert_eq!(
        reason(
            &w.submit(&limit("claude", "XLC", Side::Buy, 1, 100.0))
                .await
                .unwrap()
        ),
        SkipReason::AwaitingApproval
    );
    w.store
        .set_halt("claude", Mode::Paper, "books_mismatch", "test")
        .unwrap();
    assert_eq!(
        reason(
            &w.submit(&Intent {
                kind: OrderKind::MarketOnOpen,
                ..limit("claude", "QQQM", Side::Sell, 6, 100.0)
            })
            .await
            .unwrap()
        ),
        SkipReason::BooksMismatch
    );
}

#[tokio::test]
async fn an_exit_that_ends_unknown_gets_its_stop_back_once_it_is_resolved() {
    let mut w = world();
    hold(&w, 10.0);
    *w.port.positions.lock().unwrap() = vec![pos("QQQM", 10.0)];
    let stop = Intent {
        kind: OrderKind::Stop(90.0),
        est_price: 90.0,
        ..limit("bot1", "QQQM", Side::Sell, 10, 90.0)
    };
    let first = sent_ref(&w.submit(&stop).await.unwrap());
    *w.port.place_error.lock().unwrap() = Some(BrokerError::Timeout("no status".into()));
    let out = w
        .submit(&limit("bot1", "QQQM", Side::Sell, 10, 100.0))
        .await
        .unwrap();
    let Outcome::Unknown {
        order_ref: exit, ..
    } = out
    else {
        panic!("{out:?}")
    };
    assert_eq!(status(&w, &first), "cancelled");
    *w.port.place_error.lock().unwrap() = None;
    w.engine.sync().await.unwrap();
    assert_eq!(status(&w, &exit), "unknown");
    assert!(
        w.store
            .working_stops("bot1", Mode::Paper, "QQQM")
            .unwrap()
            .is_empty()
    );
    w.engine.gone_after = chrono::Duration::zero();
    w.engine.sync().await.unwrap();
    assert_eq!(status(&w, &exit), "gone");
    let stops = w.store.working_stops("bot1", Mode::Paper, "QQQM").unwrap();
    assert_eq!(stops.len(), 1, "{stops:?}");
    assert_eq!(stops[0].shares, 10.0);
    assert_eq!(stops[0].stop_price, Some(90.0));
    w.engine.sync().await.unwrap();
    assert_eq!(
        w.store
            .working_stops("bot1", Mode::Paper, "QQQM")
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn an_exit_refused_by_the_checks_leaves_its_stop_in_place() {
    let w = world();
    hold(&w, 10.0);
    let stop = Intent {
        kind: OrderKind::Stop(90.0),
        est_price: 90.0,
        ..limit("bot1", "QQQM", Side::Sell, 10, 90.0)
    };
    sent_ref(&w.submit(&stop).await.unwrap());
    w.store
        .insert_order(&store::NewOrder {
            strategy: "bot1".into(),
            mode: Mode::Paper,
            version: "v".into(),
            order_ref: engine::order_ref("bot1", day(), "QQQM", Side::Sell),
            parent_ref: None,
            session_day: day().to_string(),
            symbol: "QQQM".into(),
            side: Side::Sell,
            shares: 10.0,
            order_type: "LMT".into(),
            limit_price: Some(100.0),
            stop_price: None,
            est_price: 100.0,
        })
        .unwrap();
    w.store
        .update_order(
            Mode::Paper,
            &engine::order_ref("bot1", day(), "QQQM", Side::Sell),
            "rejected",
            None,
            "",
        )
        .unwrap();
    let out = w
        .submit(&limit("bot1", "QQQM", Side::Sell, 10, 100.0))
        .await
        .unwrap();
    assert_eq!(reason(&out), SkipReason::WorkingOrder);
    assert_eq!(
        w.store
            .working_stops("bot1", Mode::Paper, "QQQM")
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn a_fill_waiting_for_its_commission_does_not_halt_at_the_morning_check() {
    let w = world();
    let r = sent_ref(&w.submit(&buy(2)).await.unwrap());
    w.port.execs.lock().unwrap().push(BrokerExecution {
        exec_id: "e1".into(),
        order_id: 100,
        order_ref: r.clone(),
        symbol: "QQQM".into(),
        side: Side::Buy,
        shares: 2.0,
        price: 100.0,
        commission: None,
        time: "20261127 09:30:01".into(),
    });
    *w.port.positions.lock().unwrap() = vec![pos("QQQM", 2.0)];
    w.engine.sync().await.unwrap();
    assert!(
        w.engine.last_reconcile().is_empty(),
        "{:?}",
        w.engine.last_reconcile()
    );
    assert!(w.store.halts(None, Mode::Paper).unwrap().is_empty());
}

#[tokio::test]
async fn a_stop_that_does_not_go_back_on_is_tried_again_at_the_next_read_back() {
    let mut w = world();
    hold(&w, 10.0);
    *w.port.positions.lock().unwrap() = vec![pos("QQQM", 10.0)];
    let stop = Intent {
        kind: OrderKind::Stop(90.0),
        est_price: 90.0,
        ..limit("bot1", "QQQM", Side::Sell, 10, 90.0)
    };
    sent_ref(&w.submit(&stop).await.unwrap());
    *w.port.place_error.lock().unwrap() = Some(BrokerError::Timeout("no status".into()));
    let out = w
        .submit(&limit("bot1", "QQQM", Side::Sell, 10, 100.0))
        .await
        .unwrap();
    assert!(matches!(out, Outcome::Unknown { .. }), "{out:?}");
    *w.port.place_error.lock().unwrap() = None;
    w.engine.gone_after = chrono::Duration::zero();
    *w.port.preview_error.lock().unwrap() = Some(BrokerError::Timeout("what-if".into()));
    w.engine.sync().await.unwrap();
    assert!(
        w.store
            .working_stops("bot1", Mode::Paper, "QQQM")
            .unwrap()
            .is_empty()
    );
    assert!(w.store.notes("restop_done", None).unwrap().is_empty());
    *w.port.preview_error.lock().unwrap() = None;
    w.engine.sync().await.unwrap();
    let stops = w.store.working_stops("bot1", Mode::Paper, "QQQM").unwrap();
    assert_eq!(stops.len(), 1, "{stops:?}");
    assert_eq!(stops[0].shares, 10.0);
    assert_eq!(w.store.notes("restop_done", None).unwrap().len(), 1);
}

const WITH_ME: &str = r#"
mode: paper
claude_money: own_book
autonomy:
  bot1: {paper: auto, live: alerts}
  bot1_ai: {paper: alerts, live: alerts}
  me: {paper: auto, live: alerts}
paper_money: {bot1: 5000, bot1_ai: 5000, me: 5000}
limits:
  bot1: {per_order: 3000, per_day: 4000}
  bot1_ai: {per_order: 3000, per_day: 4000}
  me: {per_order: 3000, per_day: 4000}
"#;

impl World {
    fn key(&self, strategy: &str) -> Arc<engine::BookKey> {
        let mut keys = self.keys.lock().unwrap();
        keys.entry(strategy.to_string())
            .or_insert_with(|| Arc::new(self.engine.claim(strategy).unwrap()))
            .clone()
    }
}

#[tokio::test]
async fn a_preview_runs_the_checks_and_saves_and_sends_nothing() {
    let w = world_with(10, 0, WITH_ME, |_| {});
    let i = limit("me", "QQQM", Side::Buy, 3, 100.0);
    let p = w.engine.preview(&w.key("me"), &i).await.unwrap();
    let engine::Previewed::Passed {
        order_ref,
        preview,
        est_cost,
        notices,
    } = p
    else {
        panic!("{p:?}")
    };
    assert_eq!(order_ref, "me-20261127-QQQM-BUY");
    assert_eq!(preview.commission, Some(1.0));
    assert!(est_cost > 1.0 && notices.is_empty());
    assert_eq!(w.port.previews.load(Ordering::SeqCst), 1);
    assert!(w.port.placed.lock().unwrap().is_empty());
    assert_eq!(w.store.count("orders").unwrap(), 0);
    assert_eq!(w.store.count("skips").unwrap(), 0);
    let big = limit("me", "QQQM", Side::Buy, 40, 100.0);
    let p = w.engine.preview(&w.key("me"), &big).await.unwrap();
    assert!(matches!(
        p,
        engine::Previewed::Refused {
            reason: SkipReason::OverOrderLimit,
            ..
        }
    ));
    let alerts_mode = limit("bot1_ai", "QQQM", Side::Buy, 1, 100.0);
    let p = w
        .engine
        .preview(&w.key("bot1_ai"), &alerts_mode)
        .await
        .unwrap();
    assert!(matches!(
        p,
        engine::Previewed::Refused {
            reason: SkipReason::AutonomyAlerts,
            ..
        }
    ));
    assert_eq!(w.store.count("skips").unwrap(), 0);
    assert!(w.msgs.sent().is_empty());
    assert!(w.engine.preview(&w.key("me"), &alerts_mode).await.is_err());
}

#[tokio::test]
async fn an_excluded_ticker_on_my_book_is_a_notice_then_one_allowed_trade() {
    let w = world_with(10, 0, WITH_ME, |_| {});
    let i = limit("me", "MSFT", Side::Buy, 1, 100.0);
    let p = w.engine.preview(&w.key("me"), &i).await.unwrap();
    let engine::Previewed::Passed { notices, .. } = p else {
        panic!("{p:?}")
    };
    assert!(notices[0].contains("exclusion list"), "{notices:?}");
    assert_eq!(
        reason(&w.engine.submit(&w.key("me"), &i).await.unwrap()),
        SkipReason::Excluded
    );
    let id = w
        .engine
        .add_allowance("me", "MSFT", "Go ahead", "test")
        .unwrap()
        .0;
    let r = sent_ref(&w.engine.submit(&w.key("me"), &i).await.unwrap());
    assert_eq!(r, "me-20261127-MSFT-BUY");
    assert!(!w.store.use_allowance(id, "again").unwrap());
    assert_eq!(
        w.store
            .open_allowance("me", Mode::Paper, "MSFT", w.engine.now())
            .unwrap(),
        None
    );
}

#[tokio::test]
async fn a_bot_trades_an_excluded_ticker_only_with_an_allowance() {
    let w = world_with(10, 0, WITH_ME, |_| {});
    let i = limit("bot1", "MSFT", Side::Buy, 1, 100.0);
    let p = w.engine.preview(&w.key("bot1"), &i).await.unwrap();
    assert!(matches!(
        p,
        engine::Previewed::Refused {
            reason: SkipReason::Excluded,
            ..
        }
    ));
    w.engine
        .add_allowance("me", "MSFT", "test", "test")
        .unwrap();
    assert_eq!(reason(&w.submit(&i).await.unwrap()), SkipReason::Excluded);
    w.engine
        .add_allowance("bot1", "MSFT", "test", "test")
        .unwrap();
    sent_ref(&w.submit(&i).await.unwrap());
    assert_eq!(
        w.store
            .open_allowance("bot1", Mode::Paper, "MSFT", w.engine.now())
            .unwrap(),
        None
    );
}

#[tokio::test]
async fn a_fill_booked_by_hand_clears_the_halt_only_when_the_books_match() {
    let mut w = world_with(10, 0, WITH_ME, |_| {});
    w.engine.gone_after = chrono::Duration::zero();
    let r = sent_ref(&w.submit(&buy(2)).await.unwrap());
    w.port.open.lock().unwrap().clear();
    *w.port.positions.lock().unwrap() = vec![pos("QQQM", 2.0)];
    w.engine.connect_check().await.unwrap();
    assert!(!w.store.halts(Some("bot1"), Mode::Paper).unwrap().is_empty());

    let t = "2026-11-27T14:30:00Z";
    let m = w
        .engine
        .book_manual_fill(&r, 1.0, 99.5, 1.0, t, false, None, "test")
        .await
        .unwrap();
    assert_eq!(m.outcome, store::FillOutcome::Booked);
    assert!(!m.reconcile.as_ref().unwrap().is_empty());
    assert!(!m.halts.is_empty());
    let again = w
        .engine
        .book_manual_fill(&r, 1.0, 99.5, 1.0, t, false, None, "test")
        .await
        .unwrap_err();
    assert!(again.to_string().contains("already has a fill"), "{again}");
    assert!(
        w.engine
            .book_manual_fill(
                &r,
                1.0,
                99.5,
                1.0,
                "2026-11-27T14:30:01Z",
                false,
                None,
                "test"
            )
            .await
            .is_err()
    );
    let m = w
        .engine
        .book_manual_fill(
            &r,
            1.0,
            99.5,
            1.0,
            "2026-11-27T14:30:01Z",
            true,
            None,
            "test",
        )
        .await
        .unwrap();
    assert_eq!(m.reconcile, Some(vec![]));
    assert!(m.halts.is_empty(), "{:?}", m.halts);
    assert_eq!(w.store.position("bot1", Mode::Paper, "QQQM").unwrap(), 2.0);
    assert!(
        w.engine
            .book_manual_fill(
                &r,
                1.0,
                99.5,
                1.0,
                "2026-11-27T14:30:02Z",
                true,
                None,
                "test"
            )
            .await
            .is_err()
    );
}

#[tokio::test]
async fn a_fill_the_broker_still_lists_is_not_booked_by_hand() {
    let w = world_with(10, 0, WITH_ME, |_| {});
    let r = sent_ref(&w.submit(&buy(2)).await.unwrap());
    w.port
        .execs
        .lock()
        .unwrap()
        .push(exec(&r, "QQQM", Side::Buy, 2.0, 100.0, None));
    let e = w
        .engine
        .book_manual_fill(
            &r,
            2.0,
            100.0,
            1.0,
            "2026-11-27T14:30:00Z",
            false,
            None,
            "test",
        )
        .await
        .unwrap_err();
    assert!(
        e.to_string().contains("still lists") || e.to_string().contains("not an order a fill"),
        "{e}"
    );
    assert!(
        w.engine
            .book_manual_fill(
                "nope",
                1.0,
                1.0,
                1.0,
                "2026-11-27T14:30:00Z",
                false,
                None,
                "test"
            )
            .await
            .is_err()
    );
    assert!(
        w.engine
            .book_manual_fill(
                &r,
                1.5,
                1.0,
                1.0,
                "2026-11-27T14:30:00Z",
                false,
                None,
                "test"
            )
            .await
            .is_err()
    );
    assert!(
        w.engine
            .book_manual_fill(
                &r,
                1.0,
                1.0,
                1.0,
                "2099-01-01T00:00:00Z",
                false,
                None,
                "test"
            )
            .await
            .is_err()
    );
    assert_eq!(w.store.fills(Mode::Paper, &r).unwrap().len(), 0);
}

#[tokio::test]
async fn a_fill_landing_during_the_read_back_is_not_a_false_halt() {
    let mut w = world_with(10, 0, WITH_ME, |_| {});
    w.engine.gone_after = chrono::Duration::zero();
    let r = sent_ref(&w.submit(&buy(2)).await.unwrap());
    *w.port.positions.lock().unwrap() = vec![pos("QQQM", 2.0)];
    w.port.land_at_positions.lock().unwrap().push(exec(
        &r,
        "QQQM",
        Side::Buy,
        2.0,
        100.0,
        Some(1.0),
    ));
    w.engine.connect_check().await.unwrap();
    assert!(w.store.halts(None, Mode::Paper).unwrap().is_empty());
    assert!(w.store.notes("fill_not_readable", None).unwrap().is_empty());
    assert_eq!(w.store.position("bot1", Mode::Paper, "QQQM").unwrap(), 2.0);
    assert!(w.engine.last_reconcile().is_empty());
}

#[tokio::test]
async fn a_fill_landing_during_the_second_look_is_not_a_false_halt() {
    let mut w = world_with(10, 0, WITH_ME, |_| {});
    w.engine.gone_after = chrono::Duration::zero();
    let r = sent_ref(&w.submit(&buy(2)).await.unwrap());
    *w.port.positions.lock().unwrap() = vec![pos("QQQM", 2.0)];
    w.port.land_on_read.store(2, SeqCst);
    w.port.land_at_positions.lock().unwrap().push(exec(
        &r,
        "QQQM",
        Side::Buy,
        2.0,
        100.0,
        Some(1.0),
    ));
    w.engine.connect_check().await.unwrap();
    assert_eq!(w.port.positions_reads.load(SeqCst), 2, "two looks");
    assert!(
        w.store.halts(None, Mode::Paper).unwrap().is_empty(),
        "{:?}",
        w.store.halts(None, Mode::Paper).unwrap()
    );
    w.engine.connect_check().await.unwrap();
    assert_eq!(w.store.position("bot1", Mode::Paper, "QQQM").unwrap(), 2.0);
    assert!(w.store.halts(None, Mode::Paper).unwrap().is_empty());
}

#[tokio::test]
async fn the_screens_read_back_gives_way_to_a_run() {
    let w = world_with(10, 0, WITH_ME, |_| {});
    let port = w.port.clone();
    let store = w.store.clone();
    let engine = Arc::new(w.engine);
    let gate = Arc::new(tokio::sync::Notify::new());
    *port.positions_gate.lock().unwrap() = Some(gate.clone());
    let e2 = engine.clone();
    let screen = tokio::spawn(async move {
        e2.read_back_for_screen(
            std::time::Duration::ZERO,
            std::time::Duration::from_secs(10),
        )
        .await
    });
    while port.positions_reads.load(SeqCst) < 1 {
        tokio::task::yield_now().await;
    }
    let e3 = engine.clone();
    let run = tokio::spawn(async move { e3.sync().await });
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
    *port.positions_gate.lock().unwrap() = None;
    gate.notify_one();
    let ran = tokio::time::timeout(std::time::Duration::from_secs(5), run)
        .await
        .expect("the run is not held up")
        .unwrap();
    assert!(ran.is_ok(), "{ran:?}");
    let _ = screen.await.unwrap();
    assert_eq!(port.positions_reads.load(SeqCst), 2);
    assert!(store.halts(None, Mode::Paper).unwrap().is_empty());

    let gate = Arc::new(tokio::sync::Notify::new());
    *port.positions_gate.lock().unwrap() = Some(gate.clone());
    let e4 = engine.clone();
    let run = tokio::spawn(async move { e4.sync().await });
    while port.positions_reads.load(SeqCst) < 3 {
        tokio::task::yield_now().await;
    }
    let t = std::time::Instant::now();
    let rb = engine
        .read_back_for_screen(
            std::time::Duration::ZERO,
            std::time::Duration::from_secs(10),
        )
        .await;
    assert!(!rb.ran_now);
    assert!(t.elapsed() < std::time::Duration::from_secs(2));
    *port.positions_gate.lock().unwrap() = None;
    gate.notify_one();
    run.await.unwrap().unwrap();
}

#[tokio::test]
async fn reconcile_actions_give_way_to_a_waiting_run() {
    let w = gldm_pair(100.0);
    w.engine.sync().await.unwrap();
    let port = w.port.clone();
    let store = w.store.clone();
    let engine = Arc::new(w.engine);
    let cash = store.book("bot1", Mode::Paper).unwrap().unwrap().cash;
    let gate = Arc::new(tokio::sync::Notify::new());
    *port.positions_gate.lock().unwrap() = Some(gate.clone());
    let reads = port.positions_reads.load(SeqCst);
    let e2 = engine.clone();
    let action = tokio::spawn(async move {
        e2.set_cash(
            "bot1",
            store::CashHow::Add,
            100.0,
            store::CashReason::Correction,
            "J",
        )
        .await
    });
    while port.positions_reads.load(SeqCst) <= reads {
        tokio::task::yield_now().await;
    }
    let e3 = engine.clone();
    let run = tokio::spawn(async move { e3.sync().await });
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
    *port.positions_gate.lock().unwrap() = None;
    gate.notify_one();
    let ran = tokio::time::timeout(std::time::Duration::from_secs(5), run)
        .await
        .expect("the run is not held up")
        .unwrap();
    assert!(ran.is_ok(), "{ran:?}");
    let e = action.await.unwrap().unwrap_err();
    assert!(format!("{e:#}").contains("gave way"), "{e:#}");
    assert_eq!(
        store.book("bot1", Mode::Paper).unwrap().unwrap().cash,
        cash,
        "nothing written"
    );
    assert_eq!(store.count("book_adjustments").unwrap(), 0);

    let gate = Arc::new(tokio::sync::Notify::new());
    *port.positions_gate.lock().unwrap() = Some(gate.clone());
    let reads = port.positions_reads.load(SeqCst);
    let e4 = engine.clone();
    let first = tokio::spawn(async move { e4.sync().await });
    while port.positions_reads.load(SeqCst) <= reads {
        tokio::task::yield_now().await;
    }
    let e5 = engine.clone();
    let second = tokio::spawn(async move { e5.sync().await });
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
    let t = std::time::Instant::now();
    let e = engine.reconcile_look("GLDM").await.unwrap_err();
    assert!(format!("{e:#}").contains("goes first"), "{e:#}");
    assert!(t.elapsed() < std::time::Duration::from_secs(2));
    assert_eq!(port.positions_reads.load(SeqCst), reads + 1);
    *port.positions_gate.lock().unwrap() = None;
    gate.notify_one();
    first.await.unwrap().unwrap();
    second.await.unwrap().unwrap();
}

#[tokio::test]
async fn a_change_made_around_the_program_is_said_once() {
    let base = world_with(10, 0, WITH_ME, |_| {});
    let db = base.dir.path().join("data/station.db");
    std::fs::create_dir_all(db.parent().unwrap()).unwrap();
    let file_store = Arc::new(Store::open(&db).unwrap());
    let settings = Settings::load(base.dir.path()).unwrap();
    let mut eng = Engine::new(
        &settings,
        &settings.live_switch(),
        file_store.clone(),
        base.port.clone(),
        base.msgs.clone(),
        Arc::new(Utc::now),
    )
    .unwrap();
    eng.confirm_after = std::time::Duration::ZERO;
    let w = World {
        keys: Default::default(),
        dir: base.dir,
        engine: eng,
        port: base.port,
        msgs: base.msgs,
        store: file_store,
    };
    let raw = rusqlite::Connection::open(&db).unwrap();
    w.store
        .set_screen_hash_once("$argon2id$first", "test")
        .unwrap();
    let said = |w: &World| {
        w.msgs
            .sent()
            .iter()
            .filter(|m| m.contains("changed around the program"))
            .count()
    };
    assert_eq!(w.engine.check_store_seal().await.unwrap(), None);
    assert!(w.dir.path().join("data/seal.key").exists());
    assert_eq!(w.engine.check_store_seal().await.unwrap(), None);
    let mut l = std::collections::BTreeMap::new();
    l.insert(
        "bot1".to_string(),
        station_core::Limits {
            per_order: 500.0,
            per_day: 900.0,
        },
    );
    w.engine
        .change_limits(&l, &Default::default(), "Jeszie (screen)")
        .unwrap();
    assert_eq!(w.engine.check_store_seal().await.unwrap(), None);
    w.store
        .replace_screen_hash("$argon2id$new", "reset", "server terminal (user t)")
        .unwrap();
    engine::seal::reseal(w.dir.path(), &w.store, "reset").unwrap();
    assert_eq!(w.engine.check_store_seal().await.unwrap(), None);
    assert_eq!(said(&w), 0);
    raw.execute_batch(
        "UPDATE limit_settings SET value = '\"auto\"' WHERE key = 'autonomy_paper.me'",
    )
    .unwrap();
    raw
        .execute_batch(
            "UPDATE limit_settings SET value = '{\"per_order\":1000000.0,\"per_day\":1000000.0}' WHERE key = 'limits.bot1'",
        )
        .unwrap();
    let text = w.engine.check_store_seal().await.unwrap().expect("said");
    assert!(text.contains("limits.bot1"), "{text}");
    assert!(text.contains("1000000"), "{text}");
    assert_eq!(said(&w), 1);
    assert!(
        !w.store
            .notes("store_outside_change", None)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        w.store
            .query_json(
                "SELECT id FROM changes WHERE what = 'store_outside_change'",
                &[]
            )
            .unwrap()
            .len(),
        1
    );
    assert_eq!(w.engine.check_store_seal().await.unwrap(), None);
    assert_eq!(said(&w), 1);
    raw.execute_batch("UPDATE screen_auth SET hash = '$argon2id$mine'")
        .unwrap();
    let text = w.engine.check_store_seal().await.unwrap().expect("said");
    assert!(text.contains("password was replaced"), "{text}");
    assert_eq!(said(&w), 2);
    let settings = Settings::load(w.dir.path()).unwrap();
    let again = Engine::new(
        &settings,
        &settings.live_switch(),
        w.store.clone(),
        w.port.clone(),
        w.msgs.clone(),
        Arc::new(Utc::now),
    )
    .unwrap();
    assert_eq!(again.check_store_seal().await.unwrap(), None);
    assert_eq!(said(&w), 2);
    std::fs::remove_file(w.dir.path().join("data/seal.key")).unwrap();
    raw
        .execute_batch(
            "UPDATE limit_settings SET value = '{\"per_order\":7.0,\"per_day\":9.0}' WHERE key = 'limits.bot1'",
        )
        .unwrap();
    let text = again.check_store_seal().await.unwrap().expect("said");
    assert!(text.contains("seal key"), "{text}");
    assert!(text.contains("limits.bot1"), "{text}");
    assert_eq!(again.check_store_seal().await.unwrap(), None, "said once");
    std::fs::remove_file(w.dir.path().join("data/seal.key")).unwrap();
    raw.execute_batch("DELETE FROM store_seal").unwrap();
    let text = again.check_store_seal().await.unwrap().expect("said");
    assert!(text.contains("both gone"), "{text}");
    assert_eq!(again.check_store_seal().await.unwrap(), None, "said once");
}

#[tokio::test]
async fn a_filled_order_of_today_waits_for_its_fill_without_an_alert() {
    let mut w = world_with(10, 0, WITH_ME, |_| {});
    w.engine.gone_after = chrono::Duration::zero();
    let r = sent_ref(&w.submit(&buy(2)).await.unwrap());
    let mut done = w.port.open.lock().unwrap().remove(0);
    done.status = "Filled".into();
    w.port.completed.lock().unwrap().push(done);
    *w.port.positions.lock().unwrap() = vec![pos("QQQM", 2.0)];
    w.engine.connect_check().await.unwrap();
    assert!(w.store.notes("fill_not_readable", None).unwrap().is_empty());
    assert!(w.store.halts(None, Mode::Paper).unwrap().is_empty());
    assert_eq!(
        w.store
            .order_by_ref(Mode::Paper, &r)
            .unwrap()
            .unwrap()
            .status,
        "working"
    );
}

#[tokio::test]
async fn my_missed_fill_halts_my_book_only_and_the_bots_exit_goes() {
    let mut w = world_with(10, 0, WITH_ME, |_| {});
    w.engine.gone_after = chrono::Duration::zero();
    let b = sent_ref(&w.submit(&buy(2)).await.unwrap());
    w.port
        .execs
        .lock()
        .unwrap()
        .push(exec(&b, "QQQM", Side::Buy, 2.0, 100.0, Some(1.0)));
    *w.port.positions.lock().unwrap() = vec![pos("QQQM", 2.0)];
    w.port.open.lock().unwrap().clear();
    w.engine.connect_check().await.unwrap();
    assert_eq!(w.store.position("bot1", Mode::Paper, "QQQM").unwrap(), 2.0);
    let m = sent_ref(
        &w.engine
            .submit(&w.key("me"), &limit("me", "QQQM", Side::Buy, 1, 100.0))
            .await
            .unwrap(),
    );
    w.port.open.lock().unwrap().clear();
    *w.port.positions.lock().unwrap() = vec![pos("QQQM", 3.0)];
    w.engine.connect_check().await.unwrap();
    assert_eq!(
        w.store
            .order_by_ref(Mode::Paper, &m)
            .unwrap()
            .unwrap()
            .status,
        "gone"
    );
    assert!(!w.store.halts(Some("me"), Mode::Paper).unwrap().is_empty());
    assert!(w.store.halts(Some("bot1"), Mode::Paper).unwrap().is_empty());
    let h = &w.store.halts(Some("me"), Mode::Paper).unwrap()[0];
    assert!(h.detail.contains("Halted: me only"), "{}", h.detail);
    assert!(h.detail.contains("bot1 keep trading"), "{}", h.detail);
    let exit = w
        .submit(&limit("bot1", "QQQM", Side::Sell, 2, 100.0))
        .await
        .unwrap();
    sent_ref(&exit);
    *w.port.positions.lock().unwrap() = vec![pos("QQQM", 8.0)];
    w.engine.connect_check().await.unwrap();
    assert!(!w.store.halts(Some("bot1"), Mode::Paper).unwrap().is_empty());
}

#[tokio::test]
async fn a_fill_by_hand_needs_the_brokers_gap_and_can_be_taken_back() {
    let mut w = world_with(10, 0, WITH_ME, |_| {});
    let t = "2026-11-27T14:30:00Z";
    let r = sent_ref(&w.submit(&buy(2)).await.unwrap());
    let e = w
        .engine
        .book_manual_fill(&r, 2.0, 99.0, 1.0, t, false, None, "test")
        .await
        .unwrap_err();
    assert!(e.to_string().contains("not an order a fill"), "{e}");
    w.engine.gone_after = chrono::Duration::zero();
    w.port.open.lock().unwrap().clear();
    w.engine.connect_check().await.unwrap();
    let e = w
        .engine
        .book_manual_fill(&r, 2.0, 99.0, 1.0, t, false, None, "test")
        .await
        .unwrap_err();
    assert!(e.to_string().contains("does not close that gap"), "{e}");
    *w.port.positions.lock().unwrap() = vec![pos("QQQM", 2.0)];
    for (p, c, why) in [
        (990.0, 1.0, "limited to"),
        (60.0, 1.0, "30%"),
        (99.0, 50.0, "more than IBKR charges"),
    ] {
        let e = w
            .engine
            .book_manual_fill(&r, 2.0, p, c, t, false, None, "test")
            .await
            .unwrap_err();
        assert!(e.to_string().contains(why), "{e}");
    }
    let cash0 = w.store.book("bot1", Mode::Paper).unwrap().unwrap().cash;
    let m = w
        .engine
        .book_manual_fill(&r, 2.0, 99.0, 1.0, t, false, None, "test")
        .await
        .unwrap();
    assert_eq!(m.reconcile, Some(vec![]));
    assert_eq!(w.store.notes("manual_fill", Some(&r)).unwrap().len(), 1);
    assert!(
        w.engine
            .book_manual_fill(&r, 2.0, 99.0, 1.0, t, true, None, "test")
            .await
            .is_err()
    );
    let back = w
        .engine
        .take_back_manual_fill(&m.exec_id, "typed into the wrong order", "test")
        .await
        .unwrap();
    assert_eq!(
        w.store.book("bot1", Mode::Paper).unwrap().unwrap().cash,
        cash0
    );
    assert_eq!(w.store.position("bot1", Mode::Paper, "QQQM").unwrap(), 0.0);
    assert!(!back.reconcile.unwrap().is_empty());
}

#[tokio::test]
async fn a_hand_fill_goes_only_to_the_book_whose_gap_it_is() {
    let mut w = world_with(10, 0, WITH_ME, |_| {});
    let t = "2026-11-27T14:30:00Z";
    w.engine.gone_after = chrono::Duration::zero();
    let r1 = sent_ref(&w.submit(&buy(2)).await.unwrap());
    let mut mine = buy(2);
    mine.strategy = "me".into();
    let r2 = sent_ref(&w.submit(&mine).await.unwrap());
    w.port.open.lock().unwrap().clear();
    *w.port.positions.lock().unwrap() = vec![pos("QQQM", 2.0)];
    w.engine.connect_check().await.unwrap();
    let e = w
        .engine
        .book_manual_fill(&r2, 2.0, 99.0, 1.0, t, false, None, "test")
        .await
        .unwrap_err();
    assert!(e.to_string().contains("order reference exactly"), "{e}");
    let e = w
        .engine
        .book_manual_fill(&r2, 2.0, 99.0, 1.0, t, false, Some(&r1), "test")
        .await
        .unwrap_err();
    assert!(e.to_string().contains("order reference exactly"), "{e}");
    assert_eq!(w.store.position("me", Mode::Paper, "QQQM").unwrap(), 0.0);
    w.engine
        .book_manual_fill(&r1, 2.0, 99.0, 1.0, t, false, Some(&r1), "test")
        .await
        .unwrap();
    assert_eq!(w.store.position("bot1", Mode::Paper, "QQQM").unwrap(), 2.0);
    assert_eq!(w.store.position("me", Mode::Paper, "QQQM").unwrap(), 0.0);
    assert!(
        w.engine
            .book_manual_fill(&r2, 2.0, 99.0, 1.0, t, false, Some(&r2), "test")
            .await
            .is_err()
    );
}

#[tokio::test]
async fn limits_change_only_through_the_store_and_approve_is_refused() {
    let w = world_with(10, 0, WITH_ME, |_| {});
    let lim = |o, d| station_core::Limits {
        per_order: o,
        per_day: d,
    };
    let e = w
        .engine
        .change_limits(
            &Default::default(),
            &[("bot1".to_string(), station_core::Autonomy::Approve)].into(),
            "test",
        )
        .unwrap_err();
    assert!(e.to_string().contains("approve cannot be picked"), "{e}");
    let done = w
        .engine
        .change_limits(
            &[("bot1".to_string(), lim(100.0, 200.0))].into(),
            &[("bot1".to_string(), station_core::Autonomy::Alerts)].into(),
            "test",
        )
        .unwrap();
    assert_eq!(done.len(), 2);
    assert_eq!(w.engine.settings_now().limits["bot1"], lim(100.0, 200.0));
    let text = WITH_ME.replace(
        "bot1: {per_order: 3000, per_day: 4000}",
        "bot1: {per_order: 900000, per_day: 900000}",
    );
    std::fs::write(w.dir.path().join("config/system.yaml"), &text).unwrap();
    let file = station_core::SystemSettings::read(w.dir.path()).unwrap();
    w.engine.reload(&file).unwrap();
    assert_eq!(w.engine.settings_now().limits["bot1"], lim(100.0, 200.0));
    assert!(w.engine.file_differences(&file)[0].contains("a file edit does not change them"));
    let whats: Vec<String> = w
        .store
        .query_json(
            "SELECT what FROM changes WHERE what != 'settings_seeded'",
            &[],
        )
        .unwrap()
        .iter()
        .map(|r| r["what"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(whats, ["limits", "autonomy"]);
}

#[tokio::test]
async fn a_broken_exclusion_file_falls_back_to_the_last_good_copy() {
    let w = world_with(10, 0, WITH_ME, |_| {});
    assert!(w.engine.exclusions().unwrap().1.is_none());
    std::fs::write(
        w.dir.path().join("config/exclusions.yaml"),
        "items: [broken\n",
    )
    .unwrap();
    let (x, why) = w.engine.exclusions().unwrap();
    assert!(x.blocking("MSFT").is_some());
    assert!(why.unwrap().contains("last copy"));
    assert_eq!(
        reason(
            &w.submit(&limit("bot1", "MSFT", Side::Buy, 1, 100.0))
                .await
                .unwrap()
        ),
        SkipReason::Excluded
    );
    assert!(
        w.msgs
            .sent()
            .iter()
            .any(|m| m.contains("exclusions.yaml cannot be read"))
    );
}

#[tokio::test]
async fn a_store_that_takes_no_write_sends_and_cancels_nothing() {
    let w = world_with(10, 0, WITH_ME, |_| {});
    let mut entry = buy(2);
    entry.stop = Some(90.0);
    let r = sent_ref(&w.submit(&entry).await.unwrap());
    w.port
        .execs
        .lock()
        .unwrap()
        .push(exec(&r, "QQQM", Side::Buy, 2.0, 100.0, Some(1.0)));
    *w.port.positions.lock().unwrap() = vec![pos("QQQM", 2.0)];
    w.engine.connect_check().await.unwrap();
    let open_before = w.port.open.lock().unwrap().len();
    let placed_before = w.port.placed.lock().unwrap().len();
    w.store.refuse_writes_for_tests(true).unwrap();
    assert!(
        w.submit(&limit("bot1", "QQQM", Side::Sell, 2, 100.0))
            .await
            .is_err()
    );
    assert!(w.submit(&buy(1)).await.is_err());
    w.store.refuse_writes_for_tests(false).unwrap();
    assert_eq!(w.port.placed.lock().unwrap().len(), placed_before);
    assert_eq!(
        w.port.open.lock().unwrap().len(),
        open_before,
        "the stop is still at the broker"
    );
}

#[tokio::test]
async fn only_a_recent_order_on_the_gaps_side_narrows_a_halt() {
    let mut w = world_with(10, 0, WITH_ME, |_| {});
    w.engine.gone_after = chrono::Duration::zero();
    let b = sent_ref(&w.submit(&buy(2)).await.unwrap());
    w.port
        .execs
        .lock()
        .unwrap()
        .push(exec(&b, "QQQM", Side::Buy, 2.0, 100.0, Some(1.0)));
    *w.port.positions.lock().unwrap() = vec![pos("QQQM", 2.0)];
    w.port.open.lock().unwrap().clear();
    w.engine.connect_check().await.unwrap();
    let m = sent_ref(
        &w.engine
            .submit(&w.key("me"), &limit("me", "QQQM", Side::Buy, 1, 100.0))
            .await
            .unwrap(),
    );
    w.port.open.lock().unwrap().clear();
    *w.port.positions.lock().unwrap() = vec![pos("QQQM", 1.0)];
    w.engine.connect_check().await.unwrap();
    assert_eq!(
        w.store
            .order_by_ref(Mode::Paper, &m)
            .unwrap()
            .unwrap()
            .status,
        "gone"
    );
    assert!(!w.store.halts(Some("bot1"), Mode::Paper).unwrap().is_empty());
    assert!(!w.store.halts(Some("me"), Mode::Paper).unwrap().is_empty());
}

#[tokio::test]
async fn an_old_unsettled_order_does_not_absorb_a_fresh_gap() {
    let w = world_with(10, 0, WITH_ME, |_| {});
    w.store
        .insert_order(&store::NewOrder {
            strategy: "me".into(),
            mode: Mode::Paper,
            version: "v".into(),
            order_ref: "me-20261102-QQQM-BUY".into(),
            parent_ref: None,
            session_day: "2026-11-02".into(),
            symbol: "QQQM".into(),
            side: Side::Buy,
            shares: 5.0,
            order_type: "LMT".into(),
            limit_price: Some(100.0),
            stop_price: None,
            est_price: 100.0,
        })
        .unwrap();
    w.store
        .update_order(Mode::Paper, "me-20261102-QQQM-BUY", "gone", None, "")
        .unwrap();
    hold(&w, 2.0);
    *w.port.positions.lock().unwrap() = vec![pos("QQQM", 5.0)];
    w.engine.connect_check().await.unwrap();
    assert!(!w.store.halts(Some("bot1"), Mode::Paper).unwrap().is_empty());
}

#[tokio::test]
async fn an_order_whose_fill_lands_mid_read_is_not_called_gone() {
    let mut w = world_with(10, 0, WITH_ME, |_| {});
    w.engine.gone_after = chrono::Duration::zero();
    let r = sent_ref(&w.submit(&buy(2)).await.unwrap());
    let before = w.msgs.sent().len();
    w.port.open.lock().unwrap().clear();
    *w.port.positions.lock().unwrap() = vec![pos("QQQM", 2.0)];
    w.port.land_at_positions.lock().unwrap().push(exec(
        &r,
        "QQQM",
        Side::Buy,
        2.0,
        100.0,
        Some(1.0),
    ));
    w.engine.connect_check().await.unwrap();
    assert_eq!(w.msgs.sent().len(), before, "{:?}", w.msgs.sent());
    assert_eq!(w.store.position("bot1", Mode::Paper, "QQQM").unwrap(), 2.0);
    assert_eq!(
        w.store
            .order_by_ref(Mode::Paper, &r)
            .unwrap()
            .unwrap()
            .status,
        "filled"
    );
    assert!(w.store.halts(None, Mode::Paper).unwrap().is_empty());
}

#[allow(clippy::too_many_arguments)]
fn live_order(
    w: &World,
    r: &str,
    day: &str,
    symbol: &str,
    side: Side,
    shares: f64,
    kind: &str,
    est: f64,
) {
    w.store
        .insert_order(&store::NewOrder {
            strategy: "bot1".into(),
            mode: Mode::Live,
            version: "v".into(),
            order_ref: r.into(),
            parent_ref: None,
            session_day: day.into(),
            symbol: symbol.into(),
            side,
            shares,
            order_type: kind.into(),
            limit_price: None,
            stop_price: (kind == "STP").then_some(est * 0.9),
            est_price: est,
        })
        .unwrap();
}

fn broker_order(
    id: i32,
    r: &str,
    symbol: &str,
    side: &str,
    shares: f64,
    kind: &str,
    status: &str,
) -> OpenOrder {
    OpenOrder {
        order_id: id,
        parent_id: 0,
        order_ref: r.into(),
        symbol: symbol.into(),
        side: side.into(),
        shares,
        order_type: kind.into(),
        status: status.into(),
        aux_price: None,
    }
}

#[tokio::test]
async fn a_missed_live_stop_fill_and_a_sell_beside_their_own_shares_clear_from_missed_fill() {
    let w = world();
    let settings = Settings::load(w.dir.path()).unwrap();
    let live_port = Arc::new(FakePort::default());
    *live_port.account_id.lock().unwrap() = Some("U7654321".into());
    let at = calendar::ny_time(day(), 10, 0);
    let mut live = Engine::new(
        &settings,
        &station_core::LiveSwitch {
            mode: Mode::Live,
            mismatch: None,
        },
        w.store.clone(),
        live_port.clone(),
        w.msgs.clone(),
        Arc::new(move || at),
    )
    .unwrap();
    live.gone_after = chrono::Duration::zero();
    live.confirm_after = std::time::Duration::ZERO;
    w.engine
        .set_strategy_mode("bot1", Mode::Live, "test")
        .unwrap();
    w.engine
        .set_live_autonomy("bot1", station_core::Autonomy::Auto, "test")
        .unwrap();
    w.engine
        .set_live_book_money("bot1", 20000.0, "test")
        .unwrap();
    live.reload(&settings.system).unwrap();
    for (r, sym, sh, px) in [
        ("seed-g", "GLDM", 69.0, 72.0),
        ("seed-q", "QQQM", 10.0, 100.0),
    ] {
        live_order(&w, r, "2026-10-15", sym, Side::Buy, sh, "MKT", px);
        w.store
            .record_fill(&store::Fill {
                mode: Mode::Live,
                order_ref: r.into(),
                exec_id: format!("{r}-x"),
                symbol: sym.into(),
                side: Side::Buy,
                shares: sh,
                price: px,
                commission: 1.0,
                filled_at: "2026-11-25T15:00:00Z".into(),
            })
            .unwrap();
    }
    let stop = "bot1-20261015-GLDM-STOP";
    let sell = "bot1-20261125-QQQM-SELL";
    live_order(
        &w,
        stop,
        "2026-10-15",
        "GLDM",
        Side::Sell,
        69.0,
        "STP",
        72.0,
    );
    live_order(
        &w,
        sell,
        "2026-11-25",
        "QQQM",
        Side::Sell,
        10.0,
        "LMT",
        100.0,
    );
    w.store
        .update_order(Mode::Live, stop, "working", Some(501), "Submitted")
        .unwrap();
    w.store
        .update_order(Mode::Live, sell, "working", Some(503), "Submitted")
        .unwrap();
    *live_port.open.lock().unwrap() = vec![
        broker_order(501, stop, "GLDM", "SELL", 69.0, "STP", "Submitted"),
        broker_order(503, sell, "QQQM", "SELL", 10.0, "LMT", "Submitted"),
    ];
    *live_port.positions.lock().unwrap() = vec![pos("GLDM", 69.0), pos("QQQM", 110.0)];
    live.connect_check().await.unwrap();
    assert!(w.store.halts(None, Mode::Live).unwrap().is_empty());
    assert_eq!(
        w.store.live_baseline().unwrap().unwrap().get("QQQM"),
        Some(&100.0),
        "Your own 100 QQQM are kept apart"
    );

    live_port.open.lock().unwrap().clear();
    *live_port.completed.lock().unwrap() = vec![
        broker_order(501, stop, "GLDM", "SELL", 69.0, "STP", "Filled"),
        broker_order(503, sell, "QQQM", "SELL", 10.0, "LMT", "Filled"),
    ];
    *live_port.positions.lock().unwrap() = vec![pos("QQQM", 100.0)];
    live.connect_check().await.unwrap();
    assert!(
        !w.store.halts(Some("bot1"), Mode::Live).unwrap().is_empty(),
        "the books and the broker differ: bot1 live is halted"
    );
    let listed: Vec<String> = w
        .store
        .manual_fill_candidates(Mode::Live)
        .unwrap()
        .into_iter()
        .map(|o| o.order_ref)
        .collect();
    assert!(
        listed.contains(&stop.to_string()),
        "the stop is listed: {listed:?}"
    );
    assert!(listed.contains(&sell.to_string()), "{listed:?}");

    let m = live
        .book_manual_fill(
            sell,
            10.0,
            100.5,
            1.0,
            "2026-11-25T19:00:00Z",
            false,
            None,
            "test",
        )
        .await
        .unwrap();
    assert_eq!(m.outcome, store::FillOutcome::Booked);
    assert_eq!(w.store.position("bot1", Mode::Live, "QQQM").unwrap(), 0.0);
    assert!(!m.halts.is_empty(), "GLDM still differs: {:?}", m.reconcile);
    let m = live
        .book_manual_fill(
            stop,
            69.0,
            64.8,
            1.0,
            "2026-11-25T19:30:00Z",
            false,
            None,
            "test",
        )
        .await
        .unwrap();
    assert_eq!(m.outcome, store::FillOutcome::Booked);
    assert_eq!(m.reconcile, Some(vec![]));
    assert!(m.halts.is_empty(), "{:?}", m.halts);
    assert_eq!(w.store.position("bot1", Mode::Live, "GLDM").unwrap(), 0.0);
    for (r, sh, px) in [(stop, 69.0, 64.8), (sell, 10.0, 100.5)] {
        assert!(
            live.book_manual_fill(r, sh, px, 1.0, "2026-11-25T19:45:00Z", true, None, "test")
                .await
                .is_err()
        );
    }
    let ghost = "bot1-20261125-QQQM-BUY";
    live_order(
        &w,
        ghost,
        "2026-11-25",
        "QQQM",
        Side::Buy,
        3.0,
        "LMT",
        100.0,
    );
    w.store
        .update_order(Mode::Live, ghost, "gone", None, "test")
        .unwrap();
    assert!(
        live.book_manual_fill(
            ghost,
            3.0,
            100.0,
            1.0,
            "2026-11-25T19:50:00Z",
            false,
            None,
            "test"
        )
        .await
        .is_err()
    );
    let cancelled = "bot1-20261125-XLY-STOP";
    live_order(
        &w,
        cancelled,
        "2026-11-25",
        "XLY",
        Side::Sell,
        4.0,
        "STP",
        100.0,
    );
    w.store
        .update_order(
            Mode::Live,
            cancelled,
            "cancelled",
            None,
            "cancelled by the engine",
        )
        .unwrap();
    assert!(
        !w.store
            .manual_fill_candidates(Mode::Live)
            .unwrap()
            .iter()
            .any(|o| o.order_ref == cancelled)
    );
    w.store
        .insert_order(&store::NewOrder {
            strategy: "bot1".into(),
            mode: Mode::Paper,
            version: "v".into(),
            order_ref: "bot1-20261015-GLDM-STOP".into(),
            parent_ref: None,
            session_day: "2026-10-15".into(),
            symbol: "GLDM".into(),
            side: Side::Sell,
            shares: 69.0,
            order_type: "STP".into(),
            limit_price: None,
            stop_price: Some(64.8),
            est_price: 72.0,
        })
        .unwrap();
    w.store
        .update_order(
            Mode::Paper,
            "bot1-20261015-GLDM-STOP",
            "filled",
            None,
            "test",
        )
        .unwrap();
    assert!(
        w.store
            .manual_fill_candidates(Mode::Paper)
            .unwrap()
            .iter()
            .all(|o| o.order_type != "STP")
    );
    w.engine
        .set_strategy_mode("bot1", Mode::Paper, "test")
        .unwrap();
}

#[tokio::test]
async fn a_switch_waits_until_the_book_is_empty_and_its_one_sale_checks_the_broker() {
    let w = world();
    hold_at(&w, "bot1_ai", "QQQM", 5.0, 100.0);
    hold_at(&w, "bot1", "QQQM", 3.0, 100.0);
    let key = w.engine.claim("bot1_ai").unwrap();
    let sell = limit("bot1_ai", "QQQM", Side::Sell, 5, 100.0);
    assert!(w.engine.submit_switch_sale(&key, &sell).await.is_err());
    let words = w
        .engine
        .request_mode("bot1_ai", Mode::Live, "test")
        .unwrap();
    assert!(words.contains("switching to live once"), "{words}");
    assert_eq!(w.engine.strategy_mode("bot1_ai").unwrap(), Mode::Paper);
    let waiting = w.engine.waiting_switches().unwrap();
    assert_eq!(waiting["bot1_ai"].to, Mode::Live);
    assert_eq!(
        reason(&w.engine.submit(&key, &sell).await.unwrap()),
        SkipReason::AutonomyAlerts
    );
    let buy_ai = limit("bot1_ai", "QQQM", Side::Buy, 1, 100.0);
    assert!(w.engine.submit_switch_sale(&key, &buy_ai).await.is_err());
    let too_many = limit("bot1_ai", "QQQM", Side::Sell, 6, 100.0);
    assert!(w.engine.submit_switch_sale(&key, &too_many).await.is_err());
    assert!(w.port.placed.lock().unwrap().is_empty());
    *w.port.positions.lock().unwrap() = vec![pos("QQQM", 3.0)];
    let out = w.engine.submit_switch_sale(&key, &sell).await.unwrap();
    assert_eq!(reason(&out), SkipReason::BooksMismatch);
    let Outcome::Skipped { detail, .. } = &out else {
        unreachable!()
    };
    assert!(
        detail.contains("holds 5 QQQM") && detail.contains("the broker holds 0"),
        "{detail}"
    );
    assert!(
        w.engine.waiting_switches().unwrap()["bot1_ai"]
            .why
            .contains("was not sent"),
        "the switch says why it waits"
    );
    *w.port.positions_error.lock().unwrap() = Some(BrokerError::Timeout("no answer".into()));
    assert!(w.engine.submit_switch_sale(&key, &sell).await.is_err());
    *w.port.positions_error.lock().unwrap() = None;
    *w.port.positions.lock().unwrap() = vec![pos("QQQM", 8.0)];
    let reads = || w.port.positions_reads.load(SeqCst);
    let at = reads();
    w.engine.sync().await.unwrap();
    let per_sync = reads() - at;
    w.port
        .positions_fail_at
        .store(reads() + per_sync + 1, SeqCst);
    let out = w.engine.submit_switch_sale(&key, &sell).await.unwrap();
    assert_eq!(reason(&out), SkipReason::BooksMismatch);
    let Outcome::Skipped { detail, .. } = &out else {
        unreachable!()
    };
    assert!(detail.contains("positions could not be read"), "{detail}");
    assert!(w.port.placed.lock().unwrap().is_empty());
    w.port.positions_fail_at.store(0, SeqCst);
    w.store
        .insert_order(&store::NewOrder {
            strategy: "bot1_ai".into(),
            mode: Mode::Paper,
            version: "v".into(),
            order_ref: "old-sell".into(),
            parent_ref: None,
            session_day: "2026-11-26".into(),
            symbol: "QQQM".into(),
            side: Side::Sell,
            shares: 5.0,
            order_type: "MOO".into(),
            limit_price: None,
            stop_price: None,
            est_price: 100.0,
        })
        .unwrap();
    w.store
        .update_order(Mode::Paper, "old-sell", "filled", None, "")
        .unwrap();
    let out = w.engine.submit_switch_sale(&key, &sell).await.unwrap();
    assert_eq!(reason(&out), SkipReason::BooksMismatch);
    w.store
        .update_order(Mode::Paper, "old-sell", "cancelled", None, "")
        .unwrap();
    assert!(w.port.placed.lock().unwrap().is_empty());
    assert!(matches!(
        w.engine.submit_switch_sale(&key, &sell).await.unwrap(),
        Outcome::Sent { .. }
    ));
    assert_eq!(w.port.placed.lock().unwrap().len(), 1);
    w.engine.sync().await.unwrap();
    assert_eq!(w.engine.strategy_mode("bot1_ai").unwrap(), Mode::Paper);
    let r = w.port.placed.lock().unwrap()[0].order_ref.clone();
    w.port.open.lock().unwrap().retain(|o| o.order_ref != r);
    w.port
        .execs
        .lock()
        .unwrap()
        .push(exec(&r, "QQQM", Side::Sell, 5.0, 100.0, Some(1.0)));
    *w.port.positions.lock().unwrap() = vec![pos("QQQM", 3.0)];
    w.engine.sync().await.unwrap();
    assert_eq!(w.engine.strategy_mode("bot1_ai").unwrap(), Mode::Live);
    assert!(w.engine.waiting_switches().unwrap().is_empty());
    assert!(w.store.mode_switch_rows().unwrap().is_empty());
    let marks = std::fs::read_to_string(w.dir.path().join("gateway/live_modes")).unwrap();
    assert!(!marks.contains("switch:"), "its mark is gone");
    assert!(
        w.msgs
            .sent()
            .iter()
            .any(|m| m.contains("bot1_ai is now live")),
        "{:?}",
        w.msgs.sent()
    );
    let words = w.engine.request_mode("bot1", Mode::Live, "test").unwrap();
    assert!(words.contains("switching"), "{words}");
    w.store
        .set_mode_switch(
            "claude",
            Mode::Live,
            "00",
            "2026-11-27T15:00:00Z",
            "x",
            "",
            "x",
        )
        .unwrap();
    assert!(!w.engine.waiting_switches().unwrap().contains_key("claude"));
    let words = w.engine.cancel_switch("bot1", "test").unwrap();
    assert!(words.contains("stays paper"), "{words}");
    assert_eq!(w.engine.strategy_mode("bot1").unwrap(), Mode::Paper);
    assert!(!w.engine.waiting_switches().unwrap().contains_key("bot1"));
    w.engine
        .request_mode("bot1_ai", Mode::Paper, "test")
        .unwrap();
    assert_eq!(w.engine.strategy_mode("bot1_ai").unwrap(), Mode::Paper);
}

#[tokio::test]
async fn a_switch_asked_with_a_buy_working_waits() {
    let w = world();
    w.store
        .insert_order(&store::NewOrder {
            strategy: "bot1".into(),
            mode: Mode::Paper,
            version: "v".into(),
            order_ref: "bot1-buy".into(),
            parent_ref: None,
            session_day: "2026-11-27".into(),
            symbol: "GLDM".into(),
            side: Side::Buy,
            shares: 69.0,
            order_type: "MOO".into(),
            limit_price: None,
            stop_price: None,
            est_price: 72.16,
        })
        .unwrap();
    w.store
        .update_order(Mode::Paper, "bot1-buy", "working", None, "")
        .unwrap();
    let words = w.engine.request_mode("bot1", Mode::Live, "test").unwrap();
    assert!(words.contains("an order working"), "{words}");
    assert_eq!(w.engine.strategy_mode("bot1").unwrap(), Mode::Paper);
    w.engine.cancel_switch("bot1", "test").unwrap();
}

#[tokio::test]
async fn an_old_short_fill_does_not_block_a_switch_for_good() {
    let w = world();
    w.store
        .insert_order(&store::NewOrder {
            strategy: "bot1".into(),
            mode: Mode::Paper,
            version: "v".into(),
            order_ref: "old-short".into(),
            parent_ref: None,
            session_day: "2026-11-02".into(),
            symbol: "GLDM".into(),
            side: Side::Buy,
            shares: 10.0,
            order_type: "MOO".into(),
            limit_price: None,
            stop_price: None,
            est_price: 70.0,
        })
        .unwrap();
    w.store
        .update_order(Mode::Paper, "old-short", "filled", None, "")
        .unwrap();
    assert!(w.engine.holding("bot1", Mode::Paper).unwrap().is_empty());
    w.engine.request_mode("bot1", Mode::Live, "test").unwrap();
    w.engine.sync().await.unwrap();
    assert_eq!(w.engine.strategy_mode("bot1").unwrap(), Mode::Live);
    w.engine
        .set_strategy_mode("bot1", Mode::Paper, "test")
        .unwrap();
}

#[tokio::test]
async fn a_switch_on_a_book_that_reads_empty_asks_the_broker_first() {
    let w = world();
    w.store
        .insert_order(&store::NewOrder {
            strategy: "bot1_ai".into(),
            mode: Mode::Paper,
            version: "v".into(),
            order_ref: "old-gone".into(),
            parent_ref: None,
            session_day: "2026-11-20".into(),
            symbol: "GLDM".into(),
            side: Side::Buy,
            shares: 69.0,
            order_type: "MOO".into(),
            limit_price: None,
            stop_price: None,
            est_price: 72.0,
        })
        .unwrap();
    w.store
        .update_order(Mode::Paper, "old-gone", "gone", None, "")
        .unwrap();
    *w.port.positions.lock().unwrap() = vec![pos("GLDM", 69.0)];
    assert!(w.engine.holding("bot1_ai", Mode::Paper).unwrap().is_empty());
    let words = w
        .engine
        .request_mode("bot1_ai", Mode::Live, "test")
        .unwrap();
    assert!(words.contains("broker agrees"), "{words}");
    assert_eq!(w.engine.strategy_mode("bot1_ai").unwrap(), Mode::Paper);
    w.engine.sync().await.unwrap();
    assert!(
        w.store
            .halts(Some("bot1_ai"), Mode::Paper)
            .unwrap()
            .is_empty(),
        "on alerts: reported, not halted"
    );
    assert_eq!(
        w.engine.strategy_mode("bot1_ai").unwrap(),
        Mode::Paper,
        "the broker holds 69 for it"
    );
    let why = w.engine.waiting_switches().unwrap()["bot1_ai"].why.clone();
    assert!(why.contains("differ"), "{why}");
    w.port.positions.lock().unwrap().clear();
    w.engine.sync().await.unwrap();
    assert_eq!(w.engine.strategy_mode("bot1_ai").unwrap(), Mode::Live);
    w.engine.request_mode("bot1", Mode::Live, "test").unwrap();
    assert_eq!(w.engine.strategy_mode("bot1").unwrap(), Mode::Live);
}

fn seed_stop(w: &World, strategy: &str, symbol: &str, shares: f64, price: f64) {
    let r = format!("{strategy}-stop-{symbol}");
    w.store
        .insert_order(&store::NewOrder {
            strategy: strategy.into(),
            mode: Mode::Paper,
            version: "v".into(),
            order_ref: r.clone(),
            parent_ref: None,
            session_day: "2026-11-25".into(),
            symbol: symbol.into(),
            side: Side::Sell,
            shares,
            order_type: "STP".into(),
            limit_price: None,
            stop_price: Some(price),
            est_price: price,
        })
        .unwrap();
    w.store
        .update_order(Mode::Paper, &r, "working", Some(500), "")
        .unwrap();
    w.port.open.lock().unwrap().push(OpenOrder {
        order_id: 500,
        parent_id: 0,
        order_ref: r,
        symbol: symbol.into(),
        side: "SELL".into(),
        shares,
        order_type: "STP".into(),
        status: "PreSubmitted".into(),
        aux_price: Some(price),
    });
}

fn stops_placed(w: &World) -> Vec<(u32, OrderKind)> {
    w.port
        .placed
        .lock()
        .unwrap()
        .iter()
        .filter(|o| matches!(o.kind, OrderKind::Stop(_)))
        .map(|o| (o.shares, o.kind))
        .collect()
}

#[tokio::test]
async fn a_switch_sale_puts_its_stop_back_only_when_the_broker_agrees() {
    let w = world();
    hold_at(&w, "bot1_ai", "QQQM", 5.0, 100.0);
    *w.port.positions.lock().unwrap() = vec![pos("QQQM", 5.0)];
    seed_stop(&w, "bot1_ai", "QQQM", 5.0, 95.0);
    let key = w.engine.claim("bot1_ai").unwrap();
    let sell = limit("bot1_ai", "QQQM", Side::Sell, 5, 100.0);
    w.engine
        .request_mode("bot1_ai", Mode::Live, "test")
        .unwrap();
    *w.port.place_status.lock().unwrap() = Some("rejected".into());
    let out = w.engine.submit_switch_sale(&key, &sell).await.unwrap();
    assert!(
        matches!(&out, Outcome::Sent { status, .. } if status == "rejected"),
        "{out:?}"
    );
    assert_eq!(
        stops_placed(&w),
        vec![(5, OrderKind::Stop(95.0))],
        "back at once"
    );
    w.engine.sync().await.unwrap();
    let why = w.engine.waiting_switches().unwrap()["bot1_ai"].why.clone();
    assert!(why.contains("was rejected at IBKR"), "said: {why}");
    w.engine.sync().await.unwrap();
    assert_eq!(stops_placed(&w).len(), 1, "never twice");

    let w = world();
    hold_at(&w, "bot1_ai", "QQQM", 5.0, 100.0);
    *w.port.positions.lock().unwrap() = vec![pos("QQQM", 5.0)];
    seed_stop(&w, "bot1_ai", "QQQM", 5.0, 95.0);
    let key = w.engine.claim("bot1_ai").unwrap();
    w.engine
        .request_mode("bot1_ai", Mode::Live, "test")
        .unwrap();
    let out = w.engine.submit_switch_sale(&key, &sell).await.unwrap();
    assert!(
        matches!(&out, Outcome::Sent { status, .. } if status == "working"),
        "{out:?}"
    );
    assert!(
        w.store
            .working_stops("bot1_ai", Mode::Paper, "QQQM")
            .unwrap()
            .is_empty(),
        "the stop was cancelled for the sale"
    );
    let r = w.port.placed.lock().unwrap()[0].order_ref.clone();
    let mut gone = w.port.open.lock().unwrap().clone();
    gone.retain(|o| o.order_ref == r);
    w.port.open.lock().unwrap().retain(|o| o.order_ref != r);
    for mut o in gone {
        o.status = "Inactive".into();
        w.port.completed.lock().unwrap().push(o);
    }
    *w.port.positions.lock().unwrap() = vec![];
    w.engine.sync().await.unwrap();
    w.engine.sync().await.unwrap();
    assert_eq!(
        w.store
            .order_by_ref(Mode::Paper, &r)
            .unwrap()
            .unwrap()
            .status,
        "rejected"
    );
    assert!(
        stops_placed(&w).is_empty(),
        "no stop on shares the broker does not show"
    );
    let said = w
        .msgs
        .sent()
        .iter()
        .filter(|m| m.contains("NO STOP on 5 QQQM"))
        .count();
    assert_eq!(said, 1, "said once: {:?}", w.msgs.sent());
    w.engine.cancel_switch("bot1_ai", "test").unwrap();
    *w.port.positions.lock().unwrap() = vec![pos("QQQM", 5.0)];
    w.engine.sync().await.unwrap();
    assert_eq!(stops_placed(&w), vec![(5, OrderKind::Stop(95.0))]);
    w.engine.sync().await.unwrap();
    assert_eq!(stops_placed(&w).len(), 1);
}

#[tokio::test]
async fn a_switch_sale_refused_at_its_stops_cancel_never_leaves_the_sleeve_without_a_stop() {
    let cancelled_anyway = |w: &World| {
        let mut moved = w.port.open.lock().unwrap().clone();
        moved.retain(|o| o.order_id == 500);
        w.port.open.lock().unwrap().retain(|o| o.order_id != 500);
        for mut o in moved {
            o.status = "Cancelled".into();
            w.port.completed.lock().unwrap().push(o);
        }
    };
    let sell = limit("bot1_ai", "QQQM", Side::Sell, 5, 100.0);
    let set_up = || {
        let w = world();
        hold_at(&w, "bot1_ai", "QQQM", 5.0, 100.0);
        *w.port.positions.lock().unwrap() = vec![pos("QQQM", 5.0)];
        seed_stop(&w, "bot1_ai", "QQQM", 5.0, 95.0);
        w.engine
            .request_mode("bot1_ai", Mode::Live, "test")
            .unwrap();
        *w.port.cancel_answer.lock().unwrap() = Some("PendingCancel".into());
        w
    };

    let w = set_up();
    let key = w.engine.claim("bot1_ai").unwrap();
    let out = w.engine.submit_switch_sale(&key, &sell).await.unwrap();
    assert!(matches!(&out, Outcome::Skipped { .. }), "{out:?}");
    cancelled_anyway(&w);
    w.engine.sync().await.unwrap();
    assert_eq!(stops_placed(&w), vec![(5, OrderKind::Stop(95.0))]);
    w.engine.sync().await.unwrap();
    assert_eq!(stops_placed(&w).len(), 1, "never twice");

    let w = set_up();
    let key = w.engine.claim("bot1_ai").unwrap();
    let out = w.engine.submit_switch_sale(&key, &sell).await.unwrap();
    assert!(matches!(&out, Outcome::Skipped { .. }), "{out:?}");
    w.engine.sync().await.unwrap();
    w.engine.sync().await.unwrap();
    assert!(stops_placed(&w).is_empty());
    assert_eq!(
        w.store
            .working_stops("bot1_ai", Mode::Paper, "QQQM")
            .unwrap()
            .len(),
        1
    );

    let w = set_up();
    let key = w.engine.claim("bot1_ai").unwrap();
    w.engine.submit_switch_sale(&key, &sell).await.unwrap();
    cancelled_anyway(&w);
    *w.port.cancel_answer.lock().unwrap() = None;
    let out = w.engine.submit_switch_sale(&key, &sell).await.unwrap();
    assert!(
        matches!(&out, Outcome::Sent { status, .. } if status == "working"),
        "{out:?}"
    );
    let r = w
        .port
        .placed
        .lock()
        .unwrap()
        .iter()
        .find(|o| !matches!(o.kind, OrderKind::Stop(_)))
        .unwrap()
        .order_ref
        .clone();
    let mut gone = w.port.open.lock().unwrap().clone();
    gone.retain(|o| o.order_ref == r);
    w.port.open.lock().unwrap().retain(|o| o.order_ref != r);
    for mut o in gone {
        o.status = "Inactive".into();
        w.port.completed.lock().unwrap().push(o);
    }
    w.engine.sync().await.unwrap();
    w.engine.sync().await.unwrap();
    let stops = w
        .store
        .working_stops("bot1_ai", Mode::Paper, "QQQM")
        .unwrap();
    assert_eq!(stops.len(), 1, "{stops:?}");
    assert_eq!(stops[0].shares, 5.0);
    assert_eq!(stops[0].stop_price, Some(95.0));
}

#[tokio::test]
async fn a_switch_sale_is_checked_again_before_the_open_and_cancelled_if_the_count_moved() {
    let w = world();
    hold_at(&w, "bot1_ai", "QQQM", 5.0, 100.0);
    *w.port.positions.lock().unwrap() = vec![pos("QQQM", 5.0)];
    let key = w.engine.claim("bot1_ai").unwrap();
    w.engine
        .request_mode("bot1_ai", Mode::Live, "test")
        .unwrap();
    let sell = limit("bot1_ai", "QQQM", Side::Sell, 5, 100.0);
    let out = w.engine.submit_switch_sale(&key, &sell).await.unwrap();
    assert!(
        matches!(&out, Outcome::Sent { status, .. } if status == "working"),
        "{out:?}"
    );
    let r = w.port.placed.lock().unwrap()[0].order_ref.clone();
    assert_eq!(
        w.engine.recheck_switch_sales().await.unwrap(),
        Vec::<String>::new()
    );
    assert!(w.port.open.lock().unwrap().iter().any(|o| o.order_ref == r));
    *w.port.positions_error.lock().unwrap() = Some(BrokerError::Timeout("no answer".into()));
    let said = w.engine.recheck_switch_sales().await.unwrap();
    *w.port.positions_error.lock().unwrap() = None;
    assert!(said[0].contains("could not be checked"), "{said:?}");
    assert!(w.port.open.lock().unwrap().iter().any(|o| o.order_ref == r));
    assert_eq!(
        w.store
            .order_by_ref(Mode::Paper, &r)
            .unwrap()
            .unwrap()
            .status,
        "working"
    );
    *w.port.positions.lock().unwrap() = vec![pos("QQQM", 8.0)];
    let said = w.engine.recheck_switch_sales().await.unwrap();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains("cancelled before the open"), "{said:?}");
    assert!(!w.port.open.lock().unwrap().iter().any(|o| o.order_ref == r));
    assert_eq!(
        w.store
            .order_by_ref(Mode::Paper, &r)
            .unwrap()
            .unwrap()
            .status,
        "cancelled"
    );
    assert!(
        w.engine.waiting_switches().unwrap()["bot1_ai"]
            .why
            .contains("cancelled before the open")
    );
    assert!(
        w.msgs
            .sent()
            .iter()
            .any(|m| m.contains("cancelled before the open"))
    );
    assert!(w.engine.recheck_switch_sales().await.unwrap().is_empty());
}

#[tokio::test]
async fn the_me_book_goes_live_on_auto_and_a_bot_on_alerts() {
    let w = world_with(
        10,
        0,
        &format!("{SYSTEM}  me: {{per_order: 3000, per_day: 4000}}\n"),
        |_| {},
    );
    let words = w
        .engine
        .set_strategy_mode("me", Mode::Live, "test")
        .unwrap();
    assert_eq!(words, "me: live, live autonomy auto");
    let words = w
        .engine
        .set_strategy_mode("bot1", Mode::Live, "test")
        .unwrap();
    assert_eq!(words, "bot1: live, live autonomy alerts");
    let rows = w.engine.mode_rows().unwrap();
    assert_eq!(
        engine::modes::live_autonomy_of(&rows, "me"),
        station_core::Autonomy::Auto
    );
    assert_eq!(
        engine::modes::live_autonomy_of(&rows, "bot1"),
        station_core::Autonomy::Alerts
    );
    let settings = Settings::load(w.dir.path()).unwrap();
    let live_port = Arc::new(FakePort::default());
    *live_port.account_id.lock().unwrap() = Some("U7654321".into());
    let at = calendar::ny_time(day(), 10, 0);
    let mut live = Engine::new(
        &settings,
        &station_core::LiveSwitch {
            mode: Mode::Live,
            mismatch: None,
        },
        w.store.clone(),
        live_port.clone(),
        w.msgs.clone(),
        Arc::new(move || at),
    )
    .unwrap();
    live.confirm_after = std::time::Duration::ZERO;
    for s in ["me", "bot1"] {
        w.engine.set_live_book_money(s, 1000.0, "test").unwrap();
    }
    live.sync().await.unwrap();
    let me = live.claim("me").unwrap();
    let bot = live.claim("bot1").unwrap();
    let out = live
        .submit(&me, &limit("me", "QQQM", Side::Buy, 1, 100.0))
        .await
        .unwrap();
    assert!(matches!(out, Outcome::Sent { .. }), "{out:?}");
    let out = live
        .submit(&bot, &limit("bot1", "QQQM", Side::Buy, 1, 100.0))
        .await
        .unwrap();
    assert_eq!(reason(&out), SkipReason::AutonomyAlerts);
    assert_eq!(live_port.placed.lock().unwrap().len(), 1);
    for s in ["me", "bot1"] {
        w.engine.set_strategy_mode(s, Mode::Paper, "test").unwrap();
    }
}

#[tokio::test]
async fn a_live_switch_sale_leaves_their_own_shares_alone() {
    let w = world();
    let settings = Settings::load(w.dir.path()).unwrap();
    let live_port = Arc::new(FakePort::default());
    *live_port.account_id.lock().unwrap() = Some("U7654321".into());
    let at = calendar::ny_time(day(), 10, 0);
    let mut live = Engine::new(
        &settings,
        &station_core::LiveSwitch {
            mode: Mode::Live,
            mismatch: None,
        },
        w.store.clone(),
        live_port.clone(),
        w.msgs.clone(),
        Arc::new(move || at),
    )
    .unwrap();
    live.confirm_after = std::time::Duration::ZERO;
    w.engine
        .set_strategy_mode("bot1", Mode::Live, "test")
        .unwrap();
    let key = live.claim("bot1").unwrap();
    w.store
        .insert_order(&store::NewOrder {
            strategy: "bot1".into(),
            mode: Mode::Live,
            version: "v".into(),
            order_ref: "seed-l".into(),
            parent_ref: None,
            session_day: "2026-11-20".into(),
            symbol: "QQQM".into(),
            side: Side::Buy,
            shares: 5.0,
            order_type: "LMT".into(),
            limit_price: Some(100.0),
            stop_price: None,
            est_price: 100.0,
        })
        .unwrap();
    w.store
        .record_fill(&store::Fill {
            mode: Mode::Live,
            order_ref: "seed-l".into(),
            exec_id: "seed-l-x".into(),
            symbol: "QQQM".into(),
            side: Side::Buy,
            shares: 5.0,
            price: 100.0,
            commission: 1.0,
            filled_at: "2026-11-20".into(),
        })
        .unwrap();
    w.engine.request_mode("bot1", Mode::Paper, "test").unwrap();
    let sell = limit("bot1", "QQQM", Side::Sell, 5, 100.0);
    assert!(w.store.live_baseline().unwrap().is_none());
    *live_port.positions.lock().unwrap() = vec![pos("QQQM", 15.0)];
    live.sync().await.unwrap();
    assert_eq!(
        w.store.live_baseline().unwrap().unwrap().get("QQQM"),
        Some(&10.0)
    );
    let all = limit("bot1", "QQQM", Side::Sell, 15, 100.0);
    assert!(live.submit_switch_sale(&key, &all).await.is_err());
    *live_port.positions.lock().unwrap() = vec![pos("QQQM", 25.0)];
    let out = live.submit_switch_sale(&key, &sell).await.unwrap();
    assert!(
        matches!(&out, Outcome::Skipped { reason, detail, .. }
            if format!("{reason:?}").contains("BooksMismatch") && detail.contains("15")),
        "{out:?}"
    );
    assert!(live_port.placed.lock().unwrap().is_empty());
    *live_port.positions.lock().unwrap() = vec![pos("QQQM", 15.0)];
    assert!(matches!(
        live.submit_switch_sale(&key, &sell).await.unwrap(),
        Outcome::Sent { .. }
    ));
    let placed = live_port.placed.lock().unwrap().clone();
    assert_eq!(placed.len(), 1);
    assert_eq!(placed[0].shares, 5, "never your own 10");
    assert!(w.port.placed.lock().unwrap().is_empty(), "nothing on paper");
}

fn hold_in(store: &Store, strategy: &str, mode: Mode, symbol: &str, shares: f64, r: &str) {
    store
        .insert_order(&store::NewOrder {
            strategy: strategy.into(),
            mode,
            version: "v".into(),
            order_ref: r.into(),
            parent_ref: None,
            session_day: "2026-11-23".into(),
            symbol: symbol.into(),
            side: Side::Buy,
            shares,
            order_type: "MOO".into(),
            limit_price: None,
            stop_price: None,
            est_price: 71.5,
        })
        .unwrap();
    store
        .record_fill(&store::Fill {
            mode,
            order_ref: r.into(),
            exec_id: format!("{r}-x"),
            symbol: symbol.into(),
            side: Side::Buy,
            shares,
            price: 71.5,
            commission: 0.0,
            filled_at: "2026-11-23T14:30:00Z".into(),
        })
        .unwrap();
}

fn gldm_pair(broker: f64) -> World {
    let w = world();
    hold_in(&w.store, "bot1", Mode::Paper, "GLDM", 69.0, "b1");
    hold_in(&w.store, "bot1_ai", Mode::Paper, "GLDM", 69.0, "b2");
    *w.port.positions.lock().unwrap() = vec![pos("GLDM", broker)];
    w.store
        .put_bars(
            "GLDM",
            &[station_core::Bar {
                date: NaiveDate::from_ymd_opt(2026, 11, 26).unwrap(),
                open: 70.0,
                high: 70.0,
                low: 70.0,
                close: 70.0,
                volume: 1.0,
            }],
        )
        .unwrap();
    w
}

fn counts(s: &Store) -> (i64, i64, i64) {
    (
        s.count("orders").unwrap(),
        s.count("fills").unwrap(),
        s.count("book_adjustments").unwrap(),
    )
}

#[tokio::test]
async fn the_books_follow_the_broker_on_paper_and_the_halt_clears_by_its_rule() {
    let w = gldm_pair(0.0);
    w.engine.sync().await.unwrap();
    assert_eq!(w.store.halts(Some("bot1"), Mode::Paper).unwrap().len(), 1);
    let l = w.engine.reconcile_look("gldm").await.unwrap();
    assert_eq!((l.broker, l.books_total), (0.0, 138.0));
    assert!(l.blocked.is_empty(), "{:?}", l.blocked);
    assert_eq!(l.proposal.iter().map(|p| p.1).sum::<f64>(), 0.0);
    let (o, f, _) = counts(&w.store);
    let mut shares = std::collections::BTreeMap::new();
    shares.insert("bot1".to_string(), 0.0);
    shares.insert("bot1_ai".to_string(), 0.0);
    let words = w
        .engine
        .books_follow_broker("GLDM", &shares, None, store::CashRule::ToMoney, "Jeszie")
        .await
        .unwrap();
    assert!(words.contains("agree in GLDM"), "{words}");
    let (o2, f2, a2) = counts(&w.store);
    assert_eq!(
        (o2, f2, a2),
        (o, f, 2),
        "no order or fill, two adjustment rows"
    );
    for b in ["bot1", "bot1_ai"] {
        let book = w.store.book(b, Mode::Paper).unwrap().unwrap();
        assert_eq!((book.cash, book.money), (5000.0, 5000.0));
        assert_eq!(w.store.position(b, Mode::Paper, "GLDM").unwrap(), 0.0);
    }
    assert!(w.store.halts(None, Mode::Paper).unwrap().is_empty());
    let by: Vec<String> = w
        .store
        .query_json("SELECT cleared_by FROM halts", &[])
        .unwrap()
        .iter()
        .map(|r| r["cleared_by"].as_str().unwrap_or_default().to_string())
        .collect();
    assert_eq!(by, vec!["reconcile"]);
    assert!(
        w.engine.last_reconcile().is_empty(),
        "the comparison text is fresh"
    );
    assert!(
        w.msgs
            .sent()
            .iter()
            .any(|m| m.contains("the books follow the broker in GLDM"))
    );
    assert!(w.port.placed.lock().unwrap().is_empty());
    let undo = w.engine.undo_adjustment("bot1_ai", "Jeszie").await.unwrap();
    assert!(undo.contains("still halted"), "{undo}");
    assert_eq!(w.store.position("bot1", Mode::Paper, "GLDM").unwrap(), 69.0);
    assert!(w.engine.undo_adjustment("bot1", "Jeszie").await.is_err());
}

#[tokio::test]
async fn the_books_follow_the_broker_only_on_a_good_read_and_a_settled_fund() {
    let w = gldm_pair(100.0);
    w.engine.sync().await.unwrap();
    let mut shares = std::collections::BTreeMap::new();
    shares.insert("bot1".to_string(), 50.0);
    let e = w
        .engine
        .books_follow_broker("GLDM", &shares, None, store::CashRule::Unchanged, "J")
        .await
        .unwrap_err();
    assert!(
        format!("{e:#}").contains("say how many GLDM bot1_ai keeps"),
        "{e:#}"
    );
    shares.insert("bot1_ai".to_string(), 51.0);
    let e = w
        .engine
        .books_follow_broker("GLDM", &shares, None, store::CashRule::Unchanged, "J")
        .await
        .unwrap_err();
    assert!(format!("{e:#}").contains("must add up"), "{e:#}");
    shares.insert("bot1_ai".to_string(), 50.0);
    *w.port.positions_error.lock().unwrap() = Some(BrokerError::Timeout("no answer".into()));
    let e = w
        .engine
        .books_follow_broker("GLDM", &shares, None, store::CashRule::Unchanged, "J")
        .await
        .unwrap_err();
    assert!(format!("{e:#}").contains("could not be read back"), "{e:#}");
    *w.port.positions_error.lock().unwrap() = None;
    w.store
        .insert_order(&store::NewOrder {
            strategy: "bot1".into(),
            mode: Mode::Paper,
            version: "v".into(),
            order_ref: "bot1-w".into(),
            parent_ref: None,
            session_day: "2026-11-27".into(),
            symbol: "GLDM".into(),
            side: Side::Sell,
            shares: 5.0,
            order_type: "LMT".into(),
            limit_price: Some(70.0),
            stop_price: None,
            est_price: 70.0,
        })
        .unwrap();
    w.store
        .update_order(Mode::Paper, "bot1-w", "unknown", None, "")
        .unwrap();
    let e = w
        .engine
        .books_follow_broker("GLDM", &shares, None, store::CashRule::Unchanged, "J")
        .await
        .unwrap_err();
    assert!(
        format!("{e:#}").contains("bot1-w is still unknown"),
        "{e:#}"
    );
    w.store
        .update_order(Mode::Paper, "bot1-w", "cancelled", None, "")
        .unwrap();
    w.store
        .save_targets("bot1", Mode::Paper, "2026-11-27", "2026-11-30", "v", "{}")
        .unwrap();
    let e = w
        .engine
        .books_follow_broker("GLDM", &shares, None, store::CashRule::Unchanged, "J")
        .await
        .unwrap_err();
    assert!(
        format!("{e:#}").contains("plan for the 2026-11-30 open"),
        "{e:#}"
    );
    assert_eq!(
        w.store.count("book_adjustments").unwrap(),
        0,
        "nothing written"
    );
}

#[tokio::test]
async fn reconcile_keeps_out_of_the_gateways_quiet_window() {
    let w = world_at(8, 30);
    hold_in(&w.store, "bot1", Mode::Paper, "GLDM", 69.0, "b1");
    let e = w.engine.reconcile_look("GLDM").await.unwrap_err();
    assert!(format!("{e:#}").contains("8:20 to 9:35"), "{e:#}");
    assert_eq!(w.port.positions_reads.load(SeqCst), 0, "nothing read");
}

#[tokio::test]
async fn a_reset_account_with_two_funds_in_a_book_is_put_right_fund_by_fund() {
    let w = gldm_pair(0.0);
    hold_in(&w.store, "bot1", Mode::Paper, "QQQM", 10.0, "b3");
    *w.port.positions.lock().unwrap() = vec![];
    w.engine.sync().await.unwrap();
    let mut gldm = std::collections::BTreeMap::new();
    gldm.insert("bot1".to_string(), 0.0);
    gldm.insert("bot1_ai".to_string(), 0.0);
    assert!(
        w.engine
            .books_follow_broker("GLDM", &gldm, None, store::CashRule::ToMoney, "J")
            .await
            .is_err()
    );
    w.engine
        .books_follow_broker("GLDM", &gldm, None, store::CashRule::Unchanged, "J")
        .await
        .unwrap();
    let mut qqqm = std::collections::BTreeMap::new();
    qqqm.insert("bot1".to_string(), 0.0);
    let words = w
        .engine
        .books_follow_broker("QQQM", &qqqm, None, store::CashRule::ToMoney, "J")
        .await
        .unwrap();
    assert!(words.contains("agree in QQQM"), "{words}");
    w.engine
        .set_cash(
            "bot1_ai",
            store::CashHow::Set,
            5000.0,
            store::CashReason::Reset,
            "J",
        )
        .await
        .unwrap();
    for b in ["bot1", "bot1_ai"] {
        let book = w.store.book(b, Mode::Paper).unwrap().unwrap();
        assert_eq!((book.cash, book.money), (5000.0, 5000.0), "{b}");
    }
    assert!(w.store.halts(None, Mode::Paper).unwrap().is_empty());
    assert!(w.port.placed.lock().unwrap().is_empty());
}

#[tokio::test]
async fn the_broker_follows_the_books_with_one_order_in_no_book() {
    let w = gldm_pair(100.0);
    w.engine.sync().await.unwrap();
    assert!(!w.store.halts(Some("bot1"), Mode::Paper).unwrap().is_empty());
    let p = w.engine.reconcile_order_preview("GLDM").await.unwrap();
    assert_eq!((p.side, p.shares), (Side::Buy, 38));
    assert_eq!(p.limit, 70.7);
    assert!(
        w.port.placed.lock().unwrap().is_empty(),
        "a preview sends nothing"
    );
    let e = w
        .engine
        .reconcile_order_send("GLDM", &p.preview_id, Side::Buy, 39, p.limit, "J")
        .await
        .unwrap_err();
    assert!(
        format!("{e:#}").contains("not the order previewed"),
        "{e:#}"
    );
    let (o, f, _) = counts(&w.store);
    let words = w
        .engine
        .reconcile_order_send("GLDM", &p.preview_id, Side::Buy, 38, p.limit, "J")
        .await
        .unwrap();
    assert!(words.contains("books unchanged"), "{words}");
    assert_eq!(
        w.store
            .query_json(
                "SELECT before FROM changes WHERE what = 'reconcile_order'",
                &[]
            )
            .unwrap()
            .len(),
        1
    );
    let placed = w.port.placed.lock().unwrap().clone();
    assert_eq!(placed.len(), 1);
    assert_eq!(placed[0].kind, OrderKind::Limit(70.7));
    assert_eq!(placed[0].order_ref, "reconcile-20261127-GLDM-BUY");
    assert_eq!(counts(&w.store).0, o, "no order of any book");
    let e = w
        .engine
        .reconcile_order_send("GLDM", &p.preview_id, Side::Buy, 38, p.limit, "J")
        .await
        .unwrap_err();
    assert!(
        format!("{e:#}").contains("Preview this order first"),
        "{e:#}"
    );
    let e = w.engine.reconcile_order_preview("GLDM").await.unwrap_err();
    assert!(format!("{e:#}").contains("still working"), "{e:#}");
    w.port.open.lock().unwrap().clear();
    w.port.completed.lock().unwrap().push(OpenOrder {
        order_id: 100,
        parent_id: 0,
        order_ref: "reconcile-20261127-GLDM-BUY".into(),
        symbol: "GLDM".into(),
        side: "BUY".into(),
        shares: 38.0,
        order_type: "LMT".into(),
        status: "Filled".into(),
        aux_price: None,
    });
    w.port.execs.lock().unwrap().push(BrokerExecution {
        exec_id: "rx1".into(),
        order_id: 100,
        order_ref: "reconcile-20261127-GLDM-BUY".into(),
        symbol: "GLDM".into(),
        side: Side::Buy,
        shares: 38.0,
        price: 70.1,
        commission: Some(1.0),
        time: "2026-11-27T15:01:00Z".into(),
    });
    *w.port.positions.lock().unwrap() = vec![pos("GLDM", 138.0)];
    w.engine.sync().await.unwrap();
    assert_eq!(w.store.position("bot1", Mode::Paper, "GLDM").unwrap(), 69.0);
    assert_eq!(
        (counts(&w.store).0, counts(&w.store).1),
        (o, f),
        "no book's fill"
    );
    assert_eq!(w.store.count("reconcile_fills").unwrap(), 1);
    let r = w.store.reconcile_orders(Mode::Paper, &[]).unwrap();
    assert_eq!((r[0].status.as_str(), r[0].filled), ("filled", 38.0));
    assert!(w.store.halts(None, Mode::Paper).unwrap().is_empty());
    assert!(
        w.store.notes("unbooked_fill", None).unwrap().is_empty(),
        "not called a stray fill"
    );
    assert!(w.engine.reconcile_order_preview("GLDM").await.is_err());
}

#[tokio::test]
async fn the_books_follow_the_broker_in_whole_shares_only() {
    let w = gldm_pair(100.0);
    w.engine.sync().await.unwrap();
    let mut shares = std::collections::BTreeMap::new();
    shares.insert("bot1".to_string(), 50.5);
    shares.insert("bot1_ai".to_string(), 49.5);
    let e = w
        .engine
        .books_follow_broker("GLDM", &shares, None, store::CashRule::Unchanged, "J")
        .await
        .unwrap_err();
    assert!(
        format!("{e:#}").contains("50.5 is not whole shares"),
        "{e:#}"
    );
    let w = gldm_pair(100.5);
    w.engine.sync().await.unwrap();
    let e = w
        .engine
        .books_follow_broker("GLDM", &shares, None, store::CashRule::Unchanged, "J")
        .await
        .unwrap_err();
    assert!(
        format!("{e:#}").contains("holds 100.5 GLDM for the books, not whole shares"),
        "{e:#}"
    );
    assert_eq!(w.store.count("book_adjustments").unwrap(), 0);
}

const RREF: &str = "reconcile-20261127-GLDM-BUY";

async fn reconcile_sent(w: &World) -> String {
    w.engine.sync().await.unwrap();
    let p = w.engine.reconcile_order_preview("GLDM").await.unwrap();
    assert_eq!((p.side, p.shares), (Side::Buy, 38));
    w.engine
        .reconcile_order_send("GLDM", &p.preview_id, Side::Buy, 38, p.limit, "J")
        .await
        .unwrap()
}

fn reconcile_ended(w: &World, status: &str) {
    w.port.open.lock().unwrap().clear();
    w.port.completed.lock().unwrap().push(OpenOrder {
        order_id: 100,
        parent_id: 0,
        order_ref: RREF.into(),
        symbol: "GLDM".into(),
        side: "BUY".into(),
        shares: 38.0,
        order_type: "LMT".into(),
        status: status.into(),
        aux_price: None,
    });
}

#[tokio::test]
async fn the_reconcile_order_goes_at_the_previewed_limit_within_its_window() {
    let w = gldm_pair(100.0);
    let at = Arc::new(Mutex::new(calendar::ny_time(day(), 10, 0)));
    let now = at.clone();
    let settings = Settings::load(w.dir.path()).unwrap();
    let mut e = Engine::new(
        &settings,
        &settings.live_switch(),
        w.store.clone(),
        w.port.clone(),
        w.msgs.clone(),
        Arc::new(move || *now.lock().unwrap()),
    )
    .unwrap();
    e.confirm_after = std::time::Duration::ZERO;
    e.sync().await.unwrap();
    let p = e.reconcile_order_preview("GLDM").await.unwrap();
    assert_eq!(p.limit, 70.7);
    *at.lock().unwrap() = calendar::ny_time(day(), 10, 11);
    let err = e
        .reconcile_order_send("GLDM", &p.preview_id, Side::Buy, 38, p.limit, "J")
        .await
        .unwrap_err();
    assert!(
        format!("{err:#}").contains("older than 10 minutes"),
        "{err:#}"
    );
    assert!(w.port.placed.lock().unwrap().is_empty());
    let p = e.reconcile_order_preview("GLDM").await.unwrap();
    assert_eq!(p.limit, 70.7);
    w.store
        .put_bars(
            "GLDM",
            &[station_core::Bar {
                date: day(),
                open: 80.0,
                high: 80.0,
                low: 80.0,
                close: 80.0,
                volume: 1.0,
            }],
        )
        .unwrap();
    let q = e.reconcile_order_preview("GLDM").await.unwrap();
    assert_eq!(q.limit, 80.8);
    assert_ne!(p.preview_id, q.preview_id);
    let err = e
        .reconcile_order_send("GLDM", &p.preview_id, Side::Buy, 38, p.limit, "J")
        .await
        .unwrap_err();
    assert_eq!(
        format!("{err:#}"),
        "the preview changed on another screen: preview again; nothing sent"
    );
    let err = e
        .reconcile_order_send("GLDM", &q.preview_id, Side::Buy, 38, p.limit, "J")
        .await
        .unwrap_err();
    assert!(
        format!("{err:#}").contains("not the order previewed"),
        "{err:#}"
    );
    assert!(w.port.placed.lock().unwrap().is_empty());
    let p = q;
    *at.lock().unwrap() = calendar::ny_time(day(), 10, 15);
    w.store
        .put_bars(
            "GLDM",
            &[station_core::Bar {
                date: day(),
                open: 90.0,
                high: 90.0,
                low: 90.0,
                close: 90.0,
                volume: 1.0,
            }],
        )
        .unwrap();
    let words = e
        .reconcile_order_send("GLDM", &p.preview_id, Side::Buy, 38, p.limit, "J")
        .await
        .unwrap();
    assert!(words.contains("limit $80.80"), "{words}");
    let placed = w.port.placed.lock().unwrap().clone();
    assert_eq!(placed.len(), 1);
    assert_eq!(placed[0].kind, OrderKind::Limit(80.8), "not 90.90");
    let r = w.store.reconcile_orders(Mode::Paper, &[]).unwrap();
    assert_eq!(r[0].limit_price, 80.8);
}

#[tokio::test]
async fn a_reconcile_preview_sends_once_even_from_two_sends_at_once() {
    let w = gldm_pair(100.0);
    w.engine.sync().await.unwrap();
    let p = w.engine.reconcile_order_preview("GLDM").await.unwrap();
    let (a, b) = tokio::join!(
        w.engine
            .reconcile_order_send("GLDM", &p.preview_id, Side::Buy, 38, p.limit, "J"),
        w.engine
            .reconcile_order_send("GLDM", &p.preview_id, Side::Buy, 38, p.limit, "J"),
    );
    assert_eq!(
        [a.is_ok(), b.is_ok()].iter().filter(|x| **x).count(),
        1,
        "{a:?} {b:?}"
    );
    let refused = format!("{:#}", a.err().or(b.err()).unwrap());
    assert!(refused.contains("Preview this order first"), "{refused}");
    assert_eq!(w.port.placed.lock().unwrap().len(), 1);
    assert_eq!(w.store.count("reconcile_orders").unwrap(), 1);
    reconcile_ended(&w, "Inactive");
    w.engine.sync().await.unwrap();
    let r = w.store.reconcile_orders(Mode::Paper, &[]).unwrap();
    assert_eq!((r[0].status.as_str(), r[0].filled), ("rejected", 0.0));
    let e = w
        .engine
        .reconcile_order_send("GLDM", &p.preview_id, Side::Buy, 38, p.limit, "J")
        .await
        .unwrap_err();
    assert!(
        format!("{e:#}").contains("Preview this order first"),
        "{e:#}"
    );
    assert_eq!(w.port.placed.lock().unwrap().len(), 1, "never sent twice");
    let q = w.engine.reconcile_order_preview("GLDM").await.unwrap();
    assert_ne!(q.preview_id, p.preview_id);
    w.engine
        .reconcile_order_send("GLDM", &q.preview_id, Side::Buy, 38, q.limit, "J")
        .await
        .unwrap();
    assert_eq!(w.port.placed.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn a_store_error_after_the_reconcile_order_went_says_an_order_was_sent() {
    let w = gldm_pair(100.0);
    w.engine.sync().await.unwrap();
    let p = w.engine.reconcile_order_preview("GLDM").await.unwrap();
    *w.port.full_after_place.lock().unwrap() = Some(w.store.clone());
    let words = w
        .engine
        .reconcile_order_send("GLDM", &p.preview_id, Side::Buy, 38, p.limit, "J")
        .await
        .unwrap();
    w.store.refuse_writes_for_tests(false).unwrap();
    *w.port.full_after_place.lock().unwrap() = None;
    assert!(
        words.starts_with("AN ORDER WAS SENT: Reconcile order sent: BUY 38 GLDM"),
        "{words}"
    );
    assert!(words.contains("could not record it"), "{words}");
    assert!(
        w.msgs
            .sent()
            .iter()
            .any(|m| m.starts_with("AN ORDER WAS SENT")),
        "{:?}",
        w.msgs.sent()
    );
    assert_eq!(w.port.placed.lock().unwrap().len(), 1);
    let r = w.store.reconcile_orders(Mode::Paper, &[]).unwrap();
    assert_eq!(r[0].status, "sending");
    w.engine.sync().await.unwrap();
    let r = w.store.reconcile_orders(Mode::Paper, &[]).unwrap();
    assert_eq!(r[0].status, "working");
}

#[tokio::test]
async fn a_reconcile_orders_part_fill_no_answer_and_late_fill_are_kept() {
    let w = gldm_pair(100.0);
    reconcile_sent(&w).await;
    reconcile_ended(&w, "Cancelled");
    w.port
        .execs
        .lock()
        .unwrap()
        .push(exec(RREF, "GLDM", Side::Buy, 20.0, 70.1, Some(1.0)));
    *w.port.positions.lock().unwrap() = vec![pos("GLDM", 120.0)];
    w.engine.sync().await.unwrap();
    assert!(
        w.msgs
            .sent()
            .iter()
            .any(|m| m.contains("ended cancelled with 20 of 38")),
        "{:?}",
        w.msgs.sent()
    );
    assert_eq!(w.store.position("bot1", Mode::Paper, "GLDM").unwrap(), 69.0);
    assert!(
        !w.store.halts(None, Mode::Paper).unwrap().is_empty(),
        "the halt stays"
    );
    w.port
        .execs
        .lock()
        .unwrap()
        .push(exec(RREF, "GLDM", Side::Buy, 3.0, 70.2, None));
    w.engine.sync().await.unwrap();
    let r = w.store.reconcile_orders(Mode::Paper, &[]).unwrap();
    assert_eq!((r[0].status.as_str(), r[0].filled), ("cancelled", 23.0));
    assert!(
        w.msgs
            .sent()
            .iter()
            .any(|m| m.contains("a fill read late, 3 GLDM") && m.contains("23 of 38")),
        "{:?}",
        w.msgs.sent()
    );
    w.port.execs.lock().unwrap().pop();
    w.port
        .execs
        .lock()
        .unwrap()
        .push(exec(RREF, "GLDM", Side::Buy, 3.0, 70.2, Some(1.0)));
    w.engine.sync().await.unwrap();
    let f = w
        .store
        .query_json(
            "SELECT commission FROM reconcile_fills WHERE exec_id = 'x-reconcile-20261127-GLDM-BUY-3'",
            &[],
        )
        .unwrap();
    assert_eq!(f.len(), 1);
    assert_eq!(f[0]["commission"].as_f64(), Some(1.0));
    assert_eq!(
        w.msgs
            .sent()
            .iter()
            .filter(|m| m.contains("a fill read late"))
            .count(),
        1
    );

    let w = gldm_pair(100.0);
    *w.port.place_error.lock().unwrap() = Some(BrokerError::Timeout("no answer".into()));
    let words = reconcile_sent(&w).await;
    *w.port.place_error.lock().unwrap() = None;
    assert!(words.contains("sent, no answer"), "{words}");
    let r = w.store.reconcile_orders(Mode::Paper, &[]).unwrap();
    assert_eq!(r[0].status, "unknown");
    reconcile_ended(&w, "Filled");
    w.port
        .execs
        .lock()
        .unwrap()
        .push(exec(RREF, "GLDM", Side::Buy, 38.0, 70.1, Some(1.0)));
    *w.port.positions.lock().unwrap() = vec![pos("GLDM", 138.0)];
    w.engine.sync().await.unwrap();
    let r = w.store.reconcile_orders(Mode::Paper, &[]).unwrap();
    assert_eq!((r[0].status.as_str(), r[0].filled), ("filled", 38.0));
    assert_eq!(w.port.placed.lock().unwrap().len(), 0, "never sent again");

    let w = gldm_pair(100.0);
    reconcile_sent(&w).await;
    reconcile_ended(&w, "Filled");
    w.engine.sync().await.unwrap();
    let said = w.msgs.sent();
    assert!(
        said.iter()
            .any(|m| m.contains("filled at the broker (its own record)")),
        "{said:?}"
    );
    assert!(!said.iter().any(|m| m.contains("with 0 of")), "{said:?}");
    w.port
        .execs
        .lock()
        .unwrap()
        .push(exec(RREF, "GLDM", Side::Buy, 38.0, 70.1, Some(1.0)));
    *w.port.positions.lock().unwrap() = vec![pos("GLDM", 138.0)];
    w.engine.sync().await.unwrap();
    let r = w.store.reconcile_orders(Mode::Paper, &[]).unwrap();
    assert_eq!((r[0].status.as_str(), r[0].filled), ("filled", 38.0));
    assert!(w.store.halts(None, Mode::Paper).unwrap().is_empty());
}

#[tokio::test]
async fn reconcile_counts_only_the_stock_under_a_symbol() {
    let opt = |n: f64| BrokerPosition {
        symbol: "GLDM".into(),
        shares: n,
        average_cost: 1.5,
        sec_type: "OPT".into(),
        currency: "USD".into(),
    };
    let w = gldm_pair(0.0);
    *w.port.positions.lock().unwrap() = vec![opt(200.0)];
    w.engine.sync().await.unwrap();
    let l = w.engine.reconcile_look("GLDM").await.unwrap();
    assert_eq!((l.account, l.broker), (0.0, 0.0));
    assert!(
        l.other_kinds.contains("200 option contracts")
            && l.other_kinds.contains("that is yours and is not counted"),
        "{}",
        l.other_kinds
    );
    let p = w.engine.reconcile_order_preview("GLDM").await.unwrap();
    assert_eq!((p.side, p.shares), (Side::Buy, 138), "never a sale");
    let w = gldm_pair(100.0);
    w.port.positions.lock().unwrap().push(opt(50.0));
    w.engine.sync().await.unwrap();
    let l = w.engine.reconcile_look("GLDM").await.unwrap();
    assert_eq!((l.account, l.broker, l.books_total), (100.0, 100.0, 138.0));
    assert_eq!(l.proposal.iter().map(|p| p.1).sum::<f64>(), 100.0);
    let p = w.engine.reconcile_order_preview("GLDM").await.unwrap();
    assert_eq!((p.side, p.shares), (Side::Buy, 38));
    let mut shares = std::collections::BTreeMap::new();
    shares.insert("bot1".to_string(), 75.0);
    shares.insert("bot1_ai".to_string(), 75.0);
    let e = w
        .engine
        .books_follow_broker("GLDM", &shares, None, store::CashRule::Unchanged, "J")
        .await
        .unwrap_err();
    assert!(format!("{e:#}").contains("must add up"), "{e:#}");
    shares.insert("bot1".to_string(), 50.0);
    shares.insert("bot1_ai".to_string(), 50.0);
    w.engine
        .books_follow_broker("GLDM", &shares, None, store::CashRule::Unchanged, "J")
        .await
        .unwrap();
    assert_eq!(w.store.position("bot1", Mode::Paper, "GLDM").unwrap(), 50.0);
    assert_eq!(
        w.port.positions.lock().unwrap().len(),
        2,
        "the option stays"
    );
    assert_eq!(mismatch_state(&w), (vec![], vec![]));
    assert!(w.port.placed.lock().unwrap().is_empty());
}

#[tokio::test]
async fn on_live_the_first_count_and_look_take_the_funds_own_shares_only() {
    let w = world();
    let settings = Settings::load(w.dir.path()).unwrap();
    let live_port = Arc::new(FakePort::default());
    *live_port.account_id.lock().unwrap() = Some("U7654321".into());
    let opt = BrokerPosition {
        symbol: "GLDM".into(),
        shares: 5.0,
        average_cost: 1.5,
        sec_type: "OPT".into(),
        currency: "USD".into(),
    };
    *live_port.positions.lock().unwrap() = vec![pos("GLDM", 10.0), opt.clone()];
    let at = calendar::ny_time(day(), 10, 0);
    let mut live = Engine::new(
        &settings,
        &station_core::LiveSwitch {
            mode: Mode::Live,
            mismatch: None,
        },
        w.store.clone(),
        live_port.clone(),
        w.msgs.clone(),
        Arc::new(move || at),
    )
    .unwrap();
    live.confirm_after = std::time::Duration::ZERO;
    w.engine
        .set_strategy_mode("bot1", Mode::Live, "test")
        .unwrap();
    live.sync().await.unwrap();
    assert_eq!(
        w.store.live_baseline().unwrap().unwrap().get("GLDM"),
        Some(&10.0),
        "the first live read-back counts the fund's own shares only"
    );
    hold_in(&w.store, "bot1", Mode::Live, "GLDM", 69.0, "l1");
    *live_port.positions.lock().unwrap() = vec![pos("GLDM", 79.0), opt];
    live.sync().await.unwrap();
    assert!(
        live.last_reconcile().is_empty(),
        "{:?}",
        live.last_reconcile()
    );
    assert!(w.store.halts(None, Mode::Live).unwrap().is_empty());
    let l = live.reconcile_look("GLDM").await.unwrap();
    assert_eq!((l.account, l.own, l.broker), (79.0, 10.0, 69.0));
    assert_eq!(
        l.other_kinds,
        "Your IBKR account also holds 5 option contracts under GLDM: that is yours and is not counted."
    );
}

#[tokio::test]
async fn on_live_jeszies_own_count_is_the_funds_own_shares_only() {
    let w = world();
    let settings = Settings::load(w.dir.path()).unwrap();
    let live_port = Arc::new(FakePort::default());
    *live_port.account_id.lock().unwrap() = Some("U7654321".into());
    let opt = |n: f64| BrokerPosition {
        symbol: "GLDM".into(),
        shares: n,
        average_cost: 1.5,
        sec_type: "OPT".into(),
        currency: "USD".into(),
    };
    *live_port.positions.lock().unwrap() = vec![pos("GLDM", 10.0), opt(-2.0)];
    let at = calendar::ny_time(day(), 10, 0);
    let mut live = Engine::new(
        &settings,
        &station_core::LiveSwitch {
            mode: Mode::Live,
            mismatch: None,
        },
        w.store.clone(),
        live_port.clone(),
        w.msgs.clone(),
        Arc::new(move || at),
    )
    .unwrap();
    live.confirm_after = std::time::Duration::ZERO;
    w.engine
        .set_strategy_mode("bot1", Mode::Live, "test")
        .unwrap();
    live.sync().await.unwrap();
    assert_eq!(
        w.store.live_baseline().unwrap().unwrap().get("GLDM"),
        Some(&10.0)
    );
    hold_in(&w.store, "bot1", Mode::Live, "GLDM", 69.0, "l1");
    *live_port.positions.lock().unwrap() = vec![pos("GLDM", 79.0)];
    live.sync().await.unwrap();
    assert!(
        live.last_reconcile().is_empty(),
        "{:?}",
        live.last_reconcile()
    );
    *live_port.positions.lock().unwrap() = vec![pos("GLDM", 79.0), opt(3.0)];
    live.sync().await.unwrap();
    assert!(
        live.last_reconcile().is_empty(),
        "{:?}",
        live.last_reconcile()
    );
    assert!(w.store.halts(None, Mode::Live).unwrap().is_empty());
    *live_port.positions.lock().unwrap() = vec![pos("GLDM", 79.0)];
    let e = live.own_trade("bot1", "GLDM", "J").await.unwrap_err();
    assert!(format!("{e:#}").contains("agree in GLDM"), "{e:#}");
    w.store
        .set_own_shares("GLDM", 13.0, "test", "10", "an old-style count")
        .unwrap();
    live.sync().await.unwrap();
    assert_eq!(
        live.last_reconcile(),
        vec!["GLDM: the books hold 69, the broker's live account holds 66".to_string()]
    );
    live.own_trade("bot1", "GLDM", "J").await.unwrap();
    assert_eq!(
        w.store.live_baseline().unwrap().unwrap().get("GLDM"),
        Some(&10.0)
    );
    assert!(
        live.last_reconcile().is_empty(),
        "{:?}",
        live.last_reconcile()
    );
    assert_eq!(w.store.position("bot1", Mode::Live, "GLDM").unwrap(), 69.0);
    assert!(live_port.placed.lock().unwrap().is_empty());
}

fn mixed_accounts() -> Vec<(&'static str, Vec<BrokerPosition>, &'static str)> {
    let other = |n: f64, sec: &str, cur: &str| BrokerPosition {
        symbol: "GLDM".into(),
        shares: n,
        average_cost: 1.5,
        sec_type: sec.into(),
        currency: cur.into(),
    };
    vec![
        (
            "stock and an option",
            vec![pos("GLDM", 79.0), other(-2.0, "OPT", "USD")],
            "short 2 option contracts",
        ),
        (
            "an option only",
            vec![other(3.0, "OPT", "USD")],
            "3 option contracts",
        ),
        (
            "a listing in another currency",
            vec![pos("GLDM", 79.0), other(100.0, "STK", "CAD")],
            "100 shares listed in CAD",
        ),
    ]
}

#[tokio::test]
async fn match_broker_works_on_paper_with_another_contract_under_the_symbol() {
    for (case, held, words) in mixed_accounts() {
        let w = gldm_pair(100.0);
        *w.port.positions.lock().unwrap() = held.clone();
        w.engine.sync().await.unwrap();
        let l = w.engine.reconcile_look("GLDM").await.unwrap();
        assert_eq!(
            l.other_kinds,
            format!(
                "Your IBKR paper account also holds {words} under GLDM: that is yours and is not counted."
            ),
            "{case}"
        );
        let stock: f64 = held
            .iter()
            .filter(|p| p.sec_type == "STK" && p.currency == "USD")
            .map(|p| p.shares)
            .sum();
        assert_eq!((l.account, l.broker), (stock, stock), "{case}");
        w.engine.reconcile_match_open("GLDM").await.unwrap();
        let mut shares = std::collections::BTreeMap::new();
        shares.insert("bot1".to_string(), 0.0);
        shares.insert("bot1_ai".to_string(), l.broker);
        w.engine
            .books_follow_broker("GLDM", &shares, None, store::CashRule::Unchanged, "J")
            .await
            .unwrap();
        assert_eq!(
            w.store.position("bot1_ai", Mode::Paper, "GLDM").unwrap(),
            stock,
            "{case}"
        );
        assert_eq!(mismatch_state(&w), (vec![], vec![]), "{case}");
        assert_eq!(*w.port.positions.lock().unwrap(), held, "{case}");
        assert!(w.port.placed.lock().unwrap().is_empty(), "{case}");
    }
}

#[tokio::test]
async fn on_live_a_halt_with_another_contract_held_is_cleared_from_the_terminal() {
    for (case, held, words) in mixed_accounts() {
        for way in ["my trade", "match broker"] {
            let w = world();
            let settings = Settings::load(w.dir.path()).unwrap();
            let live_port = Arc::new(FakePort::default());
            *live_port.account_id.lock().unwrap() = Some("U7654321".into());
            *live_port.positions.lock().unwrap() = vec![pos("GLDM", 10.0)];
            let at = calendar::ny_time(day(), 10, 0);
            let mut live = Engine::new(
                &settings,
                &station_core::LiveSwitch {
                    mode: Mode::Live,
                    mismatch: None,
                },
                w.store.clone(),
                live_port.clone(),
                w.msgs.clone(),
                Arc::new(move || at),
            )
            .unwrap();
            live.confirm_after = std::time::Duration::ZERO;
            w.engine
                .set_strategy_mode("bot1", Mode::Live, "test")
                .unwrap();
            live.set_live_autonomy("bot1", station_core::Autonomy::Auto, "test")
                .unwrap();
            live.sync().await.unwrap();
            hold_in(&w.store, "bot1", Mode::Live, "GLDM", 69.0, "l1");
            let others: Vec<BrokerPosition> = held
                .iter()
                .filter(|p| !(p.sec_type == "STK" && p.currency == "USD"))
                .cloned()
                .collect();
            let with = |stock: f64| {
                let mut v = vec![pos("GLDM", stock)];
                v.extend(others.clone());
                v
            };
            *live_port.positions.lock().unwrap() = with(79.0);
            live.sync().await.unwrap();
            assert!(
                w.store.halts(None, Mode::Live).unwrap().is_empty(),
                "{case}"
            );
            *live_port.positions.lock().unwrap() = with(82.0);
            live.sync().await.unwrap();
            let h = w.store.halts(Some("bot1"), Mode::Live).unwrap();
            assert_eq!(h.len(), 1, "{case}");
            assert!(
                h[0].detail
                    .starts_with("GLDM: the books hold 69, the broker's live account holds 72"),
                "{case}: {}",
                h[0].detail
            );
            let l = live.reconcile_look("GLDM").await.unwrap();
            assert_eq!((l.account, l.own, l.broker), (82.0, 10.0, 72.0), "{case}");
            assert_eq!(
                l.other_kinds,
                format!(
                    "Your IBKR account also holds {words} under GLDM: that is yours and is not counted."
                ),
                "{case}"
            );
            if way == "my trade" {
                live.own_trade("bot1", "GLDM", "J").await.unwrap();
                assert_eq!(
                    w.store.live_baseline().unwrap().unwrap().get("GLDM"),
                    Some(&13.0),
                    "{case}"
                );
                assert_eq!(w.store.position("bot1", Mode::Live, "GLDM").unwrap(), 69.0);
            } else {
                live.reconcile_match_open("GLDM").await.unwrap();
                let mut shares = std::collections::BTreeMap::new();
                shares.insert("bot1".to_string(), 72.0);
                live.books_follow_broker(
                    "GLDM",
                    &shares,
                    Some(70.0),
                    store::CashRule::Unchanged,
                    "J",
                )
                .await
                .unwrap();
                assert_eq!(w.store.position("bot1", Mode::Live, "GLDM").unwrap(), 72.0);
                assert_eq!(
                    w.store.live_baseline().unwrap().unwrap().get("GLDM"),
                    Some(&10.0),
                    "{case}"
                );
            }
            assert!(
                w.store.halts(None, Mode::Live).unwrap().is_empty(),
                "{case} {way}"
            );
            assert!(live_port.placed.lock().unwrap().is_empty(), "{case}");
        }
    }
}

fn mismatch_state(w: &World) -> (Vec<String>, Vec<(String, String, String)>) {
    let halts = w
        .store
        .halts(None, Mode::Paper)
        .unwrap()
        .into_iter()
        .map(|h| (h.strategy, h.reason, h.detail))
        .collect();
    (w.engine.last_reconcile(), halts)
}

#[tokio::test]
async fn the_read_back_compares_the_funds_own_shares_only() {
    let other = |n: f64, sec: &str, cur: &str| BrokerPosition {
        symbol: "GLDM".into(),
        shares: n,
        average_cost: 1.5,
        sec_type: sec.into(),
        currency: cur.into(),
    };
    let cases: Vec<(&str, Vec<BrokerPosition>, &str)> = vec![
        (
            "an option",
            vec![other(2.0, "OPT", "USD")],
            "2 option contracts",
        ),
        (
            "a short option",
            vec![other(-3.0, "OPT", "USD")],
            "short 3 option contracts",
        ),
        (
            "a future",
            vec![other(1.0, "FUT", "USD")],
            "1 futures contract",
        ),
        (
            "a listing in another currency",
            vec![other(100.0, "STK", "CAD")],
            "100 shares listed in CAD",
        ),
        (
            "rows that net to zero",
            vec![other(1.0, "OPT", "USD"), other(-1.0, "OPT", "USD")],
            "1 option contract and short 1 option contract",
        ),
    ];
    for (case, others, words) in cases {
        let w = gldm_pair(138.0);
        w.port.positions.lock().unwrap().extend(others.clone());
        w.engine.sync().await.unwrap();
        assert_eq!(mismatch_state(&w), (vec![], vec![]), "{case}");
        assert_eq!(
            w.engine.last_others(),
            vec![(
                "GLDM".to_string(),
                format!(
                    "Your IBKR paper account also holds {words} under GLDM: that is yours and is not counted."
                )
            )],
            "{case}"
        );
        *w.port.positions.lock().unwrap() = vec![pos("GLDM", 138.0)];
        w.engine.sync().await.unwrap();
        assert_eq!(mismatch_state(&w), (vec![], vec![]), "{case}");
        assert!(w.engine.last_others().is_empty(), "{case}");
        w.port.positions.lock().unwrap().extend(others.clone());
        w.engine.sync().await.unwrap();
        assert_eq!(mismatch_state(&w), (vec![], vec![]), "{case}");
        *w.port.positions.lock().unwrap() = vec![pos("GLDM", 130.0)];
        w.port.positions.lock().unwrap().extend(others.clone());
        w.engine.sync().await.unwrap();
        let plain = gldm_pair(130.0);
        plain.engine.sync().await.unwrap();
        let (lines, halts) = mismatch_state(&w);
        assert_eq!(halts.len(), 1, "{case}: bot1 halted, bot1_ai on alerts");
        assert!(
            lines[0].starts_with("GLDM: the books hold 138, the broker's paper account holds 130"),
            "{case}: {lines:?}"
        );
        assert_eq!((lines, halts), mismatch_state(&plain), "{case}");
        *w.port.positions.lock().unwrap() = vec![pos("GLDM", 138.0)];
        w.port.positions.lock().unwrap().extend(others);
        w.engine.sync().await.unwrap();
        assert_eq!(mismatch_state(&w), (vec![], vec![]), "{case}");
        assert!(w.port.placed.lock().unwrap().is_empty(), "{case}");
    }
}

#[tokio::test]
async fn another_contract_in_a_fund_no_book_trades_is_not_said() {
    let w = gldm_pair(138.0);
    w.port.positions.lock().unwrap().push(BrokerPosition {
        symbol: "SPY".into(),
        shares: 4.0,
        average_cost: 2.0,
        sec_type: "OPT".into(),
        currency: "USD".into(),
    });
    w.engine.sync().await.unwrap();
    assert_eq!(mismatch_state(&w), (vec![], vec![]));
    assert!(w.engine.last_others().is_empty());
}

#[tokio::test]
async fn reconcile_never_acts_in_a_fund_no_book_holds_or_traded() {
    let w = gldm_pair(138.0);
    w.port.positions.lock().unwrap().push(pos("XLE", 5.0));
    w.engine.sync().await.unwrap();
    assert!(
        w.engine
            .last_reconcile()
            .iter()
            .any(|m| m.starts_with("XLE:")),
        "{:?}",
        w.engine.last_reconcile()
    );
    let reads = w.port.positions_reads.load(SeqCst);
    let mine = |e: anyhow::Error| {
        let t = format!("{e:#}");
        assert!(t.contains("no paper book holds or ever traded XLE"), "{t}");
    };
    mine(w.engine.reconcile_look("XLE").await.unwrap_err());
    let mut shares = std::collections::BTreeMap::new();
    shares.insert("bot1".to_string(), 5.0);
    mine(
        w.engine
            .books_follow_broker("XLE", &shares, Some(90.0), store::CashRule::Unchanged, "J")
            .await
            .unwrap_err(),
    );
    mine(w.engine.reconcile_order_preview("XLE").await.unwrap_err());
    mine(
        w.engine
            .reconcile_order_send("XLE", "1-1", Side::Sell, 5, 90.0, "J")
            .await
            .unwrap_err(),
    );
    assert_eq!(w.port.positions_reads.load(SeqCst), reads, "nothing read");
    assert!(w.port.placed.lock().unwrap().is_empty());
    assert_eq!(w.store.position("bot1", Mode::Paper, "XLE").unwrap(), 0.0);
    assert_eq!(w.store.count("book_adjustments").unwrap(), 0);
}

#[tokio::test]
async fn the_broker_sells_only_its_extra_shares_and_only_in_the_session() {
    let w = gldm_pair(150.0);
    w.engine.sync().await.unwrap();
    let p = w.engine.reconcile_order_preview("GLDM").await.unwrap();
    assert_eq!(
        (p.side, p.shares),
        (Side::Sell, 12),
        "only what is beyond the books"
    );
    assert_eq!(p.limit, 69.3);
    let shut = gldm_pair(150.0);
    let at = calendar::ny_time(day(), 17, 0);
    let mut e = Engine::new(
        &Settings::load(shut.dir.path()).unwrap(),
        &Settings::load(shut.dir.path()).unwrap().live_switch(),
        shut.store.clone(),
        shut.port.clone(),
        shut.msgs.clone(),
        Arc::new(move || at),
    )
    .unwrap();
    e.confirm_after = std::time::Duration::ZERO;
    e.sync().await.unwrap();
    let err = e.reconcile_order_preview("GLDM").await.unwrap_err();
    assert!(format!("{err:#}").contains("regular session"), "{err:#}");
}

#[tokio::test]
async fn set_cash_is_a_cash_adjustment_and_refuses_what_it_must() {
    let w = world();
    w.engine.sync().await.unwrap();
    let words = w
        .engine
        .set_cash(
            "bot1",
            store::CashHow::Add,
            500.0,
            store::CashReason::Deposit,
            "J",
        )
        .await
        .unwrap();
    assert!(words.contains("not a trade"), "{words}");
    let b = w.store.book("bot1", Mode::Paper).unwrap().unwrap();
    assert_eq!((b.cash, b.money), (5500.0, 5500.0));
    let e = w
        .engine
        .set_cash(
            "bot1",
            store::CashHow::Take,
            6000.0,
            store::CashReason::Withdrawal,
            "J",
        )
        .await
        .unwrap_err();
    assert!(format!("{e:#}").contains("below zero"), "{e:#}");
    w.store
        .insert_order(&store::NewOrder {
            strategy: "bot1".into(),
            mode: Mode::Paper,
            version: "v".into(),
            order_ref: "bot1-s".into(),
            parent_ref: None,
            session_day: "2026-11-27".into(),
            symbol: "QQQM".into(),
            side: Side::Buy,
            shares: 1.0,
            order_type: "LMT".into(),
            limit_price: Some(100.0),
            stop_price: None,
            est_price: 100.0,
        })
        .unwrap();
    let e = w
        .engine
        .set_cash(
            "bot1",
            store::CashHow::Add,
            1.0,
            store::CashReason::Deposit,
            "J",
        )
        .await
        .unwrap_err();
    assert!(
        format!("{e:#}").contains("bot1-s is still sending"),
        "{e:#}"
    );
}

#[tokio::test]
async fn on_live_the_actions_keep_jeszies_own_shares_apart() {
    let w = world();
    let settings = Settings::load(w.dir.path()).unwrap();
    let live_port = Arc::new(FakePort::default());
    *live_port.account_id.lock().unwrap() = Some("U7654321".into());
    *live_port.positions.lock().unwrap() = vec![pos("GLDM", 10.0)];
    let at = calendar::ny_time(day(), 10, 0);
    let mut live = Engine::new(
        &settings,
        &station_core::LiveSwitch {
            mode: Mode::Live,
            mismatch: None,
        },
        w.store.clone(),
        live_port.clone(),
        w.msgs.clone(),
        Arc::new(move || at),
    )
    .unwrap();
    live.confirm_after = std::time::Duration::ZERO;
    w.engine
        .set_strategy_mode("bot1", Mode::Live, "test")
        .unwrap();
    live.sync().await.unwrap();
    hold_in(&w.store, "bot1", Mode::Live, "GLDM", 69.0, "l1");
    w.store
        .put_bars(
            "GLDM",
            &[station_core::Bar {
                date: NaiveDate::from_ymd_opt(2026, 11, 26).unwrap(),
                open: 70.0,
                high: 70.0,
                low: 70.0,
                close: 70.0,
                volume: 1.0,
            }],
        )
        .unwrap();
    *live_port.positions.lock().unwrap() = vec![pos("GLDM", 70.0)];
    live.sync().await.unwrap();
    let l = live.reconcile_look("GLDM").await.unwrap();
    assert_eq!(
        (l.account, l.own, l.broker, l.books_total),
        (70.0, 10.0, 60.0, 69.0)
    );
    let (reads, previews) = (
        live_port.positions_reads.load(SeqCst),
        live_port.previews.load(SeqCst),
    );
    let e = live.reconcile_order_preview("GLDM").await.unwrap_err();
    assert_eq!(format!("{e:#}"), engine::reconcile::LIVE_ORDER_CLOSED);
    let e = live
        .reconcile_order_send("GLDM", "1-1", Side::Buy, 9, 70.0, "J")
        .await
        .unwrap_err();
    assert_eq!(format!("{e:#}"), engine::reconcile::LIVE_ORDER_CLOSED);
    assert_eq!(
        live_port.positions_reads.load(SeqCst),
        reads,
        "nothing read"
    );
    assert_eq!(live_port.previews.load(SeqCst), previews, "no what-if");
    assert!(live_port.placed.lock().unwrap().is_empty(), "nothing sent");
    assert_eq!(w.store.count("reconcile_orders").unwrap(), 0);
    assert!(w.port.placed.lock().unwrap().is_empty(), "nothing on paper");
    let mut shares = std::collections::BTreeMap::new();
    shares.insert("bot1".to_string(), 60.0);
    let words = live
        .books_follow_broker("GLDM", &shares, None, store::CashRule::ByValue, "J")
        .await
        .unwrap();
    assert!(words.contains("agree in GLDM"), "{words}");
    assert_eq!(w.store.position("bot1", Mode::Live, "GLDM").unwrap(), 60.0);
    assert_eq!(
        w.store.live_baseline().unwrap().unwrap().get("GLDM"),
        Some(&10.0)
    );
    assert!(
        w.msgs
            .sent()
            .iter()
            .any(|m| m.starts_with("LIVE Reconcile (live)"))
    );
    let c = live
        .set_cash(
            "bot1",
            store::CashHow::Add,
            10.0,
            store::CashReason::Correction,
            "J",
        )
        .await
        .unwrap();
    assert!(c.contains("correction"), "{c}");
    assert!(
        w.msgs
            .sent()
            .iter()
            .any(|m| m.contains("no money moved at the broker"))
    );
}

use engine::own::{ANSWERED, ASKED, CancelDone, ChangeChecked, ChangeDone, Held, UNCLEAR};

const R: &str = "bot1-20261127-QQQM-BUY";

impl World {
    fn notes(&self, kind: &str) -> usize {
        self.store.notes(kind, Some(R)).unwrap().len()
    }

    fn row(&self) -> store::OrderRow {
        self.store.order_by_ref(Mode::Paper, R).unwrap().unwrap()
    }

    async fn part_fill(&self) {
        self.port.execs.lock().unwrap().push(BrokerExecution {
            exec_id: "own.01".into(),
            order_id: 100,
            order_ref: R.into(),
            symbol: "QQQM".into(),
            side: Side::Buy,
            shares: 1.0,
            price: 100.0,
            commission: Some(1.0),
            time: "20261127 10:00:01".into(),
        });
        *self.port.positions.lock().unwrap() = vec![pos("QQQM", 1.0)];
        self.engine.sync().await.unwrap();
        assert_eq!(self.engine.filled_shares(R).unwrap(), 1.0);
    }
}

#[tokio::test]
async fn own_cancel_cancels_a_working_order_once_and_keeps_its_history() {
    let w = world();
    w.submit(&buy(3)).await.unwrap();
    std::fs::write(w.dir.path().join("PAUSE"), "").unwrap();
    let k = w.key("bot1");
    let out = w.engine.cancel_own(&k, R).await.unwrap();
    assert_eq!(
        out,
        CancelDone::Answer {
            word: "cancelled".into()
        }
    );
    assert_eq!(w.row().status, "cancelled");
    assert_eq!((w.notes(ASKED), w.notes(ANSWERED)), (1, 1));
    assert_eq!(w.port.cancels.load(SeqCst), 1);
    assert_eq!(w.port.placed.lock().unwrap().len(), 1);
    let CancelDone::Refused(why) = w.engine.cancel_own(&k, R).await.unwrap() else {
        panic!()
    };
    assert!(
        why.contains("not working any more: it is cancelled"),
        "{why}"
    );
    assert_eq!(w.port.cancels.load(SeqCst), 1);
    std::fs::remove_file(w.dir.path().join("PAUSE")).unwrap();
    let again = w.submit(&buy(3)).await.unwrap();
    assert_eq!(reason(&again), SkipReason::WorkingOrder);
}

#[tokio::test]
async fn own_cancel_refuses_another_books_order_and_an_unknown_reference() {
    let w = world();
    w.submit(&buy(3)).await.unwrap();
    let other = w.key("bot1_ai");
    let CancelDone::Refused(why) = w.engine.cancel_own(&other, R).await.unwrap() else {
        panic!()
    };
    assert!(why.contains("is bot1's order"), "{why}");
    let CancelDone::Refused(why) = w
        .engine
        .cancel_own(&other, "bot1_ai-20261127-XYZ-BUY")
        .await
        .unwrap()
    else {
        panic!()
    };
    assert!(why.starts_with("no order"), "{why}");
    assert_eq!(w.port.cancels.load(SeqCst), 0);
    assert_eq!(w.row().status, "working");
    assert_eq!(w.notes(ASKED), 0);
}

#[tokio::test]
async fn own_cancel_too_late_it_filled_and_the_read_back_books_it() {
    let w = world();
    w.submit(&buy(3)).await.unwrap();
    *w.port.cancel_answer.lock().unwrap() = Some("filled".into());
    let out = w.engine.cancel_own(&w.key("bot1"), R).await.unwrap();
    assert_eq!(
        out,
        CancelDone::Answer {
            word: "filled".into()
        }
    );
    w.port.open.lock().unwrap().clear();
    w.port.execs.lock().unwrap().push(BrokerExecution {
        exec_id: "own.02".into(),
        order_id: 100,
        order_ref: R.into(),
        symbol: "QQQM".into(),
        side: Side::Buy,
        shares: 3.0,
        price: 99.9,
        commission: Some(1.0),
        time: "20261127 10:00:02".into(),
    });
    w.port.completed.lock().unwrap().push(OpenOrder {
        order_id: 100,
        parent_id: 0,
        order_ref: R.into(),
        symbol: "QQQM".into(),
        side: "BUY".into(),
        shares: 3.0,
        order_type: "LMT".into(),
        status: "Filled".into(),
        aux_price: None,
    });
    *w.port.positions.lock().unwrap() = vec![pos("QQQM", 3.0)];
    w.engine.sync().await.unwrap();
    assert_eq!(w.row().status, "filled");
    assert_eq!(w.store.position("bot1", Mode::Paper, "QQQM").unwrap(), 3.0);
}

#[tokio::test]
async fn own_cancel_after_a_part_fill_keeps_the_shares_filled() {
    let w = world();
    w.submit(&buy(3)).await.unwrap();
    w.part_fill().await;
    let out = w.engine.cancel_own(&w.key("bot1"), R).await.unwrap();
    assert_eq!(
        out,
        CancelDone::Answer {
            word: "cancelled".into()
        }
    );
    assert_eq!(w.row().status, "cancelled");
    assert_eq!(w.store.position("bot1", Mode::Paper, "QQQM").unwrap(), 1.0);
    assert_eq!(w.engine.filled_shares(R).unwrap(), 1.0);
}

#[tokio::test]
async fn own_cancel_with_no_clear_answer_is_not_asked_again_until_a_read_back() {
    let w = world();
    w.submit(&buy(3)).await.unwrap();
    let k = w.key("bot1");
    *w.port.cancel_answer.lock().unwrap() = Some("cancel sent".into());
    let CancelDone::Unclear(why) = w.engine.cancel_own(&k, R).await.unwrap() else {
        panic!()
    };
    assert!(why.contains("cancel sent"), "{why}");
    assert_eq!(w.row().status, "working");
    assert_eq!((w.notes(ASKED), w.notes(ANSWERED)), (1, 0));
    for _ in 0..2 {
        let CancelDone::Refused(why) = w.engine.cancel_own(&k, R).await.unwrap() else {
            panic!()
        };
        assert!(why.contains("no clear answer"), "{why}");
        let ChangeChecked::Refused { detail, .. } =
            w.engine.preview_change(&k, R, 99.0).await.unwrap()
        else {
            panic!()
        };
        assert!(detail.contains("no clear answer"), "{detail}");
    }
    assert_eq!(w.port.cancels.load(SeqCst), 1);
    tokio::time::sleep(std::time::Duration::from_millis(3)).await;
    w.engine.sync().await.unwrap();
    *w.port.cancel_answer.lock().unwrap() = None;
    let out = w.engine.cancel_own(&k, R).await.unwrap();
    assert_eq!(
        out,
        CancelDone::Answer {
            word: "cancelled".into()
        }
    );
    assert_eq!(w.port.cancels.load(SeqCst), 2);
}

#[tokio::test]
async fn own_change_is_one_modify_of_the_same_order_for_its_total_shares() {
    let w = world();
    w.submit(&buy(3)).await.unwrap();
    w.part_fill().await;
    let k = w.key("bot1");
    let p = w.engine.preview_change(&k, R, 99.5).await.unwrap();
    let ChangeChecked::Passed {
        old,
        new,
        filled,
        rest,
        ..
    } = p
    else {
        panic!("{p:?}")
    };
    assert_eq!((old, new, filled, rest), (100.0, 99.5, 1.0, 2));
    assert!(w.port.modified.lock().unwrap().is_empty());
    let out = w
        .engine
        .change_price(&k, R, 100.0, 99.5, 1.0)
        .await
        .unwrap();
    assert_eq!(
        out,
        ChangeDone::Answer {
            status: "working".into(),
            detail: "PreSubmitted".into()
        }
    );
    let m = w.port.modified.lock().unwrap().clone();
    assert_eq!(m.len(), 1);
    assert_eq!(m[0].order_id, 100);
    assert_eq!(m[0].spec.order_ref, R);
    assert_eq!(m[0].spec.symbol, "QQQM");
    assert_eq!(m[0].spec.side, Side::Buy);
    assert_eq!(m[0].spec.shares, 3);
    assert_eq!(m[0].spec.kind, OrderKind::Limit(99.5));
    assert!(m[0].spec.stop.is_none());
    assert_eq!(w.port.cancels.load(SeqCst), 0);
    assert_eq!(w.port.placed.lock().unwrap().len(), 1);
    let row = w.row();
    assert_eq!(
        (row.status.as_str(), row.limit_price),
        ("working", Some(99.5))
    );
    assert_eq!((w.notes(ASKED), w.notes(ANSWERED)), (1, 1));
    for new in [99.5, 99.0] {
        let ChangeDone::Refused { detail, .. } =
            w.engine.change_price(&k, R, 100.0, new, 1.0).await.unwrap()
        else {
            panic!()
        };
        assert!(detail.contains("at 99.50"), "{detail}");
    }
    assert_eq!(w.port.modified.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn own_change_is_refused_once_the_order_moved() {
    let w = world();
    w.submit(&buy(3)).await.unwrap();
    let k = w.key("bot1");
    assert!(matches!(
        w.engine.preview_change(&k, R, 99.5).await.unwrap(),
        ChangeChecked::Passed { .. }
    ));
    w.part_fill().await;
    let ChangeDone::Refused { detail, .. } = w
        .engine
        .change_price(&k, R, 100.0, 99.5, 0.0)
        .await
        .unwrap()
    else {
        panic!()
    };
    assert!(detail.contains("filled now"), "{detail}");
    let ChangeDone::Refused { detail, .. } = w
        .engine
        .change_price(&w.key("bot1_ai"), R, 100.0, 99.5, 1.0)
        .await
        .unwrap()
    else {
        panic!()
    };
    assert!(detail.contains("is bot1's order"), "{detail}");
    w.engine.cancel_own(&k, R).await.unwrap();
    let ChangeDone::Refused { detail, .. } = w
        .engine
        .change_price(&k, R, 100.0, 99.5, 1.0)
        .await
        .unwrap()
    else {
        panic!()
    };
    assert!(detail.contains("not working any more"), "{detail}");
    assert!(w.port.modified.lock().unwrap().is_empty());
}

#[tokio::test]
async fn own_change_runs_the_checks_of_a_new_order_at_the_new_price() {
    let w = world();
    w.submit(&buy(3)).await.unwrap();
    let k = w.key("bot1");
    let ChangeChecked::Refused { reason, detail } =
        w.engine.preview_change(&k, R, 1600.0).await.unwrap()
    else {
        panic!()
    };
    assert_eq!(reason, Some(SkipReason::OverOrderLimit), "{detail}");
    let ChangeDone::Refused { reason, .. } = w
        .engine
        .change_price(&k, R, 100.0, 1600.0, 0.0)
        .await
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(reason, Some(SkipReason::OverOrderLimit));
    assert!(saved_reasons(&w, "bot1").contains(&"over_order_limit".to_string()));
    *w.port.preview_reject.lock().unwrap() = Some("no (test)".into());
    let ChangeChecked::Refused { reason, .. } = w.engine.preview_change(&k, R, 99.0).await.unwrap()
    else {
        panic!()
    };
    assert_eq!(reason, Some(SkipReason::PreviewFailed));
    *w.port.preview_reject.lock().unwrap() = None;
    for bad in [100.0, 0.0, f64::NAN] {
        assert!(matches!(
            w.engine.preview_change(&k, R, bad).await.unwrap(),
            ChangeChecked::Refused { reason: None, .. }
        ));
    }
    assert!(w.port.modified.lock().unwrap().is_empty());
    assert_eq!(w.row().limit_price, Some(100.0));
}

#[tokio::test]
async fn own_change_with_no_clear_answer_keeps_the_price_and_is_not_sent_again() {
    let w = world();
    w.submit(&buy(3)).await.unwrap();
    let k = w.key("bot1");
    *w.port.modify_error.lock().unwrap() = Some(BrokerError::Timeout("modify: no status".into()));
    let out = w
        .engine
        .change_price(&k, R, 100.0, 99.0, 0.0)
        .await
        .unwrap();
    assert!(matches!(out, ChangeDone::Unclear(_)), "{out:?}");
    assert_eq!(w.row().limit_price, Some(100.0));
    let ChangeDone::Refused { detail, .. } = w
        .engine
        .change_price(&k, R, 100.0, 99.0, 0.0)
        .await
        .unwrap()
    else {
        panic!()
    };
    assert!(detail.contains("no clear answer"), "{detail}");
    assert_eq!(w.port.modified.lock().unwrap().len(), 1);
    tokio::time::sleep(std::time::Duration::from_millis(3)).await;
    w.engine.sync().await.unwrap();
    *w.port.modify_error.lock().unwrap() = None;
    *w.port.modify_status.lock().unwrap() = Some("rejected".into());
    let out = w
        .engine
        .change_price(&k, R, 100.0, 99.0, 0.0)
        .await
        .unwrap();
    assert!(
        matches!(&out, ChangeDone::Answer { status, .. } if status == "rejected"),
        "{out:?}"
    );
    let row = w.row();
    assert_eq!(
        (row.status.as_str(), row.limit_price),
        ("working", Some(100.0))
    );
}

#[tokio::test]
async fn own_change_is_believed_only_when_ibkrs_open_orders_show_the_new_price() {
    async fn changed(w: &World) -> ChangeDone {
        w.engine
            .change_price(&w.key("bot1"), R, 100.0, 99.0, 0.0)
            .await
            .unwrap()
    }
    let w = world();
    w.submit(&buy(3)).await.unwrap();
    w.port.modify_keeps_price.store(true, SeqCst);
    let out = changed(&w).await;
    assert_eq!(
        out,
        ChangeDone::NotSeen {
            status: "working".into(),
            detail: "PreSubmitted".into(),
            held: Held::At(100.0)
        }
    );
    assert_eq!(w.row().limit_price, Some(100.0));
    assert_eq!((w.notes(ANSWERED), w.notes(UNCLEAR)), (0, 1));
    let ChangeDone::Refused { detail, .. } = changed(&w).await else {
        panic!()
    };
    assert!(detail.contains("no clear answer"), "{detail}");
    assert_eq!(w.port.modified.lock().unwrap().len(), 1);
    let w = world();
    w.submit(&buy(3)).await.unwrap();
    w.port.modify_drops.store(true, SeqCst);
    let out = changed(&w).await;
    assert!(
        matches!(
            &out,
            ChangeDone::NotSeen {
                held: Held::NotListed,
                ..
            }
        ),
        "{out:?}"
    );
    assert_eq!(w.row().limit_price, Some(100.0));
    let w = world();
    w.submit(&buy(3)).await.unwrap();
    w.port.limits_fail_after_modify.store(true, SeqCst);
    let out = changed(&w).await;
    assert!(
        matches!(
            &out,
            ChangeDone::NotSeen {
                held: Held::Unread(_),
                ..
            }
        ),
        "{out:?}"
    );
    assert_eq!(w.row().limit_price, Some(100.0));
    let w = world();
    w.submit(&buy(3)).await.unwrap();
    let out = changed(&w).await;
    assert!(
        matches!(&out, ChangeDone::Answer { status, .. } if status == "working"),
        "{out:?}"
    );
    assert_eq!(w.row().limit_price, Some(99.0));
    assert_eq!((w.notes(ANSWERED), w.notes(UNCLEAR)), (1, 0));
}

#[tokio::test]
async fn own_change_of_an_earlier_days_order_leaves_todays_total_as_it_is() {
    let w = world();
    w.submit(&buy(3)).await.unwrap();
    w.submit(&limit("bot1", "SPY", Side::Buy, 29, 100.0))
        .await
        .unwrap();
    let old = "bot1-20261126-QQQM-BUY";
    w.store
        .insert_order(&store::NewOrder {
            strategy: "bot1".into(),
            mode: Mode::Paper,
            version: "0123456789abcdef".into(),
            order_ref: old.into(),
            parent_ref: None,
            session_day: "2026-11-26".into(),
            symbol: "IWM".into(),
            side: Side::Buy,
            shares: 25.0,
            order_type: "LMT".into(),
            limit_price: Some(100.0),
            stop_price: None,
            est_price: 100.0,
        })
        .unwrap();
    w.store
        .update_order(Mode::Paper, old, "working", Some(900), "")
        .unwrap();
    let ChangeChecked::Refused { reason, detail } = w
        .engine
        .preview_change(&w.key("bot1"), old, 101.0)
        .await
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(reason, Some(SkipReason::OverDayLimit), "{detail}");
    assert!(detail.contains("$3200.00 already today"), "{detail}");
}

#[tokio::test]
async fn own_change_compares_ibkrs_order_id_with_the_books() {
    let w = world();
    w.submit(&buy(3)).await.unwrap();
    let k = w.key("bot1");
    *w.port.modify_answers_id.lock().unwrap() = Some(555);
    let out = w
        .engine
        .change_price(&k, R, 100.0, 99.0, 0.0)
        .await
        .unwrap();
    let ChangeDone::Unclear(why) = out else {
        panic!("{out:?}")
    };
    assert!(why.contains("order id 555, not 100"), "{why}");
    assert_eq!(w.row().limit_price, Some(100.0));
    assert_eq!((w.notes(ANSWERED), w.notes(UNCLEAR)), (0, 1));
    let w = world();
    w.submit(&buy(3)).await.unwrap();
    w.port.open.lock().unwrap()[0].order_id = 777;
    w.port.limits.lock().unwrap().insert(777, 100.0);
    let ChangeDone::Refused { detail, .. } = w
        .engine
        .change_price(&w.key("bot1"), R, 100.0, 99.0, 0.0)
        .await
        .unwrap()
    else {
        panic!()
    };
    assert!(
        detail.contains("as order id 777, the books as 100"),
        "{detail}"
    );
    assert!(w.port.modified.lock().unwrap().is_empty());
}

#[tokio::test]
async fn own_cancel_and_change_refuse_a_stop_and_a_brackets_part() {
    let w = world();
    let mut i = buy(2);
    i.stop = Some(90.0);
    w.submit(&i).await.unwrap();
    let stop = format!("{R}-STOP");
    let k = w.key("bot1");
    let CancelDone::Refused(why) = w.engine.cancel_own(&k, &stop).await.unwrap() else {
        panic!()
    };
    assert!(
        why.contains("is a stop: a stop is not cancelled or changed here"),
        "{why}"
    );
    let CancelDone::Refused(why) = w.engine.cancel_own(&k, R).await.unwrap() else {
        panic!()
    };
    assert!(why.contains("is part of a bracket"), "{why}");
    for r in [R, stop.as_str()] {
        let ChangeChecked::Refused { detail, .. } =
            w.engine.preview_change(&k, r, 99.0).await.unwrap()
        else {
            panic!()
        };
        assert!(
            detail.contains("is a stop") || detail.contains("is part of a bracket"),
            "{detail}"
        );
    }
    assert_eq!(w.port.cancels.load(SeqCst), 0);
    assert!(w.port.modified.lock().unwrap().is_empty());
    assert_eq!(w.notes(ASKED), 0);
}

#[tokio::test]
async fn own_unclear_guard_is_cleared_only_by_a_read_back_begun_after_the_ask() {
    let w = world();
    w.submit(&buy(3)).await.unwrap();
    let k = w.key("bot1");
    *w.port.cancel_answer.lock().unwrap() = Some("cancel sent".into());
    let gate = Arc::new(tokio::sync::Notify::new());
    *w.port.positions_gate.lock().unwrap() = Some(gate.clone());
    let reads = w.port.positions_reads.load(SeqCst);
    let (synced, asked) = tokio::join!(w.engine.sync(), async {
        while w.port.positions_reads.load(SeqCst) == reads {
            tokio::task::yield_now().await;
        }
        let out = w.engine.cancel_own(&k, R).await.unwrap();
        *w.port.positions_gate.lock().unwrap() = None;
        gate.notify_one();
        out
    });
    synced.unwrap();
    assert!(matches!(asked, CancelDone::Unclear(_)), "{asked:?}");
    assert!(
        w.engine.unclear_step(R).unwrap().is_some(),
        "a read-back begun before the ask cleared the guard"
    );
    let settings = Settings::load(w.dir.path()).unwrap();
    let at = calendar::ny_time(day(), 10, 0);
    let mut again = Engine::new(
        &settings,
        &settings.live_switch(),
        w.store.clone(),
        w.port.clone(),
        w.msgs.clone(),
        Arc::new(move || at),
    )
    .unwrap();
    again.confirm_after = std::time::Duration::ZERO;
    let k2 = again.claim("bot1").unwrap();
    let CancelDone::Refused(why) = again.cancel_own(&k2, R).await.unwrap() else {
        panic!()
    };
    assert!(why.contains("no clear answer"), "{why}");
    assert_eq!(w.port.cancels.load(SeqCst), 1);
    tokio::time::sleep(std::time::Duration::from_millis(3)).await;
    again.sync().await.unwrap();
    assert!(again.unclear_step(R).unwrap().is_none());
}

#[tokio::test]
async fn own_change_is_not_sent_when_ibkr_holds_another_price_than_the_books() {
    let w = world();
    w.submit(&buy(3)).await.unwrap();
    w.port.limits.lock().unwrap().insert(100, 98.0);
    let ChangeDone::Refused { detail, .. } = w
        .engine
        .change_price(&w.key("bot1"), R, 100.0, 99.0, 0.0)
        .await
        .unwrap()
    else {
        panic!()
    };
    assert!(detail.contains("shows 98.00"), "{detail}");
    *w.port.limits_error.lock().unwrap() = Some(BrokerError::Timeout("no end".into()));
    let ChangeDone::Refused { detail, .. } = w
        .engine
        .change_price(&w.key("bot1"), R, 100.0, 99.0, 0.0)
        .await
        .unwrap()
    else {
        panic!()
    };
    assert!(detail.contains("could not be read"), "{detail}");
    assert!(w.port.modified.lock().unwrap().is_empty());
    assert_eq!(w.notes(ASKED), 0);
}

fn mark(w: &World) -> Option<engine::own::PriceMark> {
    let r = w.row();
    engine::own::price_mark(&w.store, Mode::Paper, R, r.limit_price, &r.status).unwrap()
}

fn price_changes(w: &World) -> Vec<serde_json::Map<String, serde_json::Value>> {
    w.store
        .query_json(
            "SELECT what, before, after, by FROM changes WHERE what LIKE 'order price%'",
            &[],
        )
        .unwrap()
}

#[tokio::test]
async fn own_lagging_list_is_marked_and_ibkrs_price_is_taken_only_by_the_take() {
    let w = world();
    w.submit(&buy(3)).await.unwrap();
    let k = w.key("bot1");
    w.port.modify_keeps_price.store(true, SeqCst);
    let out = w
        .engine
        .change_price(&k, R, 100.0, 99.0, 0.0)
        .await
        .unwrap();
    assert!(matches!(out, ChangeDone::NotSeen { .. }), "{out:?}");
    assert_eq!(mark(&w), None, "the list showed the books' price");
    w.port.limits.lock().unwrap().insert(100, 99.0);
    tokio::time::sleep(std::time::Duration::from_millis(3)).await;
    w.engine.sync().await.unwrap();
    assert_eq!(
        w.row().limit_price,
        Some(100.0),
        "a read-back set the price"
    );
    let ChangeChecked::Refused { detail, .. } = w.engine.preview_change(&k, R, 98.5).await.unwrap()
    else {
        panic!()
    };
    assert!(
        detail.contains("IBKR holds") && detail.contains("Take IBKR's price"),
        "{detail}"
    );
    let m = mark(&w).expect("marked");
    assert_eq!((m.ibkr, m.books), (99.0, 100.0));
    assert_eq!(m.words(), "IBKR holds 99.00; the books say 100.00");
    let _ = w.engine.preview_change(&k, R, 98.5).await.unwrap();
    assert_eq!(w.notes(engine::own::PRICE_DIFFERS), 1);
    w.engine.sync().await.unwrap();
    assert_eq!(w.row().limit_price, Some(100.0));
    assert!(mark(&w).is_some());
    let placed = w.port.placed.lock().unwrap().len();
    let modified = w.port.modified.lock().unwrap().len();
    let cancels = w.port.cancels.load(SeqCst);
    let previews = w.port.previews.load(SeqCst);
    let t = w.engine.take_ibkr_price(&k, R, 100.0, 99.0).await.unwrap();
    assert_eq!(
        t,
        engine::own::Taken::Taken {
            old: 100.0,
            new: 99.0
        }
    );
    assert_eq!(w.port.placed.lock().unwrap().len(), placed);
    assert_eq!(w.port.modified.lock().unwrap().len(), modified);
    assert_eq!(w.port.cancels.load(SeqCst), cancels);
    assert_eq!(w.port.previews.load(SeqCst), previews);
    assert_eq!(w.row().limit_price, Some(99.0));
    assert_eq!(mark(&w), None);
    let c = price_changes(&w);
    assert_eq!(c.len(), 1, "{c:?}");
    assert_eq!(c[0]["before"], "BUY 3 QQQM LIMIT 100.00 · DAY");
    assert_eq!(
        c[0]["after"],
        "BUY 3 QQQM LIMIT 99.00 · DAY (taken from IBKR's list)"
    );
    assert_eq!(c[0]["by"], "Jeszie (screen)");
    w.port.modify_keeps_price.store(false, SeqCst);
    let p = w.engine.preview_change(&k, R, 98.5).await.unwrap();
    assert!(matches!(p, ChangeChecked::Passed { .. }), "{p:?}");
    let out = w.engine.change_price(&k, R, 99.0, 98.5, 0.0).await.unwrap();
    assert!(
        matches!(&out, ChangeDone::Answer { status, .. } if status == "working"),
        "{out:?}"
    );
    assert_eq!(w.row().limit_price, Some(98.5));
    assert_eq!(price_changes(&w).len(), 2);
    w.store
        .set_limit_price(Mode::Paper, R, 100.0, "test: back to the first price")
        .unwrap();
    assert_eq!(mark(&w), None);
}

#[tokio::test]
async fn own_price_is_not_set_without_its_changes_row() {
    let base = world();
    let db = base.dir.path().join("data/station.db");
    std::fs::create_dir_all(db.parent().unwrap()).unwrap();
    let file_store = Arc::new(Store::open(&db).unwrap());
    let settings = Settings::load(base.dir.path()).unwrap();
    let at = calendar::ny_time(day(), 10, 0);
    let mut eng = Engine::new(
        &settings,
        &settings.live_switch(),
        file_store.clone(),
        base.port.clone(),
        base.msgs.clone(),
        Arc::new(move || at),
    )
    .unwrap();
    eng.confirm_after = std::time::Duration::ZERO;
    let w = World {
        keys: Default::default(),
        dir: base.dir,
        engine: eng,
        port: base.port,
        msgs: base.msgs,
        store: file_store,
    };
    w.submit(&buy(3)).await.unwrap();
    let k = w.key("bot1");
    let raw = rusqlite::Connection::open(&db).unwrap();
    raw.execute_batch(
        "CREATE TRIGGER no_changes BEFORE INSERT ON changes BEGIN SELECT RAISE(ABORT, 'test: no row in changes'); END;",
    )
    .unwrap();
    let out = w
        .engine
        .change_price(&k, R, 100.0, 99.0, 0.0)
        .await
        .unwrap();
    let ChangeDone::Unwritten { detail, held } = out else {
        panic!("{out:?}")
    };
    assert!(
        detail.contains("could not be written") && detail.contains("the books keep 100.00"),
        "{detail}"
    );
    assert_eq!(held, Held::At(99.0));
    assert_eq!(w.row().limit_price, Some(100.0));
    let m = mark(&w).expect("marked");
    assert_eq!((m.ibkr, m.books), (99.0, 100.0));
    let engine::own::Taken::Refused(why) =
        w.engine.take_ibkr_price(&k, R, 100.0, 99.0).await.unwrap()
    else {
        panic!()
    };
    assert!(why.contains("could not be written"), "{why}");
    assert_eq!(w.row().limit_price, Some(100.0));
    raw.execute_batch("DROP TRIGGER no_changes;").unwrap();
    assert_eq!(
        w.engine.take_ibkr_price(&k, R, 100.0, 99.0).await.unwrap(),
        engine::own::Taken::Taken {
            old: 100.0,
            new: 99.0
        }
    );
    assert_eq!(price_changes(&w).len(), 1);
}

#[tokio::test]
async fn own_take_writes_nothing_unless_ibkrs_list_shows_the_order_at_the_named_price() {
    let w = world();
    w.submit(&buy(3)).await.unwrap();
    let k = w.key("bot1");
    let take = |b: f64, i: f64| {
        let (w, k) = (&w, k.clone());
        async move { w.engine.take_ibkr_price(&k, R, b, i).await.unwrap() }
    };
    assert_eq!(take(100.0, 100.0).await, engine::own::Taken::Same(100.0));
    w.port.limits.lock().unwrap().insert(100, 99.0);
    let engine::own::Taken::Refused(why) = take(101.0, 99.0).await else {
        panic!()
    };
    assert!(why.contains("not the 101.00 your confirm named"), "{why}");
    let engine::own::Taken::Refused(why) = take(100.0, 98.0).await else {
        panic!()
    };
    assert!(
        why.contains("shows 99.00") && why.contains("not the 98.00"),
        "{why}"
    );
    w.port.open.lock().unwrap()[0].shares = 2.0;
    let engine::own::Taken::Refused(why) = take(100.0, 99.0).await else {
        panic!()
    };
    assert!(why.contains("nothing was written"), "{why}");
    w.port.open.lock().unwrap()[0].shares = 3.0;
    *w.port.limits_error.lock().unwrap() = Some(BrokerError::Timeout("no end".into()));
    let engine::own::Taken::Refused(why) = take(100.0, 99.0).await else {
        panic!()
    };
    assert!(why.contains("could not be read"), "{why}");
    *w.port.limits_error.lock().unwrap() = None;
    *w.port.open_error.lock().unwrap() = Some(BrokerError::Timeout("open orders".into()));
    let engine::own::Taken::Refused(why) = take(100.0, 99.0).await else {
        panic!()
    };
    assert!(why.contains("could not be read"), "{why}");
    *w.port.open_error.lock().unwrap() = None;
    let gone = w.port.open.lock().unwrap().remove(0);
    let engine::own::Taken::Refused(why) = take(100.0, 99.0).await else {
        panic!()
    };
    assert!(why.contains("do not list"), "{why}");
    w.port.open.lock().unwrap().push(gone);
    assert_eq!(w.row().limit_price, Some(100.0));
    assert!(price_changes(&w).is_empty());
    assert!(w.port.modified.lock().unwrap().is_empty());
    assert_eq!(w.port.cancels.load(SeqCst), 0);
    assert_eq!(
        take(100.0, 99.0).await,
        engine::own::Taken::Taken {
            old: 100.0,
            new: 99.0
        }
    );
}

const ME_ROOMY: &str = r#"
mode: paper
claude_money: own_book
autonomy:
  bot1: {paper: auto, live: alerts}
  me: {paper: auto, live: alerts}
  meow: {paper: auto, live: auto}
paper_money: {bot1: 5000, me: 5000, meow: 5000}
limits:
  bot1: {per_order: 3000, per_day: 20000}
  me: {per_order: 3000, per_day: 20000}
  meow: {per_order: 3000, per_day: 20000}
"#;

impl World {
    async fn own(&self, i: &Intent) -> anyhow::Result<Outcome> {
        self.engine.submit_own(&self.key("me"), i, false).await
    }
}

fn me_buy(shares: u32, price: f64) -> Intent {
    limit("me", "GLDM", Side::Buy, shares, price)
}

fn hold_me(w: &World, shares: f64) {
    w.store
        .insert_order(&store::NewOrder {
            strategy: "me".into(),
            mode: Mode::Paper,
            version: "v".into(),
            order_ref: "me-seed".into(),
            parent_ref: None,
            session_day: "2026-11-25".into(),
            symbol: "GLDM".into(),
            side: Side::Buy,
            shares,
            order_type: "LMT".into(),
            limit_price: Some(100.0),
            stop_price: None,
            est_price: 100.0,
        })
        .unwrap();
    w.store
        .record_fill(&store::Fill {
            mode: Mode::Paper,
            order_ref: "me-seed".into(),
            exec_id: "me-seed-exec".into(),
            symbol: "GLDM".into(),
            side: Side::Buy,
            shares,
            price: 100.0,
            commission: 1.0,
            filled_at: "2026-11-25".into(),
        })
        .unwrap();
}

#[tokio::test]
async fn my_book_numbers_its_orders_of_a_day_at_the_send() {
    let w = world_with(10, 0, ME_ROOMY, |_| {});
    let me = w.key("me");
    assert_eq!(
        sent_ref(&w.own(&me_buy(1, 100.0)).await.unwrap()),
        "me-20261127-GLDM-BUY"
    );
    let p = w.engine.preview_own(&me, &me_buy(2, 99.5)).await.unwrap();
    let engine::Previewed::Passed {
        order_ref, notices, ..
    } = p
    else {
        panic!("{p:?}")
    };
    assert_eq!(order_ref, "me-20261127-GLDM-BUY-2");
    assert!(
        notices
            .iter()
            .any(|n| n.contains("me-20261127-GLDM-BUY-2") && n.contains("order 2")),
        "{notices:?}"
    );
    assert!(
        notices.contains(
            &"You already have BUY 1 GLDM LIMIT 100.00 working: this is a second order."
                .to_string()
        ),
        "{notices:?}"
    );
    assert_eq!(w.store.count("orders").unwrap(), 1);
    assert_eq!(
        sent_ref(&w.own(&me_buy(2, 99.5)).await.unwrap()),
        "me-20261127-GLDM-BUY-2"
    );
    w.engine.cancel(&me, "me-20261127-GLDM-BUY").await.unwrap();
    assert_eq!(
        sent_ref(&w.own(&me_buy(1, 99.0)).await.unwrap()),
        "me-20261127-GLDM-BUY-3"
    );
    hold_me(&w, 5.0);
    assert_eq!(
        sent_ref(
            &w.own(&limit("me", "GLDM", Side::Sell, 1, 101.0))
                .await
                .unwrap()
        ),
        "me-20261127-GLDM-SELL"
    );
    assert_eq!(w.port.placed.lock().unwrap().len(), 4);
    let refs: Vec<String> = w
        .port
        .placed
        .lock()
        .unwrap()
        .iter()
        .map(|s| s.order_ref.clone())
        .collect();
    assert_eq!(
        refs,
        [
            "me-20261127-GLDM-BUY",
            "me-20261127-GLDM-BUY-2",
            "me-20261127-GLDM-BUY-3",
            "me-20261127-GLDM-SELL"
        ]
    );
}

#[tokio::test]
async fn my_books_numbering_stops_at_fifty_a_day_and_says_so() {
    let w = world_with(10, 0, ME_ROOMY, |_| {});
    assert_eq!(engine::OWN_PER_DAY, 50);
    for n in 1..=49 {
        w.store
            .insert_order(&store::NewOrder {
                strategy: "me".into(),
                mode: Mode::Paper,
                version: "v".into(),
                order_ref: engine::own_ref(day(), "GLDM", Side::Buy, n),
                parent_ref: None,
                session_day: day().to_string(),
                symbol: "GLDM".into(),
                side: Side::Buy,
                shares: 1.0,
                order_type: "LMT".into(),
                limit_price: Some(1.0),
                stop_price: None,
                est_price: 1.0,
            })
            .unwrap();
        w.store
            .update_order(
                Mode::Paper,
                &engine::own_ref(day(), "GLDM", Side::Buy, n),
                "cancelled",
                None,
                "",
            )
            .unwrap();
    }
    let fiftieth = w.own(&me_buy(1, 100.0)).await.unwrap();
    assert_eq!(sent_ref(&fiftieth), "me-20261127-GLDM-BUY-50");
    w.engine
        .cancel(&w.key("me"), "me-20261127-GLDM-BUY-50")
        .await
        .unwrap();
    let placed = w.port.placed.lock().unwrap().len();
    let previews = w.port.previews.load(Ordering::SeqCst);
    let p = w
        .engine
        .preview_own(&w.key("me"), &me_buy(1, 100.0))
        .await
        .unwrap();
    let engine::Previewed::Refused {
        reason: why,
        detail,
    } = p
    else {
        panic!("{p:?}")
    };
    assert_eq!(why, SkipReason::WorkingOrder);
    assert!(detail.contains("50 orders of BUY GLDM today"), "{detail}");
    let out = w.own(&me_buy(1, 100.0)).await.unwrap();
    assert_eq!(reason(&out), SkipReason::WorkingOrder);
    assert_eq!(w.port.placed.lock().unwrap().len(), placed);
    assert_eq!(w.port.previews.load(Ordering::SeqCst), previews);
    hold_me(&w, 1.0);
    let out = w
        .own(&limit("me", "GLDM", Side::Sell, 1, 101.0))
        .await
        .unwrap();
    assert_eq!(sent_ref(&out), "me-20261127-GLDM-SELL");
}

#[tokio::test]
async fn my_books_refusals_before_the_checks_name_the_order_refused() {
    let w = world_with(10, 0, ME_ROOMY, |_| {});
    *w.port.place_error.lock().unwrap() = Some(BrokerError::Timeout("no status".into()));
    let first = w.own(&me_buy(1, 100.0)).await.unwrap();
    assert!(matches!(first, Outcome::Unknown { .. }), "{first:?}");
    *w.port.place_error.lock().unwrap() = None;
    let out = w.own(&me_buy(1, 100.0)).await.unwrap();
    let Outcome::Skipped { order_ref, .. } = &out else {
        panic!("{out:?}")
    };
    assert_eq!(order_ref, "me-20261127-GLDM-BUY-2");
    let skips = w.store.skips("me", Mode::Paper).unwrap();
    assert_eq!(skips.last().unwrap().0, "me-20261127-GLDM-BUY-2");
    assert!(
        w.store
            .order_by_ref(Mode::Paper, "me-20261127-GLDM-BUY-2")
            .unwrap()
            .is_none()
    );
    let row = |s: &str| {
        w.store
            .order_by_ref(Mode::Paper, s)
            .unwrap()
            .unwrap()
            .status
    };
    for n in 1..=50 {
        let r = engine::own_ref(day(), "IAU", Side::Buy, n);
        w.store
            .insert_order(&store::NewOrder {
                strategy: "me".into(),
                mode: Mode::Paper,
                version: "v".into(),
                order_ref: r.clone(),
                parent_ref: None,
                session_day: day().to_string(),
                symbol: "IAU".into(),
                side: Side::Buy,
                shares: 1.0,
                order_type: "LMT".into(),
                limit_price: Some(1.0),
                stop_price: None,
                est_price: 1.0,
            })
            .unwrap();
        w.store
            .update_order(Mode::Paper, &r, "cancelled", None, "")
            .unwrap();
    }
    let before = row("me-20261127-IAU-BUY");
    assert_eq!(before, "cancelled");
    let out = w
        .own(&limit("me", "IAU", Side::Buy, 1, 100.0))
        .await
        .unwrap();
    let Outcome::Skipped { order_ref, .. } = &out else {
        panic!("{out:?}")
    };
    assert_eq!(order_ref, "me-20261127-IAU-BUY-51");
    let skips = w.store.skips("me", Mode::Paper).unwrap();
    assert_eq!(skips.last().unwrap().0, "me-20261127-IAU-BUY-51");
    assert_eq!(row("me-20261127-IAU-BUY"), before);
    assert_eq!(row("me-20261127-IAU-BUY-50"), before);
}

#[tokio::test]
async fn no_other_book_can_get_a_number() {
    let w = world_with(10, 0, ME_ROOMY, |_| {});
    let b = limit("bot1", "GLDM", Side::Buy, 1, 100.0);
    assert_eq!(
        sent_ref(&w.submit(&b).await.unwrap()),
        "bot1-20261127-GLDM-BUY"
    );
    assert_eq!(
        reason(&w.submit(&b).await.unwrap()),
        SkipReason::WorkingOrder
    );
    assert!(w.engine.submit_own(&w.key("bot1"), &b, true).await.is_err());
    assert!(w.engine.preview_own(&w.key("bot1"), &b).await.is_err());
    assert!(w.engine.submit_own(&w.key("me"), &b, true).await.is_err());
    let meow = limit("meow", "GLDM", Side::Buy, 1, 100.0);
    assert!(
        w.engine
            .submit_own(&w.key("meow"), &meow, true)
            .await
            .is_err()
    );
    assert!(w.engine.preview_own(&w.key("meow"), &meow).await.is_err());
    assert_eq!(
        sent_ref(&w.submit(&meow).await.unwrap()),
        "meow-20261127-GLDM-BUY"
    );
    assert_eq!(
        reason(&w.submit(&meow).await.unwrap()),
        SkipReason::WorkingOrder
    );
    let mut stop = me_buy(1, 90.0);
    stop.side = Side::Sell;
    stop.kind = OrderKind::Stop(90.0);
    assert!(
        w.engine
            .submit_own(&w.key("me"), &stop, true)
            .await
            .is_err()
    );
    let m = me_buy(1, 100.0);
    assert_eq!(
        sent_ref(&w.submit(&m).await.unwrap()),
        "me-20261127-GLDM-BUY"
    );
    assert_eq!(
        reason(&w.submit(&m).await.unwrap()),
        SkipReason::WorkingOrder
    );
    hold_me(&w, 2.0);
    assert!(
        w.engine
            .submit_switch_sale(&w.key("me"), &limit("me", "GLDM", Side::Sell, 1, 99.0))
            .await
            .is_err()
    );
    let placed: Vec<String> = w
        .port
        .placed
        .lock()
        .unwrap()
        .iter()
        .map(|s| s.order_ref.clone())
        .collect();
    assert_eq!(
        placed,
        [
            "bot1-20261127-GLDM-BUY",
            "meow-20261127-GLDM-BUY",
            "me-20261127-GLDM-BUY"
        ]
    );
    assert!(placed.iter().all(|r| !r.ends_with("-2")));
}

#[test]
fn only_the_tickets_handlers_reach_the_numbering() {
    fn rust_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            if p.is_dir() {
                if name != "target" && !name.starts_with('.') && name != "node_modules" {
                    rust_files(&p, out);
                }
            } else if name.ends_with(".rs") {
                out.push(p);
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = vec![];
    rust_files(&root.join("crates"), &mut files);
    let mut found = vec![];
    for f in files {
        let rel = f
            .strip_prefix(&root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if rel.starts_with("crates/engine/") {
            continue;
        }
        let text = std::fs::read_to_string(&f).unwrap();
        for (n, line) in text.lines().enumerate() {
            if line.contains("submit_own(") || line.contains("preview_own(") {
                found.push(format!("{rel}:{}", n + 1));
            }
        }
    }
    assert!(
        found
            .iter()
            .all(|f| f.starts_with("crates/web/src/lib.rs:")),
        "{found:?}"
    );
    assert_eq!(
        found.len(),
        4,
        "the ticket's Preview (two engines), its Go ahead and its Send: {found:?}"
    );
    let engine = std::fs::read_to_string(root.join("crates/engine/src/lib.rs")).unwrap();
    assert_eq!(
        engine
            .matches("self.submit_with(key, i, false, true)")
            .count(),
        1,
        "only submit_own numbers"
    );
}

#[tokio::test]
async fn an_unclear_answer_holds_the_next_order_until_my_tick() {
    let w = world_with(10, 0, ME_ROOMY, |_| {});
    let me = w.key("me");
    *w.port.place_error.lock().unwrap() = Some(BrokerError::Timeout("no status".into()));
    let out = w.own(&me_buy(1, 100.0)).await.unwrap();
    assert!(matches!(out, Outcome::Unknown { .. }), "{out:?}");
    *w.port.place_error.lock().unwrap() = None;
    let placed = w.port.placed.lock().unwrap().len();
    let p = w.engine.preview_own(&me, &me_buy(1, 100.0)).await.unwrap();
    let engine::Previewed::Passed { notices, .. } = p else {
        panic!("{p:?}")
    };
    assert!(
        notices.iter().any(|n| n.contains(
            "An earlier order of this symbol and side today has no clear answer: look at Orders"
        )),
        "{notices:?}"
    );
    assert!(w.engine.own_unclear("GLDM", Side::Buy).unwrap().is_some());
    let out = w.own(&me_buy(1, 100.0)).await.unwrap();
    assert_eq!(reason(&out), SkipReason::WorkingOrder);
    let Outcome::Skipped { detail, .. } = &out else {
        unreachable!()
    };
    assert!(detail.contains("no clear answer"), "{detail}");
    assert_eq!(w.port.placed.lock().unwrap().len(), placed);
    assert!(w.engine.own_unclear("GLDM", Side::Sell).unwrap().is_none());
    let out = w
        .engine
        .submit_own(&me, &me_buy(1, 100.0), true)
        .await
        .unwrap();
    assert_eq!(sent_ref(&out), "me-20261127-GLDM-BUY-2");
    assert_eq!(w.port.placed.lock().unwrap().len(), placed + 1);
}

#[tokio::test]
async fn a_send_anyway_counts_only_for_the_unclear_orders_its_preview_showed() {
    use engine::OwnTick;
    let w = world_with(10, 0, ME_ROOMY, |_| {});
    let me = w.key("me");
    *w.port.place_error.lock().unwrap() = Some(BrokerError::Timeout("no status".into()));
    let out = w.own(&me_buy(1, 100.0)).await.unwrap();
    assert!(matches!(out, Outcome::Unknown { .. }), "{out:?}");
    *w.port.place_error.lock().unwrap() = None;
    let first = "me-20261127-GLDM-BUY".to_string();
    assert_eq!(
        w.engine.own_unclear_refs("GLDM", Side::Buy).unwrap(),
        vec![first.clone()]
    );
    let out = w
        .engine
        .submit_own(&me, &me_buy(1, 100.0), OwnTick::Shown(vec![]))
        .await
        .unwrap();
    let Outcome::Skipped { reason, detail, .. } = &out else {
        panic!("{out:?}")
    };
    assert_eq!(*reason, SkipReason::WorkingOrder);
    assert!(detail.starts_with(engine::UNSEEN), "{detail}");
    assert!(w.port.placed.lock().unwrap().is_empty());
    *w.port.place_error.lock().unwrap() = Some(BrokerError::Timeout("no status".into()));
    let out = w
        .engine
        .submit_own(&me, &me_buy(1, 100.0), OwnTick::Shown(vec![first.clone()]))
        .await
        .unwrap();
    assert!(matches!(out, Outcome::Unknown { .. }), "{out:?}");
    *w.port.place_error.lock().unwrap() = None;
    let placed = w.port.placed.lock().unwrap().len();
    let out = w
        .engine
        .submit_own(&me, &me_buy(1, 100.0), OwnTick::Shown(vec![first.clone()]))
        .await
        .unwrap();
    let Outcome::Skipped { detail, .. } = &out else {
        panic!("{out:?}")
    };
    assert!(
        detail.starts_with(engine::UNSEEN) && detail.contains("me-20261127-GLDM-BUY-2, unknown"),
        "{detail}"
    );
    assert_eq!(w.port.placed.lock().unwrap().len(), placed);
    let both = w.engine.own_unclear_refs("GLDM", Side::Buy).unwrap();
    assert_eq!(both.len(), 2);
    let out = w
        .engine
        .submit_own(&me, &me_buy(1, 100.0), OwnTick::Shown(both))
        .await
        .unwrap();
    assert_eq!(sent_ref(&out), "me-20261127-GLDM-BUY-3");
}

#[tokio::test]
async fn two_working_buys_of_my_book_tie_up_both_amounts() {
    let w = world_with(10, 0, ME_ROOMY, |_| {});
    assert_eq!(
        sent_ref(&w.own(&me_buy(28, 100.0)).await.unwrap()),
        "me-20261127-GLDM-BUY"
    );
    let out = w.own(&me_buy(28, 100.0)).await.unwrap();
    assert_eq!(reason(&out), SkipReason::NoMoney);
    let Outcome::Skipped { detail, .. } = &out else {
        unreachable!()
    };
    assert!(detail.contains("$2800.00 in working buys"), "{detail}");
    let out = w
        .own(&limit("me", "IAU", Side::Buy, 28, 100.0))
        .await
        .unwrap();
    assert_eq!(reason(&out), SkipReason::NoMoney);
    assert_eq!(
        sent_ref(&w.own(&me_buy(21, 100.0)).await.unwrap()),
        "me-20261127-GLDM-BUY-2"
    );
    assert_eq!(w.port.placed.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn two_buys_at_the_same_moment_each_count_the_other() {
    let w = world_with(10, 0, ME_ROOMY, |_| {});
    let me = w.key("me");
    let a = me_buy(28, 100.0);
    let b = me_buy(27, 100.0);
    let (x, y) = tokio::join!(
        w.engine.submit_own(&me, &a, false),
        w.engine.submit_own(&me, &b, false)
    );
    let outs = [x.unwrap(), y.unwrap()];
    let sent = outs
        .iter()
        .filter(|o| matches!(o, Outcome::Sent { .. }))
        .count();
    assert_eq!(sent, 1, "{outs:?}");
    assert!(outs.iter().any(|o| matches!(
        o,
        Outcome::Skipped {
            reason: SkipReason::NoMoney,
            ..
        }
    )));
    assert_eq!(w.port.placed.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn my_books_day_limit_counts_every_order_of_the_day() {
    let w = world_with(10, 0, WITH_ME, |_| {});
    assert_eq!(
        sent_ref(&w.own(&me_buy(25, 100.0)).await.unwrap()),
        "me-20261127-GLDM-BUY"
    );
    let out = w.own(&me_buy(20, 100.0)).await.unwrap();
    assert_eq!(reason(&out), SkipReason::OverDayLimit);
    w.engine
        .cancel(&w.key("me"), "me-20261127-GLDM-BUY")
        .await
        .unwrap();
    w.engine.sync().await.unwrap();
    assert_eq!(
        sent_ref(&w.own(&me_buy(20, 100.0)).await.unwrap()),
        "me-20261127-GLDM-BUY-2"
    );
    let out = w.own(&me_buy(31, 100.0)).await.unwrap();
    assert_eq!(reason(&out), SkipReason::OverOrderLimit);
    let out = w.own(&me_buy(21, 100.0)).await.unwrap();
    assert_eq!(reason(&out), SkipReason::OverDayLimit);
    assert_eq!(
        sent_ref(&w.own(&me_buy(20, 100.0)).await.unwrap()),
        "me-20261127-GLDM-BUY-3"
    );
}

#[tokio::test]
async fn my_cancelled_buy_counts_what_filled_once_the_read_back_has_run() {
    let w = world_with(10, 0, WITH_ME, |_| {});
    let me = w.key("me");
    let r = "me-20261127-GLDM-BUY";
    assert_eq!(sent_ref(&w.own(&me_buy(25, 100.0)).await.unwrap()), r);
    let id = w.store.order_by_ref(Mode::Paper, r).unwrap().unwrap();
    w.port.execs.lock().unwrap().push(BrokerExecution {
        exec_id: "me.01".into(),
        order_id: id.broker_order_id.unwrap() as i32,
        order_ref: r.into(),
        symbol: "GLDM".into(),
        side: Side::Buy,
        shares: 5.0,
        price: 100.0,
        commission: Some(1.0),
        time: "20261127 10:00:01".into(),
    });
    *w.port.positions.lock().unwrap() = vec![pos("GLDM", 5.0)];
    w.engine.sync().await.unwrap();
    assert_eq!(w.engine.filled_shares(r).unwrap(), 5.0);
    assert_eq!(
        w.engine.cancel_own(&me, r).await.unwrap(),
        CancelDone::Answer {
            word: "cancelled".into()
        }
    );
    let out = w.own(&me_buy(20, 100.0)).await.unwrap();
    assert_eq!(reason(&out), SkipReason::OverDayLimit);
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    w.engine.sync().await.unwrap();
    assert_eq!(
        sent_ref(&w.own(&me_buy(20, 100.0)).await.unwrap()),
        "me-20261127-GLDM-BUY-2"
    );
    let out = w.own(&me_buy(16, 100.0)).await.unwrap();
    assert_eq!(reason(&out), SkipReason::OverDayLimit);
    let Outcome::Skipped { detail, .. } = &out else {
        unreachable!()
    };
    assert!(detail.contains("$2500.00 already today"), "{detail}");
    assert_eq!(
        sent_ref(&w.own(&me_buy(15, 100.0)).await.unwrap()),
        "me-20261127-GLDM-BUY-3"
    );
}

#[tokio::test]
async fn my_cancelled_buy_keeps_its_room_while_a_fill_waits_for_its_commission() {
    let w = world_with(10, 0, WITH_ME, |_| {});
    let me = w.key("me");
    let r = "me-20261127-GLDM-BUY";
    assert_eq!(sent_ref(&w.own(&me_buy(25, 100.0)).await.unwrap()), r);
    let id = w.store.order_by_ref(Mode::Paper, r).unwrap().unwrap();
    assert_eq!(
        w.engine.cancel_own(&me, r).await.unwrap(),
        CancelDone::Answer {
            word: "cancelled".into()
        }
    );
    let exec = |commission| BrokerExecution {
        exec_id: "me.01".into(),
        order_id: id.broker_order_id.unwrap() as i32,
        order_ref: r.into(),
        symbol: "GLDM".into(),
        side: Side::Buy,
        shares: 5.0,
        price: 100.0,
        commission,
        time: "20261127 10:00:01".into(),
    };
    w.port.execs.lock().unwrap().push(exec(None));
    *w.port.positions.lock().unwrap() = vec![pos("GLDM", 5.0)];
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    w.engine.sync().await.unwrap();
    assert_eq!(
        w.store
            .order_by_ref(Mode::Paper, r)
            .unwrap()
            .unwrap()
            .status,
        "cancelled"
    );
    assert_eq!(w.engine.filled_shares(r).unwrap(), 0.0);
    let out = w.own(&me_buy(20, 100.0)).await.unwrap();
    assert_eq!(reason(&out), SkipReason::OverDayLimit);
    *w.port.execs.lock().unwrap() = vec![exec(Some(1.0))];
    w.engine.sync().await.unwrap();
    assert_eq!(w.engine.filled_shares(r).unwrap(), 5.0);
    assert_eq!(
        sent_ref(&w.own(&me_buy(20, 100.0)).await.unwrap()),
        "me-20261127-GLDM-BUY-2"
    );
    let out = w.own(&me_buy(16, 100.0)).await.unwrap();
    assert_eq!(reason(&out), SkipReason::OverDayLimit);
}

#[tokio::test]
async fn a_cancel_marked_before_its_answer_is_written_keeps_the_room_until_a_read_back() {
    let w = world_with(10, 0, WITH_ME, |_| {});
    let r = "me-20261127-GLDM-BUY";
    assert_eq!(sent_ref(&w.own(&me_buy(25, 100.0)).await.unwrap()), r);
    w.engine.sync().await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    w.store
        .insert_note(
            "me",
            Mode::Paper,
            engine::own::ASKED,
            r,
            r#"{"what":"cancel"}"#,
        )
        .unwrap();
    w.engine.cancel(&w.key("me"), r).await.unwrap();
    assert_eq!(
        w.store
            .order_by_ref(Mode::Paper, r)
            .unwrap()
            .unwrap()
            .status,
        "cancelled"
    );
    let out = w.own(&me_buy(20, 100.0)).await.unwrap();
    assert_eq!(reason(&out), SkipReason::OverDayLimit);
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    w.engine.sync().await.unwrap();
    assert_eq!(
        sent_ref(&w.own(&me_buy(20, 100.0)).await.unwrap()),
        "me-20261127-GLDM-BUY-2"
    );
}

#[tokio::test]
async fn no_cancelled_buy_gives_room_back_before_a_read_back_has_read_the_fills() {
    let w = world_with(10, 0, WITH_ME, |_| {});
    let r = "me-20261127-GLDM-BUY";
    assert_eq!(sent_ref(&w.own(&me_buy(25, 100.0)).await.unwrap()), r);
    w.engine.cancel(&w.key("me"), r).await.unwrap();
    let out = w.own(&me_buy(20, 100.0)).await.unwrap();
    assert_eq!(reason(&out), SkipReason::OverDayLimit);
    w.engine.sync().await.unwrap();
    assert_eq!(
        sent_ref(&w.own(&me_buy(20, 100.0)).await.unwrap()),
        "me-20261127-GLDM-BUY-2"
    );
}

#[tokio::test]
async fn a_bots_cancelled_buy_still_counts_toward_its_day() {
    let w = world();
    assert!(matches!(
        w.submit(&buy(25)).await.unwrap(),
        Outcome::Sent { .. }
    ));
    w.engine.cancel(&w.key("bot1"), R).await.unwrap();
    assert_eq!(w.row().status, "cancelled");
    let out = w
        .submit(&limit("bot1", "XLC", Side::Buy, 20, 100.0))
        .await
        .unwrap();
    assert_eq!(reason(&out), SkipReason::OverDayLimit);
}

#[tokio::test]
async fn two_working_sells_of_my_book_never_sell_more_than_it_holds() {
    let w = world_with(10, 0, ME_ROOMY, |_| {});
    hold_me(&w, 5.0);
    let sell = |n| limit("me", "GLDM", Side::Sell, n, 101.0);
    assert_eq!(
        sent_ref(&w.own(&sell(3)).await.unwrap()),
        "me-20261127-GLDM-SELL"
    );
    let out = w.own(&sell(3)).await.unwrap();
    assert_eq!(reason(&out), SkipReason::NoShares);
    let p = w.engine.preview_own(&w.key("me"), &sell(3)).await.unwrap();
    assert!(
        matches!(
            p,
            engine::Previewed::Refused {
                reason: SkipReason::NoShares,
                ..
            }
        ),
        "{p:?}"
    );
    assert_eq!(
        sent_ref(&w.own(&sell(2)).await.unwrap()),
        "me-20261127-GLDM-SELL-2"
    );
    let out = w.own(&sell(1)).await.unwrap();
    assert_eq!(reason(&out), SkipReason::NoShares);
    assert_eq!(
        w.store
            .working_sell_shares("me", Mode::Paper, "GLDM")
            .unwrap(),
        5.0
    );
    let w = world_with(10, 0, ME_ROOMY, |_| {});
    hold_me(&w, 5.0);
    let me = w.key("me");
    let (a, b) = (sell(3), sell(4));
    let (x, y) = tokio::join!(
        w.engine.submit_own(&me, &a, false),
        w.engine.submit_own(&me, &b, false)
    );
    let outs = [x.unwrap(), y.unwrap()];
    assert_eq!(
        outs.iter()
            .filter(|o| matches!(o, Outcome::Sent { .. }))
            .count(),
        1,
        "{outs:?}"
    );
    assert!(
        w.store
            .working_sell_shares("me", Mode::Paper, "GLDM")
            .unwrap()
            <= 5.0
    );
}

#[tokio::test]
async fn a_price_change_of_my_second_order_takes_out_only_its_own() {
    let w = world_with(10, 0, ME_ROOMY, |_| {});
    let me = w.key("me");
    sent_ref(&w.own(&me_buy(25, 100.0)).await.unwrap());
    let second = sent_ref(&w.own(&me_buy(20, 100.0)).await.unwrap());
    assert_eq!(second, "me-20261127-GLDM-BUY-2");
    let c = w.engine.preview_change(&me, &second, 99.0).await.unwrap();
    assert!(
        matches!(c, engine::own::ChangeChecked::Passed { .. }),
        "{c:?}"
    );
    let c = w.engine.preview_change(&me, &second, 130.0).await.unwrap();
    assert!(
        matches!(
            c,
            engine::own::ChangeChecked::Refused {
                reason: Some(SkipReason::NoMoney),
                ..
            }
        ),
        "{c:?}"
    );
}

#[tokio::test]
async fn a_raise_and_a_new_buy_at_the_same_moment_one_passes() {
    for raise_first in [true, false] {
        let w = world_with(10, 0, ME_ROOMY, |_| {});
        let me = w.key("me");
        let r = sent_ref(&w.own(&me_buy(20, 100.0)).await.unwrap());
        let gate = Arc::new(tokio::sync::Notify::new());
        *w.port.hold_next.lock().unwrap() = Some(gate.clone());
        let raise = async { w.engine.change_price(&me, &r, 100.0, 140.0, 0.0).await };
        let buy = async { w.engine.submit_own(&me, &me_buy(25, 100.0), false).await };
        let other_waits = async {
            for _ in 0..50 {
                tokio::task::yield_now().await;
            }
            let placed = w.port.placed.lock().unwrap().len();
            let modified = w.port.modified.lock().unwrap().len();
            gate.notify_one();
            (placed, modified)
        };
        let (done, out, seen) = if raise_first {
            let (d, o, s) = tokio::join!(raise, buy, other_waits);
            (d, o, s)
        } else {
            let (o, d, s) = tokio::join!(buy, raise, other_waits);
            (d, o, s)
        };
        let (done, out) = (done.unwrap(), out.unwrap());
        assert_eq!(seen, (1, 0), "raise first: {raise_first}");
        let raised = matches!(&done, ChangeDone::Answer { status, .. } if status == "working");
        let bought = matches!(out, Outcome::Sent { .. });
        assert!(raised ^ bought, "{done:?} {out:?}");
        if raise_first {
            assert!(raised, "{done:?}");
            assert_eq!(reason(&out), SkipReason::NoMoney);
        } else {
            assert!(bought, "{out:?}");
            assert!(
                matches!(
                    done,
                    ChangeDone::Refused {
                        reason: Some(SkipReason::NoMoney),
                        ..
                    }
                ),
                "{done:?}"
            );
        }
        assert!(w.store.working_buy_value("me", Mode::Paper).unwrap() <= 5000.0);
    }
}

#[tokio::test]
async fn a_cancel_never_waits_on_my_books_send_lock() {
    let w = world_with(10, 0, ME_ROOMY, |_| {});
    let me = w.key("me");
    let a = sent_ref(&w.own(&me_buy(5, 100.0)).await.unwrap());
    let b = sent_ref(&w.own(&me_buy(5, 100.0)).await.unwrap());
    let gate = Arc::new(tokio::sync::Notify::new());
    *w.port.hold_next.lock().unwrap() = Some(gate.clone());
    let send = async { w.engine.submit_own(&me, &me_buy(1, 100.0), false).await };
    let change = async { w.engine.change_price(&me, &a, 100.0, 99.0, 0.0).await };
    let cancels = async {
        tokio::task::yield_now().await;
        let mut said = vec![];
        for r in [&a, &b] {
            let c = tokio::time::timeout(
                std::time::Duration::from_secs(5),
                w.engine.cancel_own(&me, r),
            )
            .await
            .expect("a cancel never waits")
            .unwrap();
            said.push(c);
        }
        let waiting = w.port.placed.lock().unwrap().len();
        gate.notify_one();
        (said, waiting)
    };
    let (sent, changed, (said, waiting)) = tokio::join!(send, change, cancels);
    assert_eq!(waiting, 2, "the Send was still waiting on IBKR");
    for c in &said {
        assert!(
            matches!(c, CancelDone::Answer { word } if word == "cancelled"),
            "{said:?}"
        );
    }
    assert_eq!(sent_ref(&sent.unwrap()), "me-20261127-GLDM-BUY-3");
    assert!(
        matches!(changed.unwrap(), ChangeDone::Refused { reason: None, .. }),
        "the change of a cancelled order is refused"
    );
    assert!(w.port.modified.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_fill_of_my_second_order_is_never_booked_to_the_first() {
    let w = world_with(10, 0, ME_ROOMY, |_| {});
    let first = sent_ref(&w.own(&me_buy(2, 100.0)).await.unwrap());
    let Outcome::Sent {
        order_ref: second,
        broker_order_id,
        ..
    } = w.own(&me_buy(3, 100.0)).await.unwrap()
    else {
        panic!()
    };
    assert_eq!(second, "me-20261127-GLDM-BUY-2");
    w.port
        .open
        .lock()
        .unwrap()
        .retain(|o| o.order_ref != second);
    w.port.execs.lock().unwrap().push(BrokerExecution {
        exec_id: "0002.01".into(),
        order_id: broker_order_id,
        order_ref: second.clone(),
        symbol: "GLDM".into(),
        side: Side::Buy,
        shares: 3.0,
        price: 99.5,
        commission: Some(1.0),
        time: "20261127 10:00:01".into(),
    });
    w.port.positions.lock().unwrap().push(pos("GLDM", 3.0));
    assert_eq!(w.engine.sync().await.unwrap().0, 1);
    let row = |r: &str| w.store.order_by_ref(Mode::Paper, r).unwrap().unwrap();
    assert_eq!(row(&second).status, "filled");
    assert_eq!(w.store.fills(Mode::Paper, &second).unwrap().len(), 1);
    assert_eq!(row(&first).status, "working");
    assert!(w.store.fills(Mode::Paper, &first).unwrap().is_empty());
    assert_eq!(w.store.position("me", Mode::Paper, "GLDM").unwrap(), 3.0);
}

const ME_TIGHT: &str = r#"
mode: paper
claude_money: own_book
autonomy:
  me: {paper: auto, live: alerts}
paper_money: {me: 5000}
limits:
  me: {per_order: 1000, per_day: 1000}
"#;

fn my_moo(shares: u32, price: f64) -> Intent {
    Intent {
        kind: OrderKind::MarketOnOpen,
        ..limit("me", "GLDM", Side::Buy, shares, price)
    }
}

fn me_counted(w: &World, r: &str, limit_day: &str) {
    w.store
        .insert_order_in(
            &store::NewOrder {
                strategy: "me".into(),
                mode: Mode::Paper,
                version: "v".into(),
                order_ref: r.into(),
                parent_ref: None,
                session_day: "2026-12-08".into(),
                symbol: "SOFI".into(),
                side: Side::Buy,
                shares: 6.0,
                order_type: "LMT".into(),
                limit_price: Some(100.0),
                stop_price: None,
                est_price: 100.0,
            },
            "regular",
            limit_day,
        )
        .unwrap();
}

#[tokio::test]
async fn my_books_day_for_money_turns_at_eight_pm_and_holds_a_night_whole() {
    let mon = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
    let tue = NaiveDate::from_ymd_opt(2026, 12, 8).unwrap();
    let over = |p: &engine::Previewed| {
        matches!(
            p,
            engine::Previewed::Refused {
                reason: SkipReason::OverDayLimit,
                ..
            }
        )
    };
    let w = world_on(mon, 21, 0, ME_TIGHT, |_| {});
    let me = w.key("me");
    let r = sent_ref(
        &w.engine
            .submit_own(&me, &my_moo(6, 100.0), false)
            .await
            .unwrap(),
    );
    assert_eq!(
        w.store.order_session(Mode::Paper, &r).unwrap(),
        Some(("regular".into(), "2026-12-08".into()))
    );
    assert!(over(
        &w.engine.preview_own(&me, &my_moo(5, 100.0)).await.unwrap()
    ));
    let w = world_on(tue, 1, 0, ME_TIGHT, |_| {});
    me_counted(&w, "me-20261208-SOFI-BUY", "2026-12-08");
    let me = w.key("me");
    assert!(over(
        &w.engine.preview_own(&me, &my_moo(5, 100.0)).await.unwrap()
    ));
    assert!(!over(
        &w.engine.preview_own(&me, &my_moo(4, 100.0)).await.unwrap()
    ));
    for (h, m, refused) in [(19, 59, true), (20, 0, false)] {
        let w = world_on(mon, h, m, ME_TIGHT, |_| {});
        me_counted(&w, "me-20261208-SOFI-BUY", "2026-12-07");
        let me = w.key("me");
        let p = w.engine.preview_own(&me, &my_moo(5, 100.0)).await.unwrap();
        assert_eq!(over(&p), refused, "{h}:{m} {p:?}");
    }
}

#[tokio::test]
async fn my_order_keeps_the_day_its_money_was_checked_against_when_the_clock_crosses_eight_pm() {
    let mon = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
    let before = calendar::ny_time(mon, 19, 59) + chrono::Duration::seconds(30);
    let after = calendar::ny_time(mon, 20, 0) + chrono::Duration::seconds(30);
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    let crossed = Arc::new(AtomicBool::new(false));
    let c2 = crossed.clone();
    let clock: engine::Clock = Arc::new(move || if c2.load(SeqCst) { after } else { before });
    let w = world_clocked(ME_TIGHT, |_| {}, clock);
    me_counted(&w, "me-20261208-SOFI-BUY", "2026-12-08");
    let me = w.key("me");
    *w.port.after_preview.lock().unwrap() = Some(crossed.clone());
    let out = w
        .engine
        .submit_own(&me, &my_moo(6, 100.0), false)
        .await
        .unwrap();
    let r = sent_ref(&out);
    assert_eq!(
        w.store.order_session(Mode::Paper, &r).unwrap(),
        Some(("regular".into(), "2026-12-07".into()))
    );
    assert!(crossed.load(SeqCst), "the clock did cross 8 pm");
}

fn ext(shares: u32, price: f64) -> Intent {
    Intent {
        kind: OrderKind::ExtendedLimit(price),
        ..limit("me", "SOFI", Side::Buy, shares, price)
    }
}

fn quote_at(w: &World, at: chrono::DateTime<Utc>, last: f64, bid: f64, ask: f64) {
    *w.port.quote.lock().unwrap() = Some(broker::Quote {
        last: Some(last),
        bid: Some(bid),
        ask: Some(ask),
        close: None,
        last_time: Some(at.timestamp()),
        data_type: None,
        notices: vec![],
    });
}

fn refused_with(p: &engine::Previewed, reason: SkipReason, words: &str) -> bool {
    matches!(p, engine::Previewed::Refused { reason: r, detail } if *r == reason && detail.contains(words))
}

#[tokio::test]
async fn my_extended_order_goes_outside_rth_only_in_pre_and_after_hours_with_notes_on_its_price() {
    let mon = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
    let w = world_on(mon, 7, 0, ME_TIGHT, |_| {});
    let now = calendar::ny_time(mon, 7, 0);
    quote_at(&w, now - chrono::Duration::seconds(30), 5.00, 4.90, 5.10);
    let me = w.key("me");
    let p = w.engine.preview_own(&me, &ext(10, 5.05)).await.unwrap();
    let engine::Previewed::Passed { notices, .. } = &p else {
        panic!("{p:?}")
    };
    assert!(
        notices.iter().any(|n| n.contains("Wide spread")),
        "{notices:?}"
    );
    assert!(
        notices.iter().any(|n| n.contains("extended session")),
        "{notices:?}"
    );
    let r = sent_ref(
        &w.engine
            .submit_own(&me, &ext(10, 5.05), false)
            .await
            .unwrap(),
    );
    assert_eq!(
        w.port.placed.lock().unwrap().last().unwrap().kind,
        OrderKind::ExtendedLimit(5.05)
    );
    assert_eq!(
        w.store.order_session(Mode::Paper, &r).unwrap(),
        Some(("extended".into(), "2026-12-07".into()))
    );
    let c = w.engine.preview_change(&me, &r, 5.02).await.unwrap();
    assert!(
        format!("{c:?}").contains("cancel it and enter a new one"),
        "{c:?}"
    );
    let noted = |p: &engine::Previewed, words: &str| {
        let engine::Previewed::Passed { notices, .. } = p else {
            panic!("{p:?}")
        };
        assert!(notices.iter().any(|n| n.contains(words)), "{notices:?}");
    };
    let p = w.engine.preview_own(&me, &ext(10, 5.60)).await.unwrap();
    noted(&p, "5.60 is 12% above the newest price, 5.00");
    quote_at(&w, now - chrono::Duration::seconds(61), 5.00, 4.99, 5.01);
    let p = w.engine.preview_own(&me, &ext(10, 5.00)).await.unwrap();
    noted(&p, "is 1 min 1 s old");
    *w.port.quote.lock().unwrap() = None;
    let p = w.engine.preview_own(&me, &ext(10, 5.00)).await.unwrap();
    noted(&p, "did not come");
    for (h, m) in [(10, 0), (21, 0)] {
        let w = world_on(mon, h, m, ME_TIGHT, |_| {});
        quote_at(&w, calendar::ny_time(mon, h, m), 5.00, 4.99, 5.01);
        let p = w
            .engine
            .preview_own(&w.key("me"), &ext(10, 5.00))
            .await
            .unwrap();
        assert!(
            refused_with(&p, SkipReason::MarketClosed, "goes only during it"),
            "{h}:{m} {p:?}"
        );
    }
    let w = world_on(mon, 7, 0, SYSTEM, |_| {});
    quote_at(&w, now, 5.00, 4.99, 5.01);
    let o = w
        .submit(&Intent {
            kind: OrderKind::ExtendedLimit(5.0),
            ..limit("bot1", "SOFI", Side::Buy, 10, 5.0)
        })
        .await
        .unwrap();
    assert_eq!(reason(&o), SkipReason::MarketClosed);
    assert!(w.port.placed.lock().unwrap().is_empty());
}

fn moving_clock(at: chrono::DateTime<Utc>) -> (engine::Clock, Arc<Mutex<chrono::DateTime<Utc>>>) {
    let now = Arc::new(Mutex::new(at));
    let n2 = now.clone();
    (Arc::new(move || *n2.lock().unwrap()), now)
}

async fn extended_filled_unread(
    h: u32,
    later: chrono::DateTime<Utc>,
) -> (World, String, Arc<Mutex<chrono::DateTime<Utc>>>) {
    let mon = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
    let sent = calendar::ny_time(mon, h, 0);
    let (clock, now) = moving_clock(sent);
    let mut w = world_clocked(ME_TIGHT, |_| {}, clock);
    w.engine.gone_after = chrono::Duration::zero();
    quote_at(&w, sent - chrono::Duration::seconds(30), 5.00, 4.99, 5.01);
    let r = sent_ref(
        &w.engine
            .submit_own(&w.key("me"), &ext(10, 5.05), false)
            .await
            .unwrap(),
    );
    w.port.open.lock().unwrap().clear();
    let mut done = finished(&r, "Filled");
    done.symbol = "SOFI".into();
    w.port.completed.lock().unwrap().push(done);
    *w.port.positions.lock().unwrap() = vec![pos("SOFI", 10.0)];
    *now.lock().unwrap() = later;
    w.engine.sync().await.unwrap();
    (w, r, now)
}

#[tokio::test]
async fn an_after_hours_fill_not_read_that_evening_is_listed_and_books_at_its_real_time() {
    let tue = NaiveDate::from_ymd_opt(2026, 12, 8).unwrap();
    let (w, r, _) = extended_filled_unread(19, calendar::ny_time(tue, 8, 0)).await;
    let row = w.store.order_by_ref(Mode::Paper, &r).unwrap().unwrap();
    assert_eq!(row.session_day, "2026-12-08");
    assert_eq!(row.sent_day, "2026-12-07");
    assert_eq!(row.status, "filled");
    assert!(
        w.store
            .manual_fill_candidates(Mode::Paper)
            .unwrap()
            .iter()
            .any(|o| o.order_ref == r)
    );
    let m = w
        .engine
        .book_manual_fill(
            &r,
            10.0,
            5.00,
            1.0,
            "2026-12-08T00:30:00Z",
            false,
            None,
            "test",
        )
        .await
        .unwrap();
    assert_eq!(m.outcome, store::FillOutcome::Booked);
}

#[tokio::test]
async fn a_pre_market_extended_fill_waits_on_its_own_day_as_before() {
    let mon = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
    let (w, r, _) = extended_filled_unread(7, calendar::ny_time(mon, 10, 0)).await;
    let row = w.store.order_by_ref(Mode::Paper, &r).unwrap().unwrap();
    assert_eq!(row.sent_day, row.session_day);
    assert_eq!(row.status, "working");
}

#[tokio::test]
async fn an_extended_order_whose_session_ends_during_the_awaits_is_refused_and_its_ref_spent() {
    let mon = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
    let before = calendar::ny_time(mon, 19, 59) + chrono::Duration::seconds(30);
    let after = calendar::ny_time(mon, 20, 0) + chrono::Duration::seconds(30);
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    let crossed = Arc::new(AtomicBool::new(false));
    let c2 = crossed.clone();
    let clock: engine::Clock = Arc::new(move || if c2.load(SeqCst) { after } else { before });
    let w = world_clocked(ME_TIGHT, |_| {}, clock);
    quote_at(&w, before - chrono::Duration::seconds(10), 5.00, 4.99, 5.01);
    *w.port.after_preview.lock().unwrap() = Some(crossed.clone());
    let out = w
        .engine
        .submit_own(&w.key("me"), &ext(10, 5.00), false)
        .await
        .unwrap();
    let engine::Outcome::Skipped {
        order_ref,
        reason,
        detail,
        passing,
    } = out
    else {
        panic!("{out:?}")
    };
    assert_eq!(reason, SkipReason::MarketClosed);
    assert!(detail.contains("not sent"), "{detail}");
    assert!(!passing);
    assert!(crossed.load(SeqCst), "the clock did cross 8 pm");
    assert!(w.port.placed.lock().unwrap().is_empty());
    let row = w
        .store
        .order_by_ref(Mode::Paper, &order_ref)
        .unwrap()
        .unwrap();
    assert_eq!(row.status, "rejected");
    assert_eq!(row.sent_day, "2026-12-07");
}

fn quote_only(w: &World, bid: Option<f64>, ask: Option<f64>, data: &str) {
    *w.port.quote.lock().unwrap() = Some(broker::Quote {
        last: None,
        bid,
        ask,
        close: None,
        last_time: None,
        data_type: Some(data.into()),
        notices: vec![],
    });
}

#[tokio::test]
async fn a_live_bid_and_ask_stand_for_a_missing_last_trade() {
    let mon = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
    let w = world_on(mon, 7, 0, ME_TIGHT, |_| {});
    let me = w.key("me");
    let noted = |p: &engine::Previewed, words: &str| {
        let engine::Previewed::Passed { notices, .. } = p else {
            panic!("{p:?}")
        };
        assert!(notices.iter().any(|n| n.contains(words)), "{notices:?}");
    };
    quote_only(&w, Some(4.90), Some(5.10), "live");
    let p = w.engine.preview_own(&me, &ext(10, 5.45)).await.unwrap();
    assert!(matches!(p, engine::Previewed::Passed { .. }), "{p:?}");
    let p = w.engine.preview_own(&me, &ext(10, 5.60)).await.unwrap();
    noted(&p, "5.60 is 12% above the newest price, 5.00");
    for (ask, data) in [(Some(5.10), "delayed (15 to 20 minutes)"), (None, "live")] {
        quote_only(&w, Some(4.90), ask, data);
        let p = w.engine.preview_own(&me, &ext(10, 5.00)).await.unwrap();
        noted(&p, "has no price to compare this limit with");
    }
    let now = calendar::ny_time(mon, 7, 0);
    *w.port.quote.lock().unwrap() = Some(broker::Quote {
        last: Some(5.00),
        bid: Some(3.00),
        ask: Some(3.10),
        close: None,
        last_time: Some((now - chrono::Duration::seconds(10)).timestamp()),
        data_type: Some("live".into()),
        notices: vec![],
    });
    let p = w.engine.preview_own(&me, &ext(10, 5.45)).await.unwrap();
    assert!(matches!(p, engine::Previewed::Passed { .. }), "{p:?}");
}
