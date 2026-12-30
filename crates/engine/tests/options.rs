use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};

use alerts::FakeMessenger;
use broker::{
    BrokerContract, BrokerError, BrokerExecution, BrokerPosition, BrokerResult, Change,
    ExecutionWithContract, OpenOrder, OptionInfo, OptionOrderSpec, OrderKind, OrderSpec, Placed,
    PositionWithContract, Preview, Quote,
};
use chrono::NaiveDate;
use engine::options::{
    FIRST_LINES, Need, OPTION_PER_DAY, OptionGo, OptionIntent, OptionPreviewed, option_ref,
    option_row_ok, quote_words,
};
use engine::{Engine, Intent, OrderPort, Outcome, calendar, seal};
use station_core::{Mode, Settings, Side, SkipReason};
use store::{OptionSettings, Store};

const CON: i32 = 756733123;

#[derive(Default)]
struct Port {
    store: Mutex<Option<Arc<Store>>>,
    positions: Mutex<Vec<PositionWithContract>>,
    execs: Mutex<Vec<ExecutionWithContract>>,
    open: Mutex<Vec<OpenOrder>>,
    completed: Mutex<Vec<OpenOrder>>,
    infos: Mutex<Option<Vec<OptionInfo>>>,
    commission: Mutex<Option<Option<f64>>>,
    previews: AtomicUsize,
    placed: Mutex<Vec<OptionOrderSpec>>,
    stock_placed: Mutex<Vec<OrderSpec>>,
    place_error: Mutex<Option<BrokerError>>,
    row_first: Mutex<Vec<bool>>,
    active: AtomicUsize,
    most_active: AtomicUsize,
    slow: AtomicBool,
    quote: Mutex<Option<Quote>>,
    cancels: Mutex<Vec<i32>>,
    modifies: AtomicUsize,
    next: AtomicUsize,
    place_status: Mutex<Option<String>>,
    margin: Mutex<Option<f64>>,
    no_margin: AtomicBool,
    after_preview: Mutex<Option<Vec<PositionWithContract>>>,
    positions_fail: AtomicBool,
    preview_wait: AtomicBool,
    plain_all: AtomicBool,
    positions_reads: AtomicUsize,
    positions_then: Mutex<Option<Vec<PositionWithContract>>>,
    open_flip: AtomicBool,
    open_reads: AtomicUsize,
}

impl Port {
    fn enter(&self) {
        let n = self.active.fetch_add(1, SeqCst) + 1;
        self.most_active.fetch_max(n, SeqCst);
    }
    fn leave(&self) {
        self.active.fetch_sub(1, SeqCst);
    }
    async fn pause(&self) {
        if self.slow.load(SeqCst) {
            tokio::time::sleep(std::time::Duration::from_millis(40)).await;
        }
    }
    fn hold(&self, contracts: f64) {
        self.positions.lock().unwrap().push(PositionWithContract {
            position: BrokerPosition {
                symbol: "SPY".into(),
                shares: contracts,
                average_cost: 300.0,
                sec_type: "OPT".into(),
                currency: "USD".into(),
            },
            contract: spy_contract(),
        });
    }
}

fn spy_contract() -> BrokerContract {
    BrokerContract {
        con_id: CON,
        sec_type: "OPT".into(),
        symbol: "SPY".into(),
        currency: "USD".into(),
        expiry: "20261218".into(),
        strike: 600.0,
        right: "C".into(),
        multiplier: "100".into(),
        local_symbol: "SPY   261218C00600000".into(),
        trading_class: "SPY".into(),
    }
}

fn exec(
    r: &str,
    id: &str,
    side: Side,
    n: f64,
    price: f64,
    commission: Option<f64>,
) -> ExecutionWithContract {
    ExecutionWithContract {
        execution: BrokerExecution {
            exec_id: id.into(),
            order_id: 7,
            order_ref: r.into(),
            symbol: "SPY".into(),
            side,
            shares: n,
            price,
            commission,
            time: "2026-12-02T15:00:00Z".into(),
        },
        contract: spy_contract(),
        exercise: String::new(),
    }
}

impl OrderPort for Port {
    async fn account(&self) -> BrokerResult<String> {
        Ok("DU0000001".into())
    }
    async fn preview_order(&self, _spec: &OrderSpec) -> BrokerResult<Preview> {
        self.enter();
        self.pause().await;
        Ok(preview(Some(1.0)))
    }
    async fn place_order(&self, spec: &OrderSpec) -> BrokerResult<Placed> {
        self.pause().await;
        self.stock_placed.lock().unwrap().push(spec.clone());
        self.leave();
        Ok(Placed {
            order_id: 500 + self.next.fetch_add(1, SeqCst) as i32,
            stop_order_id: None,
            status: "working".into(),
            detail: "Submitted".into(),
        })
    }
    async fn cancel_order(&self, order_id: i32) -> BrokerResult<String> {
        self.cancels.lock().unwrap().push(order_id);
        Ok("cancelled".into())
    }
    async fn modify_order(&self, _change: &Change) -> BrokerResult<Placed> {
        self.modifies.fetch_add(1, SeqCst);
        Err(BrokerError::Broker("no change of price here".into()))
    }
    async fn open_orders(&self) -> BrokerResult<Vec<OpenOrder>> {
        let mut v = self.open.lock().unwrap().clone();
        if self.open_flip.load(SeqCst) && self.open_reads.fetch_add(1, SeqCst) % 2 == 1 {
            v.push(OpenOrder {
                order_id: 4242,
                parent_id: 0,
                order_ref: "outside".into(),
                symbol: "SPY".into(),
                side: "BUY".into(),
                shares: 1.0,
                order_type: "LMT".into(),
                status: "Submitted".into(),
                aux_price: None,
            });
        }
        Ok(v)
    }
    async fn completed_orders(&self) -> BrokerResult<Vec<OpenOrder>> {
        Ok(self.completed.lock().unwrap().clone())
    }
    async fn executions(&self) -> BrokerResult<Vec<BrokerExecution>> {
        Ok(self
            .execs
            .lock()
            .unwrap()
            .iter()
            .filter(|x| x.contract.sec_type == "STK" || self.plain_all.load(SeqCst))
            .map(|x| x.execution.clone())
            .collect())
    }
    async fn positions(&self) -> BrokerResult<Vec<BrokerPosition>> {
        Ok(self
            .positions
            .lock()
            .unwrap()
            .iter()
            .map(|p| p.position.clone())
            .collect())
    }
    async fn daily_bars(&self, _s: &str, _d: u32) -> BrokerResult<Vec<station_core::Bar>> {
        Ok(vec![])
    }
    async fn adjusted_daily_bars(
        &self,
        _s: &str,
        _span: broker::BarSpan,
    ) -> BrokerResult<Vec<station_core::Bar>> {
        Ok(vec![])
    }
    async fn executions_full(&self) -> BrokerResult<Vec<ExecutionWithContract>> {
        Ok(self.execs.lock().unwrap().clone())
    }
    async fn positions_full(&self) -> BrokerResult<Vec<PositionWithContract>> {
        if self.positions_fail.load(SeqCst) {
            return Err(BrokerError::Timeout("positions".into()));
        }
        self.positions_reads.fetch_add(1, SeqCst);
        let now = self.positions.lock().unwrap().clone();
        if let Some(then) = self.positions_then.lock().unwrap().take() {
            *self.positions.lock().unwrap() = then;
        }
        Ok(now)
    }
    async fn option_details(
        &self,
        _u: &str,
        _e: &str,
        _s: f64,
        _r: &str,
    ) -> BrokerResult<Vec<OptionInfo>> {
        Ok(self.infos.lock().unwrap().clone().unwrap_or_else(|| {
            vec![OptionInfo {
                contract: spy_contract(),
                min_tick: 0.01,
            }]
        }))
    }
    async fn option_quote(&self, _con_id: i32) -> BrokerResult<Quote> {
        Ok(self.quote.lock().unwrap().clone().unwrap_or(Quote {
            last: None,
            bid: Some(3.0),
            ask: Some(3.2),
            close: None,
            last_time: None,
            data_type: None,
            notices: vec![],
        }))
    }
    async fn preview_option_order(&self, _spec: &OptionOrderSpec) -> BrokerResult<Preview> {
        self.previews.fetch_add(1, SeqCst);
        while self.preview_wait.load(SeqCst) {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        let c = self.commission.lock().unwrap().unwrap_or(Some(1.30));
        if let Some(p) = self.after_preview.lock().unwrap().take() {
            *self.positions.lock().unwrap() = p;
        }
        Ok(Preview {
            initial_margin_change: if self.no_margin.load(SeqCst) {
                None
            } else {
                Some(self.margin.lock().unwrap().unwrap_or(0.0))
            },
            ..preview(c)
        })
    }
    async fn place_option_order(&self, spec: &OptionOrderSpec) -> BrokerResult<Placed> {
        self.enter();
        let seen = self
            .store
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|s| {
                s.option_order_by_ref(Mode::Paper, &spec.order_ref)
                    .ok()
                    .flatten()
            })
            .is_some_and(|o| o.status == "sending");
        self.row_first.lock().unwrap().push(seen);
        self.pause().await;
        self.leave();
        if let Some(e) = self.place_error.lock().unwrap().clone() {
            return Err(e);
        }
        self.placed.lock().unwrap().push(spec.clone());
        let id = 900 + self.next.fetch_add(1, SeqCst) as i32;
        self.open.lock().unwrap().push(OpenOrder {
            order_id: id,
            parent_id: 0,
            order_ref: spec.order_ref.clone(),
            symbol: "SPY".into(),
            side: spec.side.as_str().into(),
            shares: spec.contracts as f64,
            order_type: "LMT".into(),
            status: "Submitted".into(),
            aux_price: None,
        });
        let status = self
            .place_status
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| "working".into());
        Ok(Placed {
            order_id: id,
            stop_order_id: None,
            status,
            detail: "Submitted".into(),
        })
    }
    async fn cancel_option_order(&self, order_id: i32) -> BrokerResult<String> {
        self.cancels.lock().unwrap().push(order_id);
        Ok("cancel sent".into())
    }
}

fn preview(commission: Option<f64>) -> Preview {
    Preview {
        status: "PreSubmitted".into(),
        commission,
        initial_margin_change: None,
        warning: String::new(),
        reject_reason: String::new(),
        notices: vec![],
    }
}

const SYSTEM: &str = r#"
mode: paper
claude_money: own_book
autonomy:
  bot1: {paper: auto, live: alerts}
  me: {paper: auto, live: auto}
paper_money: {bot1: 5000, me: 10000}
limits:
  bot1: {per_order: 3000, per_day: 4000}
  me: {per_order: 20000, per_day: 40000}
"#;

struct World {
    dir: tempfile::TempDir,
    db: std::path::PathBuf,
    engine: Engine<Arc<Port>, Arc<FakeMessenger>>,
    port: Arc<Port>,
    store: Arc<Store>,
    key: engine::BookKey,
    msgs: Arc<FakeMessenger>,
}

fn day() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, 2).unwrap()
}

fn world_on(d: NaiveDate, h: u32, m: u32) -> World {
    world_at(calendar::ny_time(d, h, m))
}

fn world_at(at: chrono::DateTime<chrono::Utc>) -> World {
    world_with(at, SYSTEM)
}

fn world_with(at: chrono::DateTime<chrono::Utc>, system: &str) -> World {
    let dir = tempfile::tempdir().unwrap();
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    std::fs::create_dir_all(dir.path().join("config")).unwrap();
    std::fs::write(dir.path().join("config/system.yaml"), system).unwrap();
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
    let db = dir.path().join("data/station.db");
    let store = Arc::new(Store::open(&db).unwrap());
    store
        .seed_books(
            Mode::Paper,
            &std::collections::BTreeMap::from([
                ("me".to_string(), 10000.0),
                ("bot1".to_string(), 5000.0),
            ]),
        )
        .unwrap();
    let port = Arc::new(Port::default());
    *port.store.lock().unwrap() = Some(store.clone());
    let msgs = Arc::new(FakeMessenger::new(42));
    let mut engine = Engine::new(
        &settings,
        &switch,
        store.clone(),
        port.clone(),
        msgs.clone(),
        Arc::new(move || at),
    )
    .unwrap();
    engine.confirm_after = std::time::Duration::ZERO;
    engine.gone_after = chrono::Duration::zero();
    let key = engine.claim("me").unwrap();
    World {
        dir,
        db,
        engine,
        port,
        store,
        key,
        msgs,
    }
}

fn world() -> World {
    let w = world_on(day(), 10, 0);
    w.engine.set_option_settings(&lines(), "test").unwrap();
    w
}

fn lines() -> OptionSettings {
    OptionSettings {
        order_pct_bp: 1000,
        day_pct_bp: 3500,
        order_second_bp: 2500,
        day_second_bp: 6500,
    }
}

fn buy(contracts: u32, limit: f64) -> OptionIntent {
    OptionIntent {
        strategy: "me".into(),
        version: "0123456789abcdef".into(),
        underlying: "SPY".into(),
        expiry: "2026-12-18".into(),
        strike: 600.0,
        right: "C".into(),
        con_id: CON,
        side: Side::Buy,
        contracts,
        limit,
    }
}

fn sell(contracts: u32, limit: f64) -> OptionIntent {
    OptionIntent {
        side: Side::Sell,
        ..buy(contracts, limit)
    }
}

impl World {
    async fn preview(&self, i: &OptionIntent) -> OptionPreviewed {
        self.engine.preview_option(&self.key, i).await.unwrap()
    }
    async fn send_with(&self, i: &OptionIntent, tick: bool, proof: bool) -> Outcome {
        let id = match self.preview(i).await {
            OptionPreviewed::Passed { preview_id, .. } => preview_id,
            OptionPreviewed::Refused { reason, detail } => {
                return Outcome::Skipped {
                    order_ref: "preview".into(),
                    reason,
                    detail,
                    passing: false,
                };
            }
        };
        self.engine
            .submit_option(&self.key, i, &OptionGo::from_jeszie(&id, tick, proof))
            .await
            .unwrap()
    }
    async fn send(&self, i: &OptionIntent) -> Outcome {
        self.send_with(i, false, false).await
    }
    fn placed(&self) -> usize {
        self.port.placed.lock().unwrap().len()
    }
    fn cash(&self) -> f64 {
        self.store.book("me", Mode::Paper).unwrap().unwrap().cash
    }
    fn held(&self) -> f64 {
        self.store
            .option_positions("me", Mode::Paper)
            .unwrap()
            .iter()
            .map(|p| p.contracts)
            .sum()
    }
    fn notes(&self, kind: &str) -> usize {
        self.store.notes(kind, None).unwrap().len()
    }
}

fn refused(o: &Outcome) -> (SkipReason, String) {
    match o {
        Outcome::Skipped { reason, detail, .. } => (*reason, detail.clone()),
        other => panic!("sent: {other:?}"),
    }
}

fn sent(o: &Outcome) -> String {
    match o {
        Outcome::Sent { order_ref, .. } => order_ref.clone(),
        other => panic!("not sent: {other:?}"),
    }
}

fn needs(p: &OptionPreviewed) -> Vec<Need> {
    match p {
        OptionPreviewed::Passed { needs, .. } => needs.keys().copied().collect(),
        OptionPreviewed::Refused { reason, detail } => panic!("refused: {reason:?} {detail}"),
    }
}

#[test]
fn the_seal_material_is_as_before_with_no_option_row() {
    let w = world_on(day(), 10, 0);
    let mut want: Vec<String> = w
        .store
        .limit_settings()
        .unwrap()
        .into_iter()
        .map(|r| format!("{} = {}", r.0, r.1))
        .collect();
    want.sort();
    let got = seal::material(&w.store).unwrap();
    assert_eq!(
        &got[..want.len()],
        &want[..],
        "the limit lines first, as before"
    );
    assert_eq!(got.len(), want.len() + 1, "then the password line only");
    assert!(!got.iter().any(|l| l.starts_with("option_settings.")));
    seal::reseal(w.dir.path(), &w.store, "test").unwrap();
    assert_eq!(
        seal::check(w.dir.path(), &w.store).unwrap(),
        seal::Check::Same
    );
}

#[test]
fn setting_the_option_lines_reseals() {
    let w = world_on(day(), 10, 0);
    seal::reseal(w.dir.path(), &w.store, "test").unwrap();
    w.engine.set_option_settings(&lines(), "test").unwrap();
    assert_eq!(
        seal::check(w.dir.path(), &w.store).unwrap(),
        seal::Check::Same
    );
    let m = seal::material(&w.store).unwrap();
    assert_eq!(
        m.iter()
            .filter(|l| l.starts_with("option_settings."))
            .count(),
        4
    );
    assert!(
        !m.last().unwrap().starts_with("option_settings."),
        "password last"
    );
    let again = OptionSettings {
        order_pct_bp: 500,
        ..lines()
    };
    w.engine.set_option_settings(&again, "test").unwrap();
    assert_eq!(
        seal::check(w.dir.path(), &w.store).unwrap(),
        seal::Check::Same
    );
}

fn outside(w: &World, sql: &str) {
    rusqlite::Connection::open(&w.db)
        .unwrap()
        .execute(sql, [])
        .unwrap();
}

#[test]
fn an_option_line_written_around_the_program_reads_outside() {
    for sql in [
        "UPDATE option_settings SET order_pct_bp = 2000",
        "DELETE FROM option_settings",
    ] {
        let w = world();
        outside(&w, sql);
        match seal::check(w.dir.path(), &w.store).unwrap() {
            seal::Check::Outside(d) => {
                assert!(
                    d.iter().any(|l| l.contains("option_settings")),
                    "{sql}: {d:?}"
                )
            }
            other => panic!("{sql}: {other:?}"),
        }
    }
    let w = world_on(day(), 10, 0);
    seal::reseal(w.dir.path(), &w.store, "test").unwrap();
    outside(
        &w,
        "INSERT INTO option_settings (id, order_pct_bp, day_pct_bp, order_second_bp, day_second_bp, set_by, set_at) \
         VALUES (1, 9000, 9000, 9500, 9500, 'x', 'x')",
    );
    assert!(matches!(
        seal::check(w.dir.path(), &w.store).unwrap(),
        seal::Check::Outside(_)
    ));
}

fn changes(w: &World, what: &str) -> Vec<serde_json::Map<String, serde_json::Value>> {
    w.store
        .query_json(
            "SELECT before, after, by FROM changes WHERE what = ?1 ORDER BY id",
            &[&what],
        )
        .unwrap()
}

fn said(w: &World, words: &str) -> usize {
    w.msgs.sent().iter().filter(|m| m.contains(words)).count()
}

#[tokio::test]
async fn option_lines_changed_around_the_program_are_said_then_in_effect() {
    let w = world();
    outside(
        &w,
        "UPDATE option_settings SET order_pct_bp = 1500, order_second_bp = 3000",
    );
    assert!(needs(&w.preview(&buy(15, 1.0)).await).is_empty());
    assert_eq!(w.notes("store_outside_change"), 1, "said by the preview");
    assert_eq!(changes(&w, "store_outside_change").len(), 1);
    assert_eq!(said(&w, "changed around the program"), 1);
    let text = changes(&w, "store_outside_change")[0]["after"].to_string();
    assert!(text.contains("order_pct_bp: 1000 -> 1500"), "{text}");
    assert_eq!(
        seal::check(w.dir.path(), &w.store).unwrap(),
        seal::Check::Same,
        "sealed as found"
    );
    sent(&w.send(&buy(15, 1.0)).await);
    assert_eq!(w.notes("store_outside_change"), 1, "said once");
    assert_eq!(said(&w, "changed around the program"), 1);
    assert_eq!(w.placed(), 1);
}

#[tokio::test]
async fn a_missing_seal_key_is_said_as_for_the_stock_limits_and_the_buy_goes() {
    let w = world();
    std::fs::remove_file(w.dir.path().join("data/seal.key")).unwrap();
    sent(&w.send(&buy(1, 3.0)).await);
    assert_eq!(w.notes("store_outside_change"), 1);
    assert_eq!(said(&w, "seal key (data/seal.key) was missing"), 1);
    assert!(w.dir.path().join("data/seal.key").exists());
    assert_eq!(
        seal::check(w.dir.path(), &w.store).unwrap(),
        seal::Check::Same
    );
}

#[tokio::test]
async fn with_no_option_lines_the_program_writes_jeszies_numbers_first() {
    let w = world_on(day(), 10, 0);
    assert!(w.store.option_settings().unwrap().is_none());
    assert!(needs(&w.preview(&buy(1, 3.0)).await).is_empty());
    let (s, by, _) = w.store.option_settings().unwrap().unwrap();
    assert_eq!(s, FIRST_LINES);
    assert_eq!(
        (
            s.order_pct_bp,
            s.day_pct_bp,
            s.order_second_bp,
            s.day_second_bp
        ),
        (1000, 3500, 2500, 6500)
    );
    assert_eq!(by, "set by the program from Jeszie's answer of Dec 2");
    let c = changes(&w, store::OPTION_SETTINGS);
    assert_eq!(c.len(), 1);
    assert_eq!(
        c[0]["by"],
        "set by the program from Jeszie's answer of Dec 2"
    );
    assert_eq!(
        seal::check(w.dir.path(), &w.store).unwrap(),
        seal::Check::Same,
        "sealed"
    );
    sent(&w.send(&buy(1, 3.0)).await);
    assert_eq!(changes(&w, store::OPTION_SETTINGS).len(), 1);
}

#[tokio::test]
async fn option_lines_removed_around_the_program_are_written_again_and_said() {
    let w = world_on(day(), 10, 0);
    sent(&w.send(&buy(1, 3.0)).await);
    outside(&w, "DELETE FROM option_settings");
    sent(&w.send_with(&buy(1, 3.0), true, false).await);
    assert_eq!(w.placed(), 2);
    let (s, by, _) = w.store.option_settings().unwrap().unwrap();
    assert_eq!(s, FIRST_LINES);
    assert!(by.contains("found removed around the program"), "{by}");
    assert_eq!(w.notes("option_lines_written_again"), 1);
    assert_eq!(changes(&w, "option_lines_written_again").len(), 1);
    assert_eq!(
        said(
            &w,
            "found removed around the program and were written again"
        ),
        1
    );
    assert_eq!(
        seal::check(w.dir.path(), &w.store).unwrap(),
        seal::Check::Same,
        "sealed"
    );
    sent(&w.send_with(&buy(1, 3.0), true, false).await);
    assert_eq!(w.notes("option_lines_written_again"), 1);
    outside(&w, "UPDATE option_settings SET order_pct_bp = 2000");
    sent(&w.send_with(&buy(1, 3.0), true, false).await);
    assert_eq!(w.engine.option_lines().unwrap().unwrap().order_pct_bp, 2000);
    assert_eq!(w.notes("option_lines_written_again"), 1);
}

#[test]
fn lines_written_again_and_not_said_are_said_at_the_next_read() {
    let w = world();
    w.store
        .set_option_settings(&FIRST_LINES, engine::options::REWRITTEN_BY)
        .unwrap();
    assert_eq!(w.notes("option_lines_written_again"), 0);
    assert_eq!(w.engine.option_lines().unwrap().unwrap(), FIRST_LINES);
    assert_eq!(w.notes("option_lines_written_again"), 1);
    assert_eq!(changes(&w, "option_lines_written_again").len(), 1);
    assert_eq!(
        said(
            &w,
            "found removed around the program and were written again"
        ),
        1
    );
    w.engine.option_lines().unwrap().unwrap();
    assert_eq!(w.notes("option_lines_written_again"), 1, "once");
}

#[test]
fn last_numbers_written_again() {
    let w = world();
    let mine = OptionSettings {
        order_pct_bp: 1500,
        day_pct_bp: 4000,
        order_second_bp: 3000,
        day_second_bp: 7000,
    };
    w.engine
        .set_option_settings(&mine, "Jeszie (screen)")
        .unwrap();
    outside(&w, "DELETE FROM option_settings");
    assert_eq!(w.engine.option_lines().unwrap().unwrap(), mine);
    let (_, by, _) = w.store.option_settings().unwrap().unwrap();
    assert_eq!(by, engine::options::REWRITTEN_BY);
    assert_eq!(
        said(&w, "written again with the last numbers set: 15% and 30%"),
        1
    );
    assert_eq!(
        seal::check(w.dir.path(), &w.store).unwrap(),
        seal::Check::Same,
        "sealed"
    );
    outside(&w, "DELETE FROM option_settings");
    assert_eq!(w.engine.option_lines().unwrap().unwrap(), mine);
    outside(
        &w,
        "UPDATE changes SET after = 'order_pct_bp = 99, day_pct_bp = 99, order_second_bp = 99, day_second_bp = 99' WHERE id = (SELECT MAX(id) FROM changes WHERE what = 'option_settings')",
    );
    outside(&w, "DELETE FROM option_settings");
    assert_eq!(w.engine.option_lines().unwrap().unwrap(), mine);
    outside(
        &w,
        "UPDATE host_state SET value = '{\"order_pct_bp\":9000,\"day_pct_bp\":9000,\"order_second_bp\":9000,\"day_second_bp\":9000,\"sig\":\"00\"}' WHERE key = 'option_lines_record'",
    );
    assert!(matches!(
        w.engine.option_lines_record().unwrap(),
        engine::options::LinesRecord::Outside(_)
    ));
    outside(&w, "DELETE FROM option_settings");
    assert_eq!(w.engine.option_lines().unwrap().unwrap(), FIRST_LINES);
    let (_, by, _) = w.store.option_settings().unwrap().unwrap();
    assert_eq!(by, engine::options::DEC2_AGAIN_BY);
    assert_eq!(said(&w, "reads Outside"), 1);
    assert_eq!(changes(&w, "option_lines_record_outside").len(), 1);
    assert_eq!(
        w.engine.option_lines_record().unwrap(),
        engine::options::LinesRecord::Signed(FIRST_LINES),
        "the record is the program's again"
    );
    w.engine
        .set_option_settings(&mine, "Jeszie (screen)")
        .unwrap();
    outside(
        &w,
        "DELETE FROM host_state WHERE key = 'option_lines_record'",
    );
    outside(&w, "DELETE FROM option_settings");
    assert_eq!(w.engine.option_lines().unwrap().unwrap(), FIRST_LINES);
    assert_eq!(said(&w, "no signed record of the last numbers set"), 1);
}

#[tokio::test]
async fn options_are_the_me_books_only() {
    let w = world();
    for name in ["meow", "me2", "bot1", "claude", "ME"] {
        let i = OptionIntent {
            strategy: name.into(),
            ..buy(1, 3.0)
        };
        assert!(w.engine.preview_option(&w.key, &i).await.is_err(), "{name}");
        assert!(
            w.engine
                .submit_option(&w.key, &i, &OptionGo::from_jeszie("x", true, true))
                .await
                .is_err(),
            "{name}"
        );
    }
    for name in ["meow", "me2", "bot1"] {
        let k = w.engine.claim(name).unwrap();
        assert!(w.engine.preview_option(&k, &buy(1, 3.0)).await.is_err());
        assert!(
            w.engine
                .submit_option(&k, &buy(1, 3.0), &OptionGo::from_jeszie("x", true, true))
                .await
                .is_err()
        );
        assert!(
            w.engine
                .cancel_option(&k, "meopt-20261202-1-BUY-1")
                .await
                .is_err()
        );
    }
    assert_eq!(w.port.previews.load(SeqCst), 0, "no check ran");
    assert_eq!(w.placed(), 0);
    for name in ["me", "meow", "me2", "bot1"] {
        assert!(
            w.store.skips(name, Mode::Paper).unwrap().is_empty(),
            "nothing written"
        );
    }
}

#[test]
fn only_engine_code_names_the_go() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut hits = vec![];
    fn walk(d: &Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let p = e.path();
            let n = e.file_name().to_string_lossy().to_string();
            if p.is_dir() {
                if n != "target" && !n.starts_with('.') && n != "node_modules" {
                    walk(&p, out);
                }
            } else if n.ends_with(".rs") {
                out.push(p);
            }
        }
    }
    let mut files = vec![];
    walk(&root.join("crates"), &mut files);
    for f in files {
        let rel = f
            .strip_prefix(&root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if rel.starts_with("crates/engine/") {
            continue;
        }
        let text = std::fs::read_to_string(&f).unwrap_or_default();
        if rel == "crates/web/src/optionticket.rs" {
            assert_eq!(text.matches("from_jeszie").count(), 1, "{rel}");
            continue;
        }
        if text.contains("from_jeszie") {
            hits.push(rel);
        }
    }
    assert!(hits.is_empty(), "{hits:?}");
}

#[test]
fn the_guard_names_the_option_order_calls() {
    for call in [
        ".place_option_order(",
        ".preview_option_order(",
        ".cancel_option_order(",
        ".exercise_options(",
    ] {
        assert!(engine::guard::FORBIDDEN.contains(&call), "{call}");
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("crates/web/src")).unwrap();
        std::fs::write(
            d.path().join("crates/web/src/x.rs"),
            format!("fn f() {{ desk{call}1); }}\n"),
        )
        .unwrap();
        let v = engine::guard::scan(d.path());
        assert_eq!(v.len(), 1, "{call}: {v:?}");
    }
}

#[test]
fn no_stock_reference_equals_an_option_reference() {
    let days = [day(), NaiveDate::from_ymd_opt(2027, 1, 4).unwrap()];
    let strategies = ["me", "meopt", "bot1", "bot1_ai", "claude", "meow"];
    let symbols = ["SPY", "756733123", "QQQM", "BUY", "1", "SELL-1", "A"];
    let mut stock = std::collections::BTreeSet::new();
    for d in days {
        for s in strategies {
            for sym in symbols {
                for side in [Side::Buy, Side::Sell] {
                    stock.insert(engine::order_ref(s, d, sym, side));
                    for n in 1..=engine::OWN_PER_DAY {
                        stock.insert(engine::own_ref(d, sym, side, n));
                    }
                }
                stock.insert(engine::stop_ref(s, d, sym));
            }
        }
    }
    for d in days {
        for con in [1, CON, 2_000_000_000] {
            for side in [Side::Buy, Side::Sell] {
                for n in 1..=OPTION_PER_DAY {
                    let r = option_ref(d, con, side, n);
                    assert!(!stock.contains(&r), "{r}");
                    assert!(r.starts_with("meopt-") && r.split('-').count() == 5);
                }
            }
        }
    }
}

#[tokio::test]
async fn the_stock_cancel_and_change_refuse_an_option_reference() {
    let w = world();
    let r = sent(&w.send(&buy(1, 3.0)).await);
    let done = w.engine.cancel_own(&w.key, &r).await.unwrap();
    assert!(
        matches!(done, engine::own::CancelDone::Refused(_)),
        "{done:?}"
    );
    assert!(
        w.port.cancels.lock().unwrap().is_empty(),
        "nothing cancelled"
    );
    let p = w.engine.preview_change(&w.key, &r, 2.5).await.unwrap();
    assert!(
        matches!(p, engine::own::ChangeChecked::Refused { .. }),
        "{p:?}"
    );
    let c = w
        .engine
        .change_price(&w.key, &r, 3.0, 2.5, 0.0)
        .await
        .unwrap();
    assert!(
        matches!(c, engine::own::ChangeDone::Refused { .. }),
        "{c:?}"
    );
    assert_eq!(w.port.modifies.load(SeqCst), 0, "nothing changed");
    let o = w
        .store
        .option_order_by_ref(Mode::Paper, &r)
        .unwrap()
        .unwrap();
    assert_eq!(o.status, "working");
    assert!(w.store.order_by_ref(Mode::Paper, &r).unwrap().is_none());
}

#[tokio::test]
async fn submit_own_never_makes_an_option_reference() {
    let w = world();
    let i = Intent {
        strategy: "me".into(),
        version: "0123456789abcdef".into(),
        symbol: "SPY".into(),
        side: Side::Buy,
        shares: 1,
        kind: OrderKind::Limit(10.0),
        est_price: 10.0,
        stop: None,
        sleeve: false,
        slot: None,
    };
    let o = w.engine.submit_own(&w.key, &i, false).await.unwrap();
    let r = match o {
        Outcome::Sent { order_ref, .. } => order_ref,
        other => panic!("{other:?}"),
    };
    assert!(r.starts_with("me-") && !r.starts_with("meopt-"), "{r}");
    assert_eq!(w.placed(), 0, "no option call");
}

#[tokio::test]
async fn an_option_buy_goes_with_its_row_written_first() {
    let w = world();
    let r = sent(&w.send(&buy(2, 3.10)).await);
    assert_eq!(r, "meopt-20261202-756733123-BUY-1");
    assert_eq!(
        *w.port.row_first.lock().unwrap(),
        vec![true],
        "row before the broker"
    );
    let o = w
        .store
        .option_order_by_ref(Mode::Paper, &r)
        .unwrap()
        .unwrap();
    assert_eq!(
        (o.status.as_str(), o.contracts, o.limit_price),
        ("working", 2.0, 3.10)
    );
    assert_eq!(o.est_premium, o.limit_price);
    let spec = w.port.placed.lock().unwrap()[0].clone();
    assert_eq!((spec.con_id, spec.contracts, spec.limit), (CON, 2, 3.10));
    let r2 = sent(&w.send_with(&buy(1, 3.10), true, false).await);
    assert_eq!(r2, "meopt-20261202-756733123-BUY-2");
}

#[tokio::test]
async fn the_what_if_runs_once_per_preview_and_once_per_send() {
    let w = world();
    let _ = w.preview(&buy(1, 3.0)).await;
    assert_eq!(w.port.previews.load(SeqCst), 1);
    sent(&w.send(&buy(1, 3.0)).await);
    assert_eq!(w.port.previews.load(SeqCst), 3);
}

#[tokio::test]
async fn a_preview_is_sent_on_once_and_only_for_its_terms() {
    let w = world();
    let OptionPreviewed::Passed { preview_id, .. } = w.preview(&buy(1, 3.0)).await else {
        panic!()
    };
    let (r, _) = refused(
        &w.engine
            .submit_option(
                &w.key,
                &buy(2, 3.0),
                &OptionGo::from_jeszie(&preview_id, true, true),
            )
            .await
            .unwrap(),
    );
    assert_eq!(r, SkipReason::PreviewFailed);
    let (r, _) = refused(
        &w.engine
            .submit_option(
                &w.key,
                &buy(1, 3.0),
                &OptionGo::from_jeszie(&preview_id, true, true),
            )
            .await
            .unwrap(),
    );
    assert_eq!(r, SkipReason::PreviewFailed, "used up by the first try");
    assert_eq!(w.placed(), 0);
}

#[tokio::test]
async fn a_sale_that_would_open_a_short_sends_nothing() {
    let w = world();
    w.port.hold(3.0);
    let (r, d) = refused(&w.send(&sell(1, 3.0)).await);
    assert_eq!(r, SkipReason::NoShares);
    assert!(d.contains("only closes"), "{d}");
    assert_eq!(w.placed(), 0);
}

async fn hold_two(w: &World) {
    let r = sent(&w.send(&buy(2, 3.0)).await);
    w.port.hold(2.0);
    w.port
        .execs
        .lock()
        .unwrap()
        .push(exec(&r, "0001.01", Side::Buy, 2.0, 3.0, Some(1.3)));
    w.port.open.lock().unwrap().clear();
    w.port.completed.lock().unwrap().push(OpenOrder {
        order_id: 900,
        parent_id: 0,
        order_ref: r.clone(),
        symbol: "SPY".into(),
        side: "BUY".into(),
        shares: 2.0,
        order_type: "LMT".into(),
        status: "Filled".into(),
        aux_price: None,
    });
    w.engine.sync().await.unwrap();
    assert_eq!(w.held(), 2.0);
    assert_eq!(
        w.store
            .option_order_by_ref(Mode::Paper, &r)
            .unwrap()
            .unwrap()
            .status,
        "filled"
    );
}

#[tokio::test]
async fn a_closing_sale_goes_and_is_never_held_by_the_lines() {
    let w = world();
    hold_two(&w).await;
    outside(&w, "DELETE FROM option_settings");
    let r = sent(&w.send(&sell(2, 50.0)).await);
    assert!(r.contains("-SELL-1"), "{r}");
    let (reason, _) = refused(&w.send(&sell(1, 3.0)).await);
    assert_eq!(
        reason,
        SkipReason::NoShares,
        "the working sale ties up both"
    );
}

#[tokio::test]
async fn never_short_reads_the_broker_count_right_before_the_send() {
    let w = world();
    hold_two(&w).await;
    w.port.positions.lock().unwrap().clear();
    w.port.hold(1.0);
    let (r, d) = refused(&w.send(&sell(2, 3.0)).await);
    assert_eq!(r, SkipReason::BooksMismatch);
    assert!(d.contains("holds 1") && d.contains("book holds 2"), "{d}");
    assert_eq!(w.placed(), 1, "only the first buy");
}

#[tokio::test]
async fn a_contract_listed_twice_is_never_added_up() {
    let w = world();
    hold_two(&w).await;
    w.port.positions.lock().unwrap().clear();
    w.port.hold(1.0);
    w.port.hold(1.0);
    let (r, d) = refused(&w.send(&sell(2, 3.0)).await);
    assert_eq!(r, SkipReason::BooksMismatch);
    assert!(
        d.contains("on 2 rows") && d.contains("; "),
        "both rows: {d}"
    );
    assert!(d.contains("not added up"), "{d}");
    let (r, _) = refused(&w.send(&buy(1, 3.0)).await);
    assert_eq!(r, SkipReason::BooksMismatch, "both sides");
    assert_eq!(w.notes("option_listed_twice"), 1, "a note, once a day");
    assert_eq!(w.placed(), 1, "only hold_two's buy");
}

#[tokio::test]
async fn the_count_is_read_again_after_the_what_if_and_a_drop_refuses_the_sale() {
    async fn go(w: &World, positions: Vec<PositionWithContract>) -> Outcome {
        let i = sell(2, 3.0);
        let id = match w.preview(&i).await {
            OptionPreviewed::Passed { preview_id, .. } => preview_id,
            other => panic!("{other:?}"),
        };
        *w.port.after_preview.lock().unwrap() = Some(positions);
        w.engine
            .submit_option(&w.key, &i, &OptionGo::from_jeszie(&id, false, false))
            .await
            .unwrap()
    }
    let w = world();
    hold_two(&w).await;
    let (r, d) = refused(&go(&w, vec![]).await);
    assert_eq!(r, SkipReason::BooksMismatch);
    assert!(d.contains("read again before the send"), "{d}");
    assert!(
        w.port.after_preview.lock().unwrap().is_none(),
        "after the what-if"
    );
    assert_eq!(w.placed(), 1);
    assert!(
        w.store
            .option_orders_with_status(Mode::Paper, &["sending", "working", "unknown"])
            .unwrap()
            .iter()
            .all(|o| o.side == Side::Buy),
        "no sale row written"
    );
    w.port.hold(2.0);
    let mut two = w.port.positions.lock().unwrap().clone();
    two[0].position.shares = 1.0;
    two.push(two[0].clone());
    let (r, d) = refused(&go(&w, two).await);
    assert_eq!(r, SkipReason::BooksMismatch);
    assert!(d.contains("on 2 rows"), "{d}");
    assert_eq!(w.placed(), 1);
}

impl World {
    async fn send_margin(&self, i: &OptionIntent, margin: bool) -> Outcome {
        let id = match self.preview(i).await {
            OptionPreviewed::Passed { preview_id, .. } => preview_id,
            OptionPreviewed::Refused { reason, detail } => {
                return Outcome::Skipped {
                    order_ref: "preview".into(),
                    reason,
                    detail,
                    passing: false,
                };
            }
        };
        self.engine
            .submit_option(
                &self.key,
                i,
                &OptionGo::from_jeszie_with_margin(&id, false, false, margin),
            )
            .await
            .unwrap()
    }
}

fn margin_need(p: &OptionPreviewed) -> Option<String> {
    match p {
        OptionPreviewed::Passed { needs, .. } => needs.get(&Need::Margin).cloned(),
        OptionPreviewed::Refused { detail, .. } => panic!("refused: {detail}"),
    }
}

#[tokio::test]
async fn a_sale_that_raises_margin_is_refused_without_the_margin_tick_and_sent_with_it() {
    let w = world();
    hold_two(&w).await;
    *w.port.margin.lock().unwrap() = Some(2500.0);
    let need = margin_need(&w.preview(&sell(2, 3.0)).await).expect("the margin need");
    assert!(need.contains("raise the margin by $2500.00"), "{need}");
    let (r, d) = refused(&w.send_with(&sell(2, 3.0), true, true).await);
    assert_eq!(r, SkipReason::AwaitingApproval);
    assert!(d.contains("margin tick"), "{d}");
    assert_eq!(w.placed(), 1, "nothing sent");
    sent(&w.send_margin(&sell(2, 3.0), true).await);
    assert_eq!(w.placed(), 2);
    let w = world();
    hold_two(&w).await;
    *w.port.margin.lock().unwrap() = Some(-600.0);
    assert_eq!(margin_need(&w.preview(&sell(1, 3.0)).await), None);
    sent(&w.send(&sell(1, 3.0)).await);
}

fn set_margin(w: &World, m: Option<f64>) {
    match m {
        Some(x) => {
            w.port.no_margin.store(false, SeqCst);
            *w.port.margin.lock().unwrap() = Some(x);
        }
        None => w.port.no_margin.store(true, SeqCst),
    }
}

async fn margin_moves(
    w: &World,
    i: &OptionIntent,
    at_preview: Option<f64>,
    at_send: Option<f64>,
) -> Outcome {
    set_margin(w, at_preview);
    let id = match w.preview(i).await {
        OptionPreviewed::Passed { preview_id, .. } => preview_id,
        OptionPreviewed::Refused { detail, .. } => panic!("refused: {detail}"),
    };
    set_margin(w, at_send);
    w.engine
        .submit_option(
            &w.key,
            i,
            &OptionGo::from_jeszie_with_margin(&id, true, true, true),
        )
        .await
        .unwrap()
}

#[tokio::test]
async fn the_margin_tick_covers_only_the_rise_the_preview_showed() {
    let w = world();
    hold_two(&w).await;
    let (r, d) = refused(&margin_moves(&w, &sell(1, 3.0), Some(50.0), Some(5000.0)).await);
    assert_eq!(r, SkipReason::PreviewFailed);
    assert!(
        d.contains("$5000.00") && d.contains("$50.00") && d.contains("preview again"),
        "{d}"
    );
    assert_eq!(w.placed(), 1, "nothing sent");
    sent(&margin_moves(&w, &sell(1, 3.0), Some(50.0), Some(59.0)).await);
    assert_eq!(w.placed(), 2);
}

#[tokio::test]
async fn a_margin_number_where_the_preview_had_none_or_none_where_it_had_one_asks_a_fresh_preview()
{
    let w = world();
    hold_two(&w).await;
    for (p, s, words) in [
        (
            None,
            Some(1.0),
            "gives a margin number; the preview had none",
        ),
        (
            None,
            Some(0.0),
            "gives a margin number; the preview had none",
        ),
        (
            Some(2500.0),
            None,
            "gives no margin number; the preview had one",
        ),
        (
            Some(2500.0),
            Some(f64::NAN),
            "gives no margin number; the preview had one",
        ),
    ] {
        let (r, d) = refused(&margin_moves(&w, &sell(1, 3.0), p, s).await);
        assert_eq!(r, SkipReason::PreviewFailed);
        assert!(d.contains(words), "{d}");
    }
    assert_eq!(w.placed(), 1, "nothing sent");
}

#[tokio::test]
async fn a_note_that_cannot_be_written_never_holds_a_sale_back() {
    let w = world();
    hold_two(&w).await;
    outside(
        &w,
        "CREATE TRIGGER no_note BEFORE INSERT ON notes WHEN NEW.kind = 'option_no_margin_number' \
         BEGIN SELECT RAISE(ABORT, 'disk'); END",
    );
    w.port.no_margin.store(true, SeqCst);
    let r = sent(&w.send_margin(&sell(1, 3.0), true).await);
    assert_eq!(w.placed(), 2, "sent");
    assert_ne!(
        w.store
            .option_order_by_ref(Mode::Paper, &r)
            .unwrap()
            .unwrap()
            .status,
        "sending"
    );
}

#[tokio::test]
async fn a_rise_where_the_preview_showed_none_asks_a_fresh_preview() {
    let w = world();
    hold_two(&w).await;
    let (r, d) = refused(&margin_moves(&w, &sell(1, 3.0), Some(0.0), Some(2500.0)).await);
    assert_eq!(r, SkipReason::PreviewFailed);
    assert!(d.contains("preview again"), "{d}");
    assert_eq!(w.placed(), 1);
}

#[tokio::test]
async fn the_margin_tick_never_lets_a_sale_past_the_counts() {
    let w = world();
    hold_two(&w).await;
    *w.port.margin.lock().unwrap() = Some(2500.0);
    let (r, _) = refused(&w.send_margin(&sell(3, 3.0), true).await);
    assert_eq!(r, SkipReason::NoShares);
    let i = sell(2, 3.0);
    let id = match w.preview(&i).await {
        OptionPreviewed::Passed { preview_id, .. } => preview_id,
        OptionPreviewed::Refused { detail, .. } => panic!("refused: {detail}"),
    };
    *w.port.after_preview.lock().unwrap() = Some(vec![]);
    let (r, d) = refused(
        &w.engine
            .submit_option(
                &w.key,
                &i,
                &OptionGo::from_jeszie_with_margin(&id, true, true, true),
            )
            .await
            .unwrap(),
    );
    assert_eq!(r, SkipReason::BooksMismatch);
    assert!(d.contains("read again before the send"), "{d}");
    assert_eq!(w.placed(), 1, "only hold_two's buy");
}

#[tokio::test]
async fn a_sale_with_no_margin_number_says_so_and_asks_the_margin_tick() {
    for marker in [false, true] {
        let w = world();
        hold_two(&w).await;
        if marker {
            *w.port.margin.lock().unwrap() = Some(f64::MAX);
        } else {
            w.port.no_margin.store(true, SeqCst);
        }
        let p = w.preview(&sell(1, 3.0)).await;
        if let OptionPreviewed::Passed { notices, .. } = &p {
            assert!(
                notices.iter().any(|n| n == engine::options::NO_MARGIN),
                "{notices:?}"
            );
        }
        let need = margin_need(&p).expect("the margin need");
        assert!(need.contains("no margin number"), "{need}");
        let (r, d) = refused(&w.send(&sell(1, 3.0)).await);
        assert_eq!(r, SkipReason::AwaitingApproval);
        assert!(d.contains("margin tick"), "{d}");
        assert_eq!(w.placed(), 1, "nothing sent");
        let r = sent(&w.send_margin(&sell(1, 3.0), true).await);
        let n = w.store.notes("option_no_margin_number", Some(&r)).unwrap();
        assert_eq!(n.len(), 1, "the send's note");
    }
    let w = world();
    hold_two(&w).await;
    *w.port.margin.lock().unwrap() = Some(f64::NAN);
    assert!(margin_need(&w.preview(&sell(1, 3.0)).await).is_some());
}

#[tokio::test]
async fn a_broker_row_that_is_not_a_100_option_refuses_the_order() {
    let w = world();
    let mut bad = spy_contract();
    bad.multiplier = "10".into();
    w.port.positions.lock().unwrap().push(PositionWithContract {
        position: BrokerPosition {
            symbol: "SPY".into(),
            shares: 1.0,
            average_cost: 1.0,
            sec_type: "OPT".into(),
            currency: "USD".into(),
        },
        contract: bad,
    });
    let (r, d) = refused(&w.send(&buy(1, 3.0)).await);
    assert_eq!(r, SkipReason::BooksMismatch);
    assert!(d.contains("multiplier"), "{d}");
    assert_eq!(w.placed(), 0);
}

#[test]
fn a_row_is_an_option_of_100_with_a_right_a_strike_and_an_expiry() {
    assert!(option_row_ok(&spy_contract()).is_ok());
    type Bend = Box<dyn Fn(&mut BrokerContract)>;
    let cases: Vec<Bend> = vec![
        Box::new(|c| c.right = "X".into()),
        Box::new(|c| c.right = String::new()),
        Box::new(|c| c.strike = 0.0),
        Box::new(|c| c.strike = f64::NAN),
        Box::new(|c| c.multiplier = "100.0".into()),
        Box::new(|c| c.multiplier = "1000".into()),
        Box::new(|c| c.expiry = "202612".into()),
        Box::new(|c| c.expiry = "2026-12-18".into()),
        Box::new(|c| c.sec_type = "FOP".into()),
    ];
    for f in cases {
        let mut c = spy_contract();
        f(&mut c);
        assert!(option_row_ok(&c).is_err(), "{c:?}");
    }
}

#[test]
fn a_quote_missing_bid_or_ask_is_no_price() {
    let q = |bid, ask| Quote {
        last: Some(3.1),
        bid,
        ask,
        close: Some(3.0),
        last_time: None,
        data_type: None,
        notices: vec![],
    };
    assert_eq!(quote_words(&q(Some(3.0), Some(3.2))), "bid 3.00, ask 3.20");
    assert_eq!(quote_words(&q(None, Some(3.2))), "no price");
    assert_eq!(quote_words(&q(Some(3.0), None)), "no price");
    assert_eq!(quote_words(&q(None, None)), "no price");
}

#[tokio::test]
async fn a_buy_over_the_cash_sends_nothing() {
    let w = world();
    let (r, _) = refused(&w.send_with(&buy(34, 3.0), true, true).await);
    assert_eq!(r, SkipReason::NoMoney);
    assert_eq!(w.placed(), 0);
}

#[tokio::test]
async fn an_option_buy_and_a_stock_buy_never_spend_the_same_cash() {
    let w = world();
    sent(&w.send_with(&buy(8, 3.0), true, false).await);
    let i = Intent {
        strategy: "me".into(),
        version: "0123456789abcdef".into(),
        symbol: "SPY".into(),
        side: Side::Buy,
        shares: 77,
        kind: OrderKind::Limit(100.0),
        est_price: 100.0,
        stop: None,
        sleeve: false,
        slot: None,
    };
    match w.engine.submit_own(&w.key, &i, false).await.unwrap() {
        Outcome::Skipped { reason, detail, .. } => {
            assert_eq!(reason, SkipReason::NoMoney);
            assert!(detail.contains("in working option buys"), "{detail}");
        }
        other => panic!("{other:?}"),
    }
    let w = world();
    let i = Intent { shares: 69, ..i };
    assert!(matches!(
        w.engine.submit_own(&w.key, &i, false).await.unwrap(),
        Outcome::Sent { .. }
    ));
    let (r, d) = refused(&w.send_with(&buy(11, 3.0), true, true).await);
    assert_eq!(r, SkipReason::NoMoney);
    assert!(d.contains("working stock buys"), "{d}");
    assert_eq!(w.placed(), 0);
}

fn me_stock_buy(shares: u32) -> Intent {
    Intent {
        strategy: "me".into(),
        version: "0123456789abcdef".into(),
        symbol: "SPY".into(),
        side: Side::Buy,
        shares,
        kind: OrderKind::Limit(100.0),
        est_price: 100.0,
        stop: None,
        sleeve: false,
        slot: None,
    }
}

#[tokio::test]
async fn a_buy_answered_filled_at_once_still_ties_its_cash_and_its_room() {
    let w = world();
    *w.port.place_status.lock().unwrap() = Some("filled".into());
    let r = sent(&w.send_with(&buy(30, 3.0), true, true).await);
    *w.port.place_status.lock().unwrap() = None;
    assert_eq!(
        w.store
            .option_order_by_ref(Mode::Paper, &r)
            .unwrap()
            .unwrap()
            .status,
        "working",
        "never filled from the place answer"
    );
    let today = day().to_string();
    assert_eq!(
        w.store.option_tied_buy_value("me", Mode::Paper).unwrap(),
        9000.0
    );
    assert_eq!(
        w.store
            .option_day_line_value("me", Mode::Paper, &today)
            .unwrap(),
        9000.0
    );
    let (reason, d) = refused(&w.send_with(&buy(4, 3.0), true, true).await);
    assert_eq!(reason, SkipReason::NoMoney, "{d}");
    match w
        .engine
        .submit_own(&w.key, &me_stock_buy(11), false)
        .await
        .unwrap()
    {
        Outcome::Skipped { reason, detail, .. } => {
            assert_eq!(reason, SkipReason::NoMoney);
            assert!(detail.contains("in working option buys"), "{detail}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(w.placed(), 1);
    assert!(w.port.stock_placed.lock().unwrap().is_empty());
    w.port.hold(30.0);
    w.port
        .execs
        .lock()
        .unwrap()
        .push(exec(&r, "0020.01", Side::Buy, 30.0, 3.0, Some(1.3)));
    w.port.open.lock().unwrap()[0].status = "Filled".into();
    w.engine.sync().await.unwrap();
    assert_eq!(w.held(), 30.0);
    assert!((w.cash() - (10000.0 - 9000.0 - 1.3)).abs() < 1e-6);
    assert_eq!(
        w.store.option_tied_buy_value("me", Mode::Paper).unwrap(),
        0.0
    );
    assert_eq!(
        w.store
            .option_day_line_value("me", Mode::Paper, &today)
            .unwrap(),
        9000.0,
        "counted once, at its fill"
    );
    assert!(matches!(
        w.engine
            .submit_own(&w.key, &me_stock_buy(9), false)
            .await
            .unwrap(),
        Outcome::Sent { .. }
    ));
}

#[tokio::test]
async fn a_cancel_with_a_fill_not_booked_yet_keeps_the_buy_tied() {
    let w = world();
    let r = sent(&w.send_with(&buy(4, 3.0), true, false).await);
    w.port
        .execs
        .lock()
        .unwrap()
        .push(exec(&r, "0021.01", Side::Buy, 1.0, 3.0, None));
    w.port.hold(1.0);
    w.port.open.lock().unwrap()[0].status = "Cancelled".into();
    w.engine.sync().await.unwrap();
    let status = |w: &World| {
        w.store
            .option_order_by_ref(Mode::Paper, &r)
            .unwrap()
            .unwrap()
            .status
    };
    assert_eq!(status(&w), "working", "waits for its fill");
    assert_eq!(
        w.store.option_tied_buy_value("me", Mode::Paper).unwrap(),
        1200.0
    );
    w.port.execs.lock().unwrap()[0].execution.commission = Some(0.65);
    w.engine.sync().await.unwrap();
    assert_eq!(status(&w), "cancelled");
    assert_eq!(w.held(), 1.0);
    assert_eq!(
        w.store.option_tied_buy_value("me", Mode::Paper).unwrap(),
        0.0
    );
}

#[tokio::test]
async fn a_commission_that_is_not_usable_refuses_the_buy() {
    for c in [None, Some(f64::NAN), Some(-1.0), Some(f64::MAX)] {
        let w = world();
        *w.port.commission.lock().unwrap() = Some(c);
        let (r, d) = refused(&w.send(&buy(1, 3.0)).await);
        assert_eq!(r, SkipReason::PreviewFailed, "{c:?}");
        assert!(d.contains("commission"), "{d}");
        assert_eq!(w.placed(), 0);
    }
}

#[tokio::test]
async fn a_buy_under_the_first_line_needs_nothing() {
    let w = world();
    assert!(needs(&w.preview(&buy(3, 3.0)).await).is_empty());
}

#[tokio::test]
async fn a_buy_over_the_first_line_needs_the_tick() {
    let w = world();
    assert_eq!(
        needs(&w.preview(&buy(4, 3.0)).await),
        vec![Need::OverFirstLine]
    );
    let (r, d) = refused(&w.send(&buy(4, 3.0)).await);
    assert_eq!(r, SkipReason::AwaitingApproval);
    assert!(d.contains("tick"), "{d}");
    assert_eq!(w.placed(), 0);
    sent(&w.send_with(&buy(4, 3.0), true, false).await);
}

#[tokio::test]
async fn a_buy_over_the_second_line_needs_the_tick_and_a_proof() {
    let w = world();
    assert_eq!(
        needs(&w.preview(&buy(9, 3.0)).await),
        vec![Need::OverSecondLine]
    );
    let (r, _) = refused(&w.send_with(&buy(9, 3.0), true, false).await);
    assert_eq!(r, SkipReason::AwaitingApproval);
    let (r, _) = refused(&w.send_with(&buy(9, 3.0), false, true).await);
    assert_eq!(r, SkipReason::AwaitingApproval);
    assert_eq!(w.placed(), 0);
    sent(&w.send_with(&buy(9, 3.0), true, true).await);
}

#[tokio::test]
async fn the_day_line_counts_working_buys() {
    let w = world();
    sent(&w.send(&buy(3, 3.0)).await);
    sent(&w.send_with(&buy(3, 3.0), true, false).await);
    sent(&w.send_with(&buy(3, 3.0), true, false).await);
    let n = needs(&w.preview(&buy(3, 3.0)).await);
    assert!(n.contains(&Need::OverFirstLine), "{n:?}");
}

#[tokio::test]
async fn a_send_that_needs_more_than_its_preview_showed_is_refused() {
    let w = world();
    let OptionPreviewed::Passed { preview_id, .. } = w.preview(&buy(3, 3.0)).await else {
        panic!()
    };
    sent(&w.send(&buy(1, 3.0)).await);
    let (r, d) = refused(
        &w.engine
            .submit_option(
                &w.key,
                &buy(3, 3.0),
                &OptionGo::from_jeszie(&preview_id, true, true),
            )
            .await
            .unwrap(),
    );
    assert_eq!(r, SkipReason::PreviewFailed);
    assert!(d.contains("more than the preview"), "{d}");
    assert_eq!(w.placed(), 1);
}

#[tokio::test]
async fn the_days_value_is_fixed_once_signed_and_kept() {
    let w = world();
    let _ = w.preview(&buy(1, 3.0)).await;
    let at = calendar::ny_time(day(), 10, 0);
    assert_eq!(w.engine.fix_option_day_value(at), Ok(10000.0));
    let row = day_row(&w).unwrap();
    assert_eq!(row["day"], "2026-12-02");
    assert_eq!(row["sig"].as_str().map(str::len), Some(64));
    w.store
        .adjust_cash(
            "me",
            Mode::Paper,
            store::CashHow::Add,
            5000.0,
            store::CashReason::Deposit,
            "test",
        )
        .unwrap();
    assert_eq!(w.engine.fix_option_day_value(at), Ok(10000.0));
    assert_eq!(day_row(&w).unwrap(), row, "never written again");
    assert_eq!(w.notes("store_outside_change"), 0);
}

fn day_row(w: &World) -> Option<serde_json::Value> {
    w.store
        .host_state("me", Mode::Paper, "option_day_value")
        .unwrap()
        .map(|v| serde_json::from_str(&v).unwrap())
}

#[test]
fn the_days_value_is_fixed_only_from_eight_until_the_close_for_that_day() {
    let saturday = NaiveDate::from_ymd_opt(2026, 12, 5).unwrap();
    for (d, h, m) in [
        (day(), 7, 59),
        (day(), 16, 0),
        (day(), 20, 0),
        (saturday, 10, 0),
    ] {
        let w = world_on(d, h, m);
        assert!(
            w.engine
                .fix_option_day_value(calendar::ny_time(d, h, m))
                .is_err()
        );
        assert!(day_row(&w).is_none(), "{d} {h}:{m}");
    }
    let w = world_on(day(), 8, 0);
    seal::reseal(w.dir.path(), &w.store, "test").unwrap();
    assert_eq!(
        w.engine
            .fix_option_day_value(calendar::ny_time(day(), 8, 0)),
        Ok(10000.0)
    );
    let mut row = day_row(&w).unwrap();
    row["day"] = "2026-12-03".into();
    outside(
        &w,
        &format!("UPDATE host_state SET value = '{row}' WHERE key = 'option_day_value'"),
    );
    let next = calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 3).unwrap(), 8, 35);
    assert_eq!(w.engine.fix_option_day_value(next), Ok(10000.0));
    assert_eq!(
        w.notes("store_outside_change"),
        1,
        "a row not signed for that day is said"
    );
}

#[tokio::test]
async fn a_days_value_written_around_the_program_is_said_and_never_raises_a_line() {
    let w = world();
    let at = calendar::ny_time(day(), 10, 0);
    outside(
        &w,
        "INSERT INTO host_state (strategy, mode, key, value, updated_at) VALUES \
         ('me', 'paper', 'option_day_value', \
          '{\"day\":\"2026-12-02\",\"value\":100000.0,\"cash\":100000.0,\"stocks\":0.0,\"options\":0.0}', 'x')",
    );
    assert_eq!(
        needs(&w.preview(&buy(5, 3.0)).await),
        vec![Need::OverFirstLine]
    );
    assert_eq!(w.notes("store_outside_change"), 1);
    assert_eq!(changes(&w, "store_outside_change").len(), 1, "in Changes");
    assert_eq!(
        said(&w, "option day value for 2026-12-02 was written around"),
        1
    );
    assert_eq!(day_row(&w).unwrap()["value"], 10000.0);
    let mut row = day_row(&w).unwrap();
    row["value"] = 100000.0.into();
    outside(
        &w,
        &format!("UPDATE host_state SET value = '{row}' WHERE key = 'option_day_value'"),
    );
    assert_eq!(w.engine.fix_option_day_value(at), Ok(10000.0));
    assert_eq!(
        said(&w, "option day value for 2026-12-02 was written around"),
        2,
        "once a row"
    );
    assert_eq!(w.notes("store_outside_change"), 2);
    outside(
        &w,
        &format!("UPDATE host_state SET value = '{row}' WHERE key = 'option_day_value'"),
    );
    assert_eq!(w.engine.fix_option_day_value(at), Ok(10000.0));
    assert_eq!(
        said(&w, "option day value for 2026-12-02 was written around"),
        2
    );
}

#[test]
fn the_days_value_is_set_by_the_morning_step_and_an_outside_write_reads_outside() {
    let w = world();
    let early = calendar::ny_time(day(), 8, 35);
    let at = calendar::ny_time(day(), 10, 0);
    assert_eq!(w.engine.option_day_value_kept(at), None, "none before");
    assert_eq!(w.engine.fix_option_day_value(early), Ok(10000.0));
    let row = day_row(&w).unwrap();
    assert!(
        row["set_at"]
            .as_str()
            .unwrap()
            .starts_with("2026-12-02T13:35"),
        "{row}"
    );
    assert_eq!(w.engine.option_day_value_kept(at), Some(10000.0));
    let mut changed = row.clone();
    changed["value"] = 100000.0.into();
    outside(
        &w,
        &format!("UPDATE host_state SET value = '{changed}' WHERE key = 'option_day_value'"),
    );
    assert_eq!(w.engine.option_day_value_kept(at), None);
    assert_eq!(day_row(&w).unwrap(), changed, "a read writes nothing");
    assert_eq!(w.notes("store_outside_change"), 0);
    assert_eq!(w.engine.fix_option_day_value(at), Ok(10000.0));
    assert_eq!(w.notes("store_outside_change"), 1);
    assert_eq!(w.engine.option_day_value_kept(at), Some(10000.0));
}

#[test]
fn a_second_fixing_of_the_days_value_is_said() {
    let w = world();
    let at = calendar::ny_time(day(), 10, 0);
    assert_eq!(w.engine.fix_option_day_value(at), Ok(10000.0));
    assert_eq!(said(&w, "was fixed again"), 0, "the first fixing is quiet");
    assert_eq!(w.engine.fix_option_day_value(at), Ok(10000.0));
    assert_eq!(said(&w, "was fixed again"), 0, "a read is quiet");
    for n in 1..=2 {
        outside(&w, "DELETE FROM host_state WHERE key = 'option_day_value'");
        assert_eq!(w.engine.fix_option_day_value(at), Ok(10000.0));
        assert_eq!(said(&w, "was fixed again"), n, "said every time");
        assert_eq!(changes(&w, "option_day_value_fixed_again").len(), n);
    }
    let next = calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 3).unwrap(), 8, 35);
    w.engine.fix_option_day_value(next).unwrap();
    assert_eq!(said(&w, "was fixed again"), 2);
}

#[test]
fn the_days_value_is_not_in_the_seal_and_needs_the_key() {
    let w = world();
    let before = seal::material(&w.store).unwrap();
    let at = calendar::ny_time(day(), 10, 0);
    assert_eq!(w.engine.fix_option_day_value(at), Ok(10000.0));
    assert_eq!(
        seal::material(&w.store).unwrap(),
        before,
        "the material is as it was"
    );
    let w = world();
    std::fs::remove_file(w.dir.path().join("data/seal.key")).unwrap();
    assert_eq!(w.engine.fix_option_day_value(at), Ok(10000.0));
    assert!(day_row(&w).is_none());
    assert!(!w.dir.path().join("data/seal.key").exists());
    assert_eq!(w.notes("option_day_value_unsigned"), 1);
}

#[tokio::test]
async fn a_contract_held_outside_is_kept_as_jeszies_own_and_needs_the_tick() {
    let w = world();
    w.port.hold(2.0);
    let p = w.preview(&buy(1, 3.0)).await;
    assert_eq!(needs(&p), vec![Need::HeldOutside]);
    let (r, _) = refused(&w.send(&buy(1, 3.0)).await);
    assert_eq!(r, SkipReason::AwaitingApproval);
    assert_eq!(
        w.store.option_own(Mode::Paper, CON as i64).unwrap(),
        0.0,
        "not before the tick"
    );
    sent(&w.send_with(&buy(1, 3.0), true, false).await);
    assert_eq!(w.store.option_own(Mode::Paper, CON as i64).unwrap(), 2.0);
}

#[tokio::test]
async fn a_contract_held_in_the_book_or_working_needs_the_tick() {
    let w = world();
    sent(&w.send(&buy(1, 3.0)).await);
    assert_eq!(
        needs(&w.preview(&buy(1, 3.0)).await),
        vec![Need::HeldOrWorking]
    );
    let (r, _) = refused(&w.send(&buy(1, 3.0)).await);
    assert_eq!(r, SkipReason::AwaitingApproval);
}

#[tokio::test]
async fn an_unclear_earlier_order_is_never_resent_and_holds_the_next_until_the_tick() {
    let w = world();
    *w.port.place_error.lock().unwrap() = Some(BrokerError::Timeout("place".into()));
    let o = w.send(&buy(1, 3.0)).await;
    assert!(matches!(o, Outcome::Unknown { .. }), "{o:?}");
    *w.port.place_error.lock().unwrap() = None;
    assert_eq!(
        w.store
            .option_order_by_ref(Mode::Paper, "meopt-20261202-756733123-BUY-1")
            .unwrap()
            .unwrap()
            .status,
        "unknown"
    );
    let n = needs(&w.preview(&buy(1, 3.0)).await);
    assert!(n.contains(&Need::Unclear), "{n:?}");
    let (r, _) = refused(&w.send(&buy(1, 3.0)).await);
    assert_eq!(r, SkipReason::AwaitingApproval);
    let r = sent(&w.send_with(&buy(1, 3.0), true, false).await);
    assert!(
        r.ends_with("-BUY-2"),
        "{r}: a new number; the first is never sent again"
    );
}

#[tokio::test]
async fn the_tick_covers_only_the_unclear_orders_its_preview_showed() {
    let w = world();
    *w.port.place_error.lock().unwrap() = Some(BrokerError::Timeout("place".into()));
    let o = w.send(&buy(1, 3.0)).await;
    assert!(matches!(o, Outcome::Unknown { .. }), "{o:?}");
    let OptionPreviewed::Passed { preview_id, .. } = w.preview(&buy(1, 3.0)).await else {
        panic!()
    };
    let o = w.send_with(&buy(1, 3.0), true, false).await;
    assert!(matches!(o, Outcome::Unknown { .. }), "{o:?}");
    *w.port.place_error.lock().unwrap() = None;
    let placed = w.placed();
    let (r, d) = refused(
        &w.engine
            .submit_option(
                &w.key,
                &buy(1, 3.0),
                &OptionGo::from_jeszie(&preview_id, true, false),
            )
            .await
            .unwrap(),
    );
    assert_eq!(r, SkipReason::PreviewFailed);
    assert!(d.contains("-BUY-2") && d.contains("did not show"), "{d}");
    assert_eq!(w.placed(), placed);
    let r = sent(&w.send_with(&buy(1, 3.0), true, false).await);
    assert!(r.ends_with("-BUY-3"), "{r}");
}

#[tokio::test]
async fn one_option_or_stock_send_of_the_me_book_at_a_time() {
    let w = Arc::new(world());
    w.port.slow.store(true, SeqCst);
    let mut ids = vec![];
    for n in 1..=3 {
        let OptionPreviewed::Passed { preview_id, .. } = w.preview(&buy(n, 1.0)).await else {
            panic!()
        };
        ids.push((n, preview_id));
    }
    w.port.most_active.store(0, SeqCst);
    let stock = Intent {
        strategy: "me".into(),
        version: "0123456789abcdef".into(),
        symbol: "SPY".into(),
        side: Side::Buy,
        shares: 1,
        kind: OrderKind::Limit(10.0),
        est_price: 10.0,
        stop: None,
        sleeve: false,
        slot: None,
    };
    let mut tasks = vec![];
    for (n, id) in ids {
        let w = w.clone();
        tasks.push(tokio::spawn(async move {
            w.engine
                .submit_option(
                    &w.key,
                    &buy(n, 1.0),
                    &OptionGo::from_jeszie(&id, true, true),
                )
                .await
                .unwrap()
        }));
    }
    let w2 = w.clone();
    let s = tokio::spawn(async move { w2.engine.submit_own(&w2.key, &stock, true).await.unwrap() });
    for t in tasks {
        t.await.unwrap();
    }
    s.await.unwrap();
    assert_eq!(w.port.most_active.load(SeqCst), 1);
}

#[tokio::test]
async fn a_limit_off_the_price_step_is_refused_naming_it() {
    let w = world();
    *w.port.infos.lock().unwrap() = Some(vec![OptionInfo {
        contract: spy_contract(),
        min_tick: 0.05,
    }]);
    for limit in [3.02, 0.01] {
        let (r, d) = refused(&w.send(&buy(1, limit)).await);
        assert_eq!(r, SkipReason::OverOrderLimit);
        assert!(d.contains("0.05"), "{d}");
    }
    assert_eq!(w.placed(), 0);
    sent(&w.send(&buy(1, 3.05)).await);
}

#[tokio::test]
async fn a_contract_ibkr_does_not_list_as_asked_is_refused() {
    let w = world();
    let mut other = spy_contract();
    other.trading_class = "SPYW".into();
    *w.port.infos.lock().unwrap() = Some(vec![OptionInfo {
        contract: other,
        min_tick: 0.01,
    }]);
    refused(&w.send(&buy(1, 3.0)).await);
    *w.port.infos.lock().unwrap() = Some(vec![]);
    refused(&w.send(&buy(1, 3.0)).await);
    assert_eq!(w.placed(), 0);
}

#[tokio::test]
async fn an_expired_contract_is_refused_and_an_expiry_day_buy_is_warned_once() {
    let w = world_on(NaiveDate::from_ymd_opt(2026, 12, 18).unwrap(), 10, 0);
    w.engine.set_option_settings(&lines(), "test").unwrap();
    match w.preview(&buy(1, 3.0)).await {
        OptionPreviewed::Passed { notices, .. } => {
            assert_eq!(
                notices
                    .iter()
                    .filter(|n| n.contains("expires today"))
                    .count(),
                1
            );
        }
        other => panic!("{other:?}"),
    }
    let w = world_on(NaiveDate::from_ymd_opt(2026, 12, 21).unwrap(), 10, 0);
    w.engine.set_option_settings(&lines(), "test").unwrap();
    let (r, d) = refused(&w.send(&buy(1, 3.0)).await);
    assert_eq!(r, SkipReason::MarketClosed);
    assert!(d.contains("expired"), "{d}");
}

#[tokio::test]
async fn an_option_order_at_four_pm_and_after_is_refused_also_for_spy_and_qqq() {
    let qqq = BrokerContract {
        con_id: CON,
        symbol: "QQQ".into(),
        local_symbol: "QQQ   261218C00600000".into(),
        trading_class: "QQQ".into(),
        ..spy_contract()
    };
    for (under, k) in [("SPY", spy_contract()), ("QQQ", qqq)] {
        let i = OptionIntent {
            underlying: under.into(),
            ..buy(1, 3.0)
        };
        for (s, open) in [(-1, true), (0, false), (1, false), (15 * 60, false)] {
            let at = calendar::ny_time(day(), 16, 0) + chrono::Duration::seconds(s);
            let w = world_at(at);
            w.engine.set_option_settings(&lines(), "test").unwrap();
            *w.port.infos.lock().unwrap() = Some(vec![OptionInfo {
                contract: k.clone(),
                min_tick: 0.01,
            }]);
            let o = w.send(&i).await;
            if open {
                sent(&o);
            } else {
                let (r, d) = refused(&o);
                assert_eq!(r, SkipReason::MarketClosed, "{under} at {s}s: {d}");
                assert_eq!(w.placed(), 0);
            }
        }
    }
}

#[tokio::test]
async fn an_option_order_goes_only_while_the_market_is_open() {
    let w = world_on(day(), 8, 0);
    w.engine.set_option_settings(&lines(), "test").unwrap();
    let (r, _) = refused(&w.send(&buy(1, 3.0)).await);
    assert_eq!(r, SkipReason::MarketClosed);
}

#[tokio::test]
async fn a_buy_on_a_fund_a_bot_holds_or_trades_is_refused() {
    let w = world();
    w.store
        .insert_order(&store::NewOrder {
            strategy: "bot1".into(),
            mode: Mode::Paper,
            version: "v".into(),
            order_ref: "bot1-20261201-SPY-BUY".into(),
            parent_ref: None,
            session_day: "2026-12-01".into(),
            symbol: "SPY".into(),
            side: Side::Buy,
            shares: 1.0,
            order_type: "MOO".into(),
            limit_price: None,
            stop_price: None,
            est_price: 1.0,
        })
        .unwrap();
    let (r, d) = refused(&w.send(&buy(1, 3.0)).await);
    assert_eq!(r, SkipReason::Excluded);
    assert!(d.contains("not until the expiry step is installed"), "{d}");
    assert_eq!(w.placed(), 0);
}

#[tokio::test]
async fn an_excluded_underlying_is_a_notice_on_preview_and_refused_at_the_send() {
    let w = world();
    let i = OptionIntent {
        underlying: "MSFT".into(),
        ..buy(1, 3.0)
    };
    let mut k = spy_contract();
    k.symbol = "MSFT".into();
    k.trading_class = "MSFT".into();
    *w.port.infos.lock().unwrap() = Some(vec![OptionInfo {
        contract: k,
        min_tick: 0.01,
    }]);
    match w.preview(&i).await {
        OptionPreviewed::Passed { notices, .. } => {
            assert!(
                notices.iter().any(|n| n.contains("exclusion list")),
                "{notices:?}"
            )
        }
        other => panic!("{other:?}"),
    }
    let (r, _) = refused(&w.send(&i).await);
    assert_eq!(r, SkipReason::Excluded);
}

#[tokio::test]
async fn the_per_day_count_is_a_named_cap_per_contract_and_side() {
    assert_eq!(OPTION_PER_DAY, 50);
    let w = world();
    for n in 1..=OPTION_PER_DAY {
        let r = option_ref(day(), CON, Side::Buy, n);
        w.store
            .insert_option_order_with_own(
                &store::NewOptionOrder {
                    strategy: "me".into(),
                    mode: Mode::Paper,
                    version: "v".into(),
                    order_ref: r.clone(),
                    session_day: day().to_string(),
                    contract: store::OptionContract {
                        con_id: CON as i64,
                        underlying: "SPY".into(),
                        expiry: "2026-12-18".into(),
                        strike: 600.0,
                        right: "C".into(),
                        multiplier: 100.0,
                        local_symbol: String::new(),
                        trading_class: "SPY".into(),
                    },
                    side: Side::Buy,
                    contracts: 1.0,
                    limit_price: 0.01,
                },
                None,
                "t",
            )
            .unwrap();
        w.store
            .update_option_order(Mode::Paper, &r, "cancelled", None, "")
            .unwrap();
    }
    match w.preview(&buy(1, 3.0)).await {
        OptionPreviewed::Refused { reason, detail } => {
            assert_eq!(reason, SkipReason::WorkingOrder);
            assert!(detail.contains("50 orders"), "{detail}");
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_stock_halt_of_the_me_book_stops_option_buys_never_sales() {
    let w = world();
    hold_two(&w).await;
    w.store
        .set_halt("me", Mode::Paper, "books_mismatch", "test")
        .unwrap();
    let (r, _) = refused(&w.send_with(&buy(1, 3.0), true, true).await);
    assert_eq!(r, SkipReason::BooksMismatch);
    sent(&w.send(&sell(1, 3.0)).await);
}

#[tokio::test]
async fn an_option_halt_stops_both_sides_and_one_with_no_contract_halts_all() {
    for con in [Some(CON as i64), None] {
        let w = world();
        hold_two(&w).await;
        w.store
            .set_option_halt("me", Mode::Paper, con, "test", "test")
            .unwrap();
        assert_eq!(
            refused(&w.send_with(&buy(1, 3.0), true, true).await).0,
            SkipReason::BooksMismatch
        );
        assert_eq!(
            refused(&w.send(&sell(1, 3.0)).await).0,
            SkipReason::BooksMismatch
        );
        let placed = w.placed();
        let i = Intent {
            strategy: "me".into(),
            version: "0123456789abcdef".into(),
            symbol: "SPY".into(),
            side: Side::Buy,
            shares: 1,
            kind: OrderKind::Limit(10.0),
            est_price: 10.0,
            stop: None,
            sleeve: false,
            slot: None,
        };
        assert!(matches!(
            w.engine.submit_own(&w.key, &i, false).await.unwrap(),
            Outcome::Sent { .. }
        ));
        assert_eq!(w.placed(), placed);
    }
    let w = world();
    w.store
        .set_option_halt("me", Mode::Paper, Some(1), "test", "test")
        .unwrap();
    sent(&w.send(&buy(1, 3.0)).await);
}

#[tokio::test]
async fn an_option_fill_is_booked_to_the_option_book_only() {
    let w = world();
    hold_two(&w).await;
    assert!((w.cash() - (10000.0 - 600.0 - 1.3)).abs() < 1e-6);
    let r = "meopt-20261202-756733123-BUY-1";
    assert!(
        w.store.fills(Mode::Paper, r).unwrap().is_empty(),
        "no stock fill"
    );
    assert!(
        w.store.positions("me", Mode::Paper).unwrap().is_empty(),
        "no shares"
    );
    assert_eq!(w.store.option_fills(Mode::Paper, r).unwrap().len(), 1);
    w.engine.sync().await.unwrap();
    assert_eq!(w.held(), 2.0, "booked once");
}

#[tokio::test]
async fn an_option_fill_waits_for_its_commission() {
    let w = world();
    let r = sent(&w.send(&buy(1, 3.0)).await);
    w.port.hold(1.0);
    w.port
        .execs
        .lock()
        .unwrap()
        .push(exec(&r, "0002.01", Side::Buy, 1.0, 3.0, None));
    w.engine.sync().await.unwrap();
    assert_eq!(w.held(), 0.0);
    w.port.execs.lock().unwrap()[0].execution.commission = Some(0.65);
    w.engine.sync().await.unwrap();
    assert_eq!(w.held(), 1.0);
}

#[tokio::test]
async fn an_option_fill_at_no_price_is_not_booked_and_halts_the_contract() {
    let w = world();
    let r = sent(&w.send(&buy(1, 3.0)).await);
    w.port
        .execs
        .lock()
        .unwrap()
        .push(exec(&r, "0003.01", Side::Buy, 1.0, 0.0, Some(0.65)));
    w.engine.sync().await.unwrap();
    assert_eq!(w.held(), 0.0);
    let h = w.store.option_halts(Some("me"), Mode::Paper).unwrap();
    assert_eq!(h.len(), 1);
    assert_eq!(h[0].con_id, Some(CON as i64));
}

#[tokio::test]
async fn a_corrected_option_execution_is_not_booked_twice() {
    let w = world();
    hold_two(&w).await;
    let cash = w.cash();
    let r = "meopt-20261202-756733123-BUY-1";
    w.port
        .execs
        .lock()
        .unwrap()
        .push(exec(r, "0001.02", Side::Buy, 2.0, 3.0, Some(1.3)));
    w.engine.sync().await.unwrap();
    w.engine.sync().await.unwrap();
    assert_eq!(w.held(), 2.0);
    assert_eq!(w.cash(), cash);
    assert_eq!(w.notes("option_corrected_fill"), 1);
    assert_eq!(
        w.store.option_halts(Some("me"), Mode::Paper).unwrap().len(),
        1
    );
}

#[tokio::test]
async fn an_option_sale_beyond_the_book_is_not_booked_and_halts_once() {
    let w = world();
    hold_two(&w).await;
    let r = sent(&w.send(&sell(1, 3.0)).await);
    w.port
        .execs
        .lock()
        .unwrap()
        .push(exec(&r, "0004.01", Side::Sell, 5.0, 3.0, Some(0.65)));
    w.engine.sync().await.unwrap();
    w.engine.sync().await.unwrap();
    assert_eq!(w.held(), 2.0);
    assert_eq!(w.notes("option_negative_fill"), 1);
    let n = w.store.notes("option_negative_fill", None).unwrap();
    assert!(n[0].text.contains("0004.01"), "names the exec id");
    assert_eq!(
        w.store.option_halts(Some("me"), Mode::Paper).unwrap().len(),
        1
    );
}

#[tokio::test]
async fn an_execution_of_another_contract_under_an_option_reference_halts() {
    let w = world();
    let r = sent(&w.send(&buy(1, 3.0)).await);
    let mut x = exec(&r, "0005.01", Side::Buy, 1.0, 3.0, Some(0.65));
    x.contract.con_id = 1234;
    w.port.execs.lock().unwrap().push(x);
    w.engine.sync().await.unwrap();
    assert_eq!(w.held(), 0.0);
    assert_eq!(w.notes("option_not_the_orders"), 1);
}

#[tokio::test]
async fn an_option_execution_not_under_an_option_order_is_said_and_not_booked() {
    let w = world();
    w.port.execs.lock().unwrap().push(exec(
        "app-trade",
        "0006.01",
        Side::Buy,
        1.0,
        3.0,
        Some(0.65),
    ));
    let stock = Intent {
        strategy: "me".into(),
        version: "0123456789abcdef".into(),
        symbol: "SPY".into(),
        side: Side::Buy,
        shares: 1,
        kind: OrderKind::Limit(10.0),
        est_price: 10.0,
        stop: None,
        sleeve: false,
        slot: None,
    };
    let r = match w.engine.submit_own(&w.key, &stock, false).await.unwrap() {
        Outcome::Sent { order_ref, .. } => order_ref,
        other => panic!("{other:?}"),
    };
    w.port
        .execs
        .lock()
        .unwrap()
        .push(exec(&r, "0007.01", Side::Buy, 1.0, 3.0, Some(0.65)));
    w.engine.sync().await.unwrap();
    assert_eq!(w.held(), 0.0);
    assert!(
        w.store.fills(Mode::Paper, &r).unwrap().is_empty(),
        "never a stock fill"
    );
    assert_eq!(w.notes("option_unbooked_fill"), 2);
}

#[tokio::test]
async fn the_stock_fill_loop_skips_a_kind_it_does_not_book_with_a_note() {
    let w = world();
    let mut x = exec("x", "0008.01", Side::Buy, 1.0, 5000.0, Some(2.0));
    x.contract.sec_type = "FUT".into();
    w.port.execs.lock().unwrap().push(x);
    let cash = w.cash();
    w.engine.sync().await.unwrap();
    assert_eq!(w.cash(), cash);
    assert!(
        w.store
            .notes("unbooked_fill", Some("0008.01"))
            .unwrap()
            .first()
            .is_some_and(|n| n.text.contains("FUT")),
    );
}

#[tokio::test]
async fn a_live_option_order_never_answers_for_paper() {
    let w = world();
    let r = "meopt-20261202-756733123-BUY-1";
    w.store
        .insert_option_order_with_own(
            &store::NewOptionOrder {
                strategy: "me".into(),
                mode: Mode::Live,
                version: "v".into(),
                order_ref: r.into(),
                session_day: day().to_string(),
                contract: store::OptionContract {
                    con_id: CON as i64,
                    underlying: "SPY".into(),
                    expiry: "2026-12-18".into(),
                    strike: 600.0,
                    right: "C".into(),
                    multiplier: 100.0,
                    local_symbol: String::new(),
                    trading_class: "SPY".into(),
                },
                side: Side::Buy,
                contracts: 1.0,
                limit_price: 3.0,
            },
            None,
            "t",
        )
        .unwrap();
    w.port
        .execs
        .lock()
        .unwrap()
        .push(exec(r, "0009.01", Side::Buy, 1.0, 3.0, Some(0.65)));
    w.engine.sync().await.unwrap();
    assert_eq!(w.held(), 0.0);
    assert!(
        w.store
            .option_positions("me", Mode::Live)
            .unwrap()
            .is_empty()
    );
    assert_eq!(w.notes("option_unbooked_fill"), 1);
}

#[tokio::test]
async fn option_order_statuses_follow_the_broker() {
    let w = world();
    let r = sent(&w.send(&buy(1, 3.0)).await);
    w.engine.sync().await.unwrap();
    let status = |w: &World, r: &str| {
        w.store
            .option_order_by_ref(Mode::Paper, r)
            .unwrap()
            .unwrap()
            .status
    };
    assert_eq!(status(&w, &r), "working");
    w.port.open.lock().unwrap()[0].status = "Cancelled".into();
    w.engine.sync().await.unwrap();
    assert_eq!(status(&w, &r), "cancelled");
    assert_eq!(
        w.store
            .option_day_line_value("me", Mode::Paper, &day().to_string())
            .unwrap(),
        0.0,
        "its room given back"
    );
    let r2 = sent(&w.send(&buy(1, 3.0)).await);
    w.port.open.lock().unwrap().clear();
    w.engine.sync().await.unwrap();
    assert_eq!(status(&w, &r2), "gone");
}

#[tokio::test]
async fn cancel_option_asks_the_broker_by_order_id() {
    let w = world();
    let r = sent(&w.send(&buy(1, 3.0)).await);
    w.engine.cancel_option(&w.key, &r).await.unwrap();
    assert_eq!(w.port.cancels.lock().unwrap().len(), 1);
    assert!(
        w.engine
            .cancel_option(&w.key, "meopt-20261202-1-BUY-1")
            .await
            .is_err()
    );
}

#[tokio::test]
async fn holding_counts_option_contracts_and_working_option_orders() {
    let w = world();
    assert!(w.engine.holding("me", Mode::Paper).unwrap().is_empty());
    sent(&w.send(&buy(1, 3.0)).await);
    let h = w.engine.holding("me", Mode::Paper).unwrap();
    assert_eq!(h.working.len(), 1, "{h:?}");
    let w = world();
    hold_two(&w).await;
    let h = w.engine.holding("me", Mode::Paper).unwrap();
    assert_eq!(h.positions.len(), 1, "{h:?}");
    assert!(h.working.is_empty());
}

#[tokio::test]
async fn holding_leaves_out_a_contract_at_zero() {
    let w = world();
    hold_two(&w).await;
    let r = sent(&w.send(&sell(2, 3.0)).await);
    w.port.positions.lock().unwrap().clear();
    w.port
        .execs
        .lock()
        .unwrap()
        .push(exec(&r, "0010.01", Side::Sell, 2.0, 3.0, Some(1.3)));
    w.port.open.lock().unwrap()[0].status = "Filled".into();
    w.engine.sync().await.unwrap();
    assert_eq!(w.held(), 0.0);
    assert!(
        w.store
            .option_positions("me", Mode::Paper)
            .unwrap()
            .iter()
            .any(|p| p.contracts == 0.0),
        "the row stays at 0"
    );
    assert!(w.engine.holding("me", Mode::Paper).unwrap().is_empty());
}

#[tokio::test]
async fn the_stock_undo_counts_option_orders_made_since() {
    let w = world();
    w.engine
        .set_cash(
            "me",
            store::CashHow::Add,
            100.0,
            store::CashReason::Deposit,
            "test",
        )
        .await
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(5));
    sent(&w.send(&buy(1, 3.0)).await);
    let e = w.engine.undo_adjustment("me", "test").await.unwrap_err();
    assert!(format!("{e:#}").contains("option order"), "{e:#}");
    assert!((w.cash() - 10100.0).abs() < 1e-6, "nothing taken back");
}

#[tokio::test]
async fn a_slow_option_preview_does_not_hold_a_stock_send_back() {
    let w = Arc::new(world());
    w.port.preview_wait.store(true, SeqCst);
    let p = {
        let w = w.clone();
        tokio::spawn(async move { w.preview(&buy(1, 3.0)).await })
    };
    tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    let o = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        w.engine.submit_own(&w.key, &me_stock_buy(1), false),
    )
    .await
    .expect("not held behind the preview")
    .unwrap();
    assert!(matches!(o, Outcome::Sent { .. }), "{o:?}");
    w.port.preview_wait.store(false, SeqCst);
    assert!(needs(&p.await.unwrap()).is_empty());
}

#[tokio::test]
async fn a_failed_positions_read_refuses_a_sale() {
    let w = world();
    hold_two(&w).await;
    w.port.positions_fail.store(true, SeqCst);
    let (r, d) = refused(&w.send(&sell(1, 3.0)).await);
    assert_eq!(r, SkipReason::BooksMismatch);
    assert!(d.contains("could not read the broker's positions"), "{d}");
    assert_eq!(w.placed(), 1);
}

#[tokio::test]
async fn two_part_fills_are_both_booked() {
    let w = world();
    let r = sent(&w.send(&buy(3, 3.0)).await);
    w.port.hold(3.0);
    w.port.execs.lock().unwrap().extend([
        exec(&r, "0000e1a2.6a0f.01.01", Side::Buy, 1.0, 2.95, Some(0.65)),
        exec(&r, "0000e1a2.6a10.01.01", Side::Buy, 2.0, 3.0, Some(1.3)),
    ]);
    w.port.open.lock().unwrap()[0].status = "Filled".into();
    w.engine.sync().await.unwrap();
    assert_eq!(w.held(), 3.0);
    assert_eq!(w.store.option_fills(Mode::Paper, &r).unwrap().len(), 2);
    assert!((w.cash() - (10000.0 - 295.0 - 600.0 - 1.95)).abs() < 1e-6);
    assert_eq!(
        w.store
            .option_order_by_ref(Mode::Paper, &r)
            .unwrap()
            .unwrap()
            .status,
        "filled"
    );
}

#[tokio::test]
async fn the_read_back_halts_on_a_fill_of_a_contract_that_is_not_a_100_option() {
    let w = world();
    let r = sent(&w.send(&buy(1, 3.0)).await);
    let mut x = exec(&r, "0031.01", Side::Buy, 1.0, 3.0, Some(0.65));
    x.contract.multiplier = "10".into();
    w.port.execs.lock().unwrap().push(x);
    w.engine.sync().await.unwrap();
    assert_eq!(w.held(), 0.0, "never booked");
    let halts = w.store.option_halts(Some("me"), Mode::Paper).unwrap();
    assert_eq!(halts.len(), 1, "{halts:?}");
    assert_eq!(halts[0].reason, "option_bad_contract");
}

#[tokio::test]
async fn a_sale_goes_in_approve_mode_and_a_buy_waits() {
    let w = world_with(
        calendar::ny_time(day(), 10, 0),
        &SYSTEM.replace("me: {paper: auto", "me: {paper: approve"),
    );
    w.engine.set_option_settings(&lines(), "test").unwrap();
    let r = "meopt-20261201-756733123-BUY-1";
    w.store
        .insert_option_order_with_own(
            &store::NewOptionOrder {
                strategy: "me".into(),
                mode: Mode::Paper,
                version: "v".into(),
                order_ref: r.into(),
                session_day: "2026-12-01".into(),
                contract: store::OptionContract {
                    con_id: CON as i64,
                    underlying: "SPY".into(),
                    expiry: "2026-12-18".into(),
                    strike: 600.0,
                    right: "C".into(),
                    multiplier: 100.0,
                    local_symbol: "SPY   261218C00600000".into(),
                    trading_class: "SPY".into(),
                },
                side: Side::Buy,
                contracts: 1.0,
                limit_price: 3.0,
            },
            None,
            "t",
        )
        .unwrap();
    w.store
        .record_option_fill(&store::OptionFill {
            mode: Mode::Paper,
            order_ref: r.into(),
            exec_id: "0040.01".into(),
            con_id: CON as i64,
            side: Side::Buy,
            contracts: 1.0,
            price: 3.0,
            commission: 0.65,
            filled_at: "2026-12-01T15:00:00.000Z".into(),
        })
        .unwrap();
    w.port.hold(1.0);
    let (reason, _) = refused(&w.send(&buy(1, 3.0)).await);
    assert_eq!(reason, SkipReason::AwaitingApproval);
    sent(&w.send(&sell(1, 3.0)).await);
    assert_eq!(w.placed(), 1);
}

const STOCK_COMPARISON_SHA256: &str =
    "1acb8b4a16dcbb63d08377b5eda246be5c34dbbe90424b63bebc9a7430f9c598";

#[test]
fn mismatches_reconcile_and_explaining_are_unchanged() {
    use sha2::{Digest, Sha256};
    let src = include_str!("../src/lib.rs");
    let a = src.find("\n    fn mismatches(").expect("mismatches") + 1;
    let b = src
        .find("\n    pub fn charge_margin_nights(")
        .expect("charge_margin_nights")
        + 1;
    let slice = &src[a..b];
    assert!(slice.contains("fn explaining(") && slice.contains("pub fn reconcile("));
    let got: String = Sha256::digest(slice.as_bytes())
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect();
    assert_eq!(got, STOCK_COMPARISON_SHA256);
}

fn option_halts(w: &World, mode: Mode) -> Vec<store::OptionHalt> {
    w.store.option_halts(Some("me"), mode).unwrap()
}

#[tokio::test]
async fn an_option_mismatch_halts_only_the_me_books_options_in_that_mode() {
    let w = world();
    hold_two(&w).await;
    let working = sent(&w.send_with(&buy(1, 1.0), true, false).await);
    assert!(option_halts(&w, Mode::Paper).is_empty());
    w.port.positions.lock().unwrap().clear();
    w.port.hold(1.0);
    w.engine.sync().await.unwrap();
    let h = option_halts(&w, Mode::Paper);
    assert_eq!(h.len(), 1, "{h:?}");
    assert_eq!(h[0].con_id, Some(CON as i64));
    assert_eq!(h[0].reason, "option_mismatch");
    assert!(h[0].detail.contains("the broker 1"), "{}", h[0].detail);
    assert_eq!(said(&w, "are halted until they agree"), 1);
    assert!(option_halts(&w, Mode::Live).is_empty(), "this mode only");
    assert!(
        w.store.halts(None, Mode::Paper).unwrap().is_empty(),
        "no stock halt"
    );
    let (r, _) = refused(&w.send_with(&buy(1, 3.0), true, false).await);
    assert_eq!(r, SkipReason::BooksMismatch);
    let (r, _) = refused(&w.send(&sell(1, 3.0)).await);
    assert_eq!(r, SkipReason::BooksMismatch);
    w.engine.cancel_option(&w.key, &working).await.unwrap();
    assert!(matches!(
        w.engine
            .submit_own(&w.key, &me_stock_buy(1), false)
            .await
            .unwrap(),
        Outcome::Sent { .. }
    ));
    w.engine.sync().await.unwrap();
    assert_eq!(said(&w, "are halted until they agree"), 1);
    w.port.positions.lock().unwrap().clear();
    w.port.hold(2.0);
    w.engine.sync().await.unwrap();
    assert!(option_halts(&w, Mode::Paper).is_empty());
    assert_eq!(said(&w, "agree again"), 1);
    assert!(w.engine.last_option_compare().is_empty());
}

fn rows(n: f64) -> Vec<PositionWithContract> {
    let p = Port::default();
    p.hold(n);
    p.positions.into_inner().unwrap()
}

#[tokio::test]
async fn after_a_restart_a_standing_option_halt_asks_for_no_second_pass() {
    let w = world();
    hold_two(&w).await;
    *w.port.positions.lock().unwrap() = rows(1.0);
    w.engine.sync().await.unwrap();
    assert_eq!(option_halts(&w, Mode::Paper).len(), 1);
    let told = w.msgs.sent().len();
    let again = engine_at(&w, day(), 11, 0);
    w.port.positions_reads.store(0, SeqCst);
    again.sync().await.unwrap();
    assert_eq!(w.port.positions_reads.load(SeqCst), 1, "no second pass");
    assert_eq!(option_halts(&w, Mode::Paper).len(), 1, "one halt");
    assert_eq!(w.msgs.sent().len(), told, "nothing said twice");
}

#[tokio::test]
async fn a_standing_option_halt_asks_for_no_second_pass_of_the_stock_read_back() {
    let w = world();
    hold_two(&w).await;
    *w.port.positions.lock().unwrap() = rows(1.0);
    w.engine.sync().await.unwrap();
    assert_eq!(option_halts(&w, Mode::Paper).len(), 1);
    w.port.positions_reads.store(0, SeqCst);
    w.engine.sync().await.unwrap();
    w.engine.sync().await.unwrap();
    assert_eq!(
        w.port.positions_reads.load(SeqCst),
        2,
        "one read a read-back"
    );
    assert_eq!(option_halts(&w, Mode::Paper).len(), 1, "still halted");
    assert!(!w.engine.last_option_compare().is_empty(), "still said");
    let mut stock = rows(1.0);
    stock.push(PositionWithContract {
        position: BrokerPosition {
            symbol: "GLDM".into(),
            shares: 3.0,
            average_cost: 50.0,
            sec_type: "STK".into(),
            currency: "USD".into(),
        },
        contract: BrokerContract {
            con_id: 1,
            sec_type: "STK".into(),
            symbol: "GLDM".into(),
            ..spy_contract()
        },
    });
    *w.port.positions_then.lock().unwrap() = Some(stock);
    w.engine.sync().await.unwrap();
    assert_eq!(w.port.positions_reads.load(SeqCst), 3);
    assert!(w.store.halts(None, Mode::Paper).unwrap().is_empty());
    *w.port.positions.lock().unwrap() = rows(0.0);
    w.port.positions_reads.store(0, SeqCst);
    w.engine.sync().await.unwrap();
    assert_eq!(w.port.positions_reads.load(SeqCst), 2);
    assert_eq!(w.notes("option_mismatch_changed"), 1);
    assert_eq!(option_halts(&w, Mode::Paper).len(), 1);
    w.engine.sync().await.unwrap();
    assert_eq!(w.port.positions_reads.load(SeqCst), 3);
    assert_eq!(w.notes("option_mismatch_changed"), 1);
}

#[tokio::test]
async fn a_read_back_pass_reads_the_positions_once_and_both_comparisons_use_it() {
    let w = world();
    hold_two(&w).await;
    w.store
        .insert_order(&store::NewOrder {
            strategy: "me".into(),
            mode: Mode::Paper,
            version: "v".into(),
            order_ref: "me-20261202-SPY-BUY".into(),
            parent_ref: None,
            session_day: "2026-12-02".into(),
            symbol: "SPY".into(),
            side: Side::Buy,
            shares: 1.0,
            order_type: "LMT".into(),
            limit_price: Some(100.0),
            stop_price: None,
            est_price: 100.0,
        })
        .unwrap();
    outside(&w, "UPDATE orders SET status = 'cancelled'");
    *w.port.positions_then.lock().unwrap() = Some(vec![]);
    w.port.positions_reads.store(0, SeqCst);
    w.engine.sync().await.unwrap();
    assert_eq!(w.port.positions_reads.load(SeqCst), 1, "one read");
    let others = w.engine.last_others();
    assert!(
        others.iter().any(|(s, w)| s == "SPY" && w.contains('2')),
        "{others:?}"
    );
    assert!(w.engine.last_option_compare().is_empty());
    assert!(option_halts(&w, Mode::Paper).is_empty());
}

#[tokio::test]
async fn an_option_halt_is_cleared_only_on_a_pass_that_is_not_moving() {
    let w = world();
    hold_two(&w).await;
    *w.port.positions.lock().unwrap() = rows(1.0);
    w.engine.sync().await.unwrap();
    assert_eq!(option_halts(&w, Mode::Paper).len(), 1);
    *w.port.positions.lock().unwrap() = rows(2.0);
    w.port.open_flip.store(true, SeqCst);
    let _ = w.engine.sync().await;
    assert_eq!(
        option_halts(&w, Mode::Paper).len(),
        1,
        "not on a moving pass"
    );
    w.port.open_flip.store(false, SeqCst);
    w.engine.sync().await.unwrap();
    assert!(option_halts(&w, Mode::Paper).is_empty());
}

#[tokio::test]
async fn a_new_option_difference_is_still_confirmed_on_two_sightings() {
    let w = world();
    hold_two(&w).await;
    *w.port.positions.lock().unwrap() = rows(1.0);
    *w.port.positions_then.lock().unwrap() = Some(rows(2.0));
    w.port.positions_reads.store(0, SeqCst);
    w.engine.sync().await.unwrap();
    assert_eq!(w.port.positions_reads.load(SeqCst), 2, "a second pass");
    assert!(option_halts(&w, Mode::Paper).is_empty());
    *w.port.positions.lock().unwrap() = rows(1.0);
    w.engine.sync().await.unwrap();
    assert_eq!(w.port.positions_reads.load(SeqCst), 4);
    assert_eq!(option_halts(&w, Mode::Paper).len(), 1);
    *w.port.positions.lock().unwrap() = rows(2.0);
    w.engine.sync().await.unwrap();
    assert!(option_halts(&w, Mode::Paper).is_empty());
    *w.port.positions.lock().unwrap() = rows(1.0);
    *w.port.positions_then.lock().unwrap() = Some(rows(2.0));
    w.port.positions_reads.store(0, SeqCst);
    w.engine.sync().await.unwrap();
    assert_eq!(w.port.positions_reads.load(SeqCst), 2);
    assert!(option_halts(&w, Mode::Paper).is_empty());
}

#[tokio::test]
async fn a_first_pass_difference_decides_nothing_and_a_failed_read_decides_nothing() {
    let w = world();
    hold_two(&w).await;
    w.port.positions_fail.store(true, SeqCst);
    w.port.positions.lock().unwrap().clear();
    assert!(w.engine.sync().await.is_err());
    assert!(option_halts(&w, Mode::Paper).is_empty());
    w.port.positions_fail.store(false, SeqCst);
    w.port.hold(2.0);
    w.engine.sync().await.unwrap();
    assert!(option_halts(&w, Mode::Paper).is_empty());
}

#[tokio::test]
async fn an_outside_contract_is_never_halted_on() {
    let w = world();
    let mut other = spy_contract();
    other.con_id = CON + 1;
    other.local_symbol = "SPY   261218C00610000".into();
    other.strike = 610.0;
    w.port.positions.lock().unwrap().push(PositionWithContract {
        position: BrokerPosition {
            symbol: "SPY".into(),
            shares: 5.0,
            average_cost: 100.0,
            sec_type: "OPT".into(),
            currency: "USD".into(),
        },
        contract: other.clone(),
    });
    w.engine.sync().await.unwrap();
    assert!(option_halts(&w, Mode::Paper).is_empty());
    assert!(w.engine.last_option_compare().is_empty());
    hold_two(&w).await;
    w.engine.sync().await.unwrap();
    assert!(option_halts(&w, Mode::Paper).is_empty());
    assert!(w.engine.last_option_compare().is_empty());
    assert_eq!(
        w.store
            .option_own(Mode::Paper, other.con_id as i64)
            .unwrap(),
        0.0
    );
}

#[tokio::test]
async fn a_halt_cleared_is_not_set_again_by_the_same_execution() {
    let w = world();
    let r = sent(&w.send(&buy(1, 3.0)).await);
    w.port
        .execs
        .lock()
        .unwrap()
        .push(exec(&r, "0050.01", Side::Buy, 1.0, 0.0, Some(0.65)));
    w.engine.sync().await.unwrap();
    let h = option_halts(&w, Mode::Paper);
    assert_eq!(h.len(), 1);
    assert_eq!(h[0].reason, "option_bad_price");
    let words = w
        .engine
        .option_checked(&w.key, CON as i64, "Jeszie")
        .await
        .unwrap();
    assert!(words.contains("0050.01"), "{words}");
    assert!(option_halts(&w, Mode::Paper).is_empty());
    w.engine.sync().await.unwrap();
    w.engine.sync().await.unwrap();
    assert!(option_halts(&w, Mode::Paper).is_empty());
    assert_eq!(changes(&w, "option_halt_checked").len(), 1, "in Changes");
}

#[tokio::test]
async fn a_fill_whose_commission_never_came_is_said_the_same_day_and_can_be_booked_by_hand() {
    let mut w = world();
    w.engine.commission_after = chrono::Duration::zero();
    let r = sent(&w.send(&buy(1, 3.0)).await);
    w.port.hold(1.0);
    w.port
        .execs
        .lock()
        .unwrap()
        .push(exec(&r, "0060.01", Side::Buy, 1.0, 2.95, None));
    w.port.open.lock().unwrap()[0].status = "Filled".into();
    w.engine.sync().await.unwrap();
    assert!(
        option_halts(&w, Mode::Paper).is_empty(),
        "waiting is not a difference"
    );
    w.engine.sync().await.unwrap();
    assert_eq!(w.notes("option_commission_missing"), 1);
    assert_eq!(said(&w, "has had no commission from IBKR"), 1);
    assert_eq!(w.held(), 0.0);
    let m = |id: Option<&str>, price: f64| engine::options::OptionMissedFill {
        order_ref: r.clone(),
        contracts: 1.0,
        price,
        commission: 0.65,
        filled_at: "2026-12-02T15:00:00Z".into(),
        exec_id: id.map(str::to_string),
    };
    let e = w
        .engine
        .book_missed_option_fill(&w.key, &m(None, 2.95), "Jeszie")
        .await
        .unwrap_err();
    assert!(
        format!("{e:#}").contains("book that one, by its id"),
        "{e:#}"
    );
    let e = w
        .engine
        .book_missed_option_fill(&w.key, &m(Some("0060.01"), 2.90), "Jeszie")
        .await
        .unwrap_err();
    assert!(format!("{e:#}").contains("book it as listed"), "{e:#}");
    let words = w
        .engine
        .book_missed_option_fill(&w.key, &m(Some("0060.01"), 2.95), "Jeszie")
        .await
        .unwrap();
    assert!(words.contains("0060.01"), "{words}");
    assert_eq!(w.held(), 1.0);
    assert!((w.cash() - (10000.0 - 295.0 - 0.65)).abs() < 1e-6);
    assert_eq!(changes(&w, store::OPTION_MISSED_FILL).len(), 1);
    w.port.execs.lock().unwrap()[0].execution.commission = Some(0.65);
    w.engine.sync().await.unwrap();
    assert_eq!(w.held(), 1.0);
    assert_eq!(w.store.option_fills(Mode::Paper, &r).unwrap().len(), 1);
    assert!(option_halts(&w, Mode::Paper).is_empty());
}

#[tokio::test]
async fn a_hand_booked_commission_is_bounded_by_the_doors_own_cap() {
    use engine::options::option_commission_cap;
    assert_eq!(option_commission_cap(1.0), 20.0);
    assert_eq!(option_commission_cap(3.0), 40.0);
    for (c, goes) in [(20.0, true), (20.01, false)] {
        let w = world();
        *w.port.commission.lock().unwrap() = Some(Some(c));
        let o = w.send(&buy(1, 3.0)).await;
        assert_eq!(matches!(o, Outcome::Sent { .. }), goes, "{c}");
    }
    let w = world();
    let r = sent(&w.send(&buy(1, 3.0)).await);
    w.port.open.lock().unwrap()[0].status = "Cancelled".into();
    w.port.hold(1.0);
    let m = |commission: f64| engine::options::OptionMissedFill {
        order_ref: r.clone(),
        contracts: 1.0,
        price: 3.0,
        commission,
        filled_at: "2026-12-02T15:00:00Z".into(),
        exec_id: None,
    };
    let e = w
        .engine
        .book_missed_option_fill(&w.key, &m(20.01), "Jeszie")
        .await
        .unwrap_err();
    assert!(format!("{e:#}").contains("($20.00)"), "{e:#}");
    w.engine
        .book_missed_option_fill(&w.key, &m(20.0), "Jeszie")
        .await
        .unwrap();
    assert!((w.cash() - (10000.0 - 300.0 - 20.0)).abs() < 1e-6);
}

#[tokio::test]
async fn missed_fill_option_is_bounded_by_the_limit_the_commission_and_the_gap() {
    let w = world();
    let r = sent(&w.send(&buy(2, 3.0)).await);
    let m = |n: f64, price: f64, commission: f64| engine::options::OptionMissedFill {
        order_ref: r.clone(),
        contracts: n,
        price,
        commission,
        filled_at: "2026-12-02T15:00:00Z".into(),
        exec_id: None,
    };
    let e = w
        .engine
        .book_missed_option_fill(&w.key, &m(1.0, 3.0, 0.65), "J")
        .await
        .unwrap_err();
    assert!(format!("{e:#}").contains("still working"), "{e:#}");
    w.port.open.lock().unwrap()[0].status = "Cancelled".into();
    for (n, price, c, words) in [
        (1.0, 3.05, 0.65, "outside the order's limit"),
        (1.0, 3.0, 25.0, "$10 plus $10 a contract"),
        (3.0, 3.0, 1.0, "more than the order"),
        (1.0, 3.0, 0.65, "no gap"),
    ] {
        let e = w
            .engine
            .book_missed_option_fill(&w.key, &m(n, price, c), "J")
            .await
            .unwrap_err();
        assert!(format!("{e:#}").contains(words), "{words}: {e:#}");
    }
    assert_eq!(w.held(), 0.0);
    w.port.hold(1.0);
    let words = w
        .engine
        .book_missed_option_fill(&w.key, &m(1.0, 2.9, 0.65), "J")
        .await
        .unwrap();
    assert!(words.contains("manual-"), "{words}");
    assert_eq!(w.held(), 1.0);
    let id = format!("manual-{r}-1");
    let line = w
        .engine
        .take_back_missed_option_fill(&w.key, &id, "J")
        .await
        .unwrap();
    assert!(line.contains("taken back"), "{line}");
    assert_eq!(w.held(), 0.0);
    assert!((w.cash() - 10000.0).abs() < 1e-6);
    assert!(w.store.option_fills(Mode::Paper, &r).unwrap().is_empty());
    assert!(
        w.engine
            .take_back_missed_option_fill(&w.key, &id, "J")
            .await
            .is_err(),
        "once"
    );
}

fn engine_at(w: &World, d: NaiveDate, h: u32, m: u32) -> Engine<Arc<Port>, Arc<FakeMessenger>> {
    let settings = Settings::load(w.dir.path()).unwrap();
    let at = calendar::ny_time(d, h, m);
    let mut e = Engine::new(
        &settings,
        &settings.live_switch(),
        w.store.clone(),
        w.port.clone(),
        w.msgs.clone(),
        Arc::new(move || at),
    )
    .unwrap();
    e.confirm_after = std::time::Duration::ZERO;
    e.gone_after = chrono::Duration::zero();
    e
}

#[tokio::test]
async fn an_order_called_filled_the_day_after_asks_for_the_confirming_pass() {
    let w = world();
    let r = sent(&w.send(&buy(1, 3.0)).await);
    w.port.open.lock().unwrap()[0].status = "Filled".into();
    w.port.hold(1.0);
    let late = engine_at(&w, NaiveDate::from_ymd_opt(2026, 12, 3).unwrap(), 10, 0);
    w.port.positions_reads.store(0, SeqCst);
    late.sync().await.unwrap();
    assert_eq!(
        w.port.positions_reads.load(SeqCst),
        2,
        "the confirming pass"
    );
    let n = w.store.notes("option_fill_not_readable", Some(&r)).unwrap();
    assert_eq!(n.len(), 1, "said");
    assert_eq!(said(&w, "it cannot be booked from the API"), 1);
    assert_eq!(option_halts(&w, Mode::Paper).len(), 1);
    late.sync().await.unwrap();
    late.sync().await.unwrap();
    assert_eq!(w.port.positions_reads.load(SeqCst), 4);
    assert_eq!(said(&w, "it cannot be booked from the API"), 1);
    assert_eq!(
        option_halts(&w, Mode::Paper).len(),
        1,
        "never cleared on a first pass"
    );
    assert_eq!(
        w.store.option_tied_buy_value("me", Mode::Paper).unwrap(),
        300.0
    );
}

#[tokio::test]
async fn a_gone_buy_keeps_its_tie_on_the_following_days() {
    let next = NaiveDate::from_ymd_opt(2026, 12, 3).unwrap();
    for broker in [1.0, 0.0] {
        let w = world();
        let r = sent(&w.send(&buy(1, 3.0)).await);
        w.port.open.lock().unwrap().clear();
        w.store
            .update_option_order(Mode::Paper, &r, "gone", None, "test")
            .unwrap();
        w.port.hold(broker);
        let late = engine_at(&w, next, 10, 0);
        assert_eq!(
            w.store.option_tied_buy_value("me", Mode::Paper).unwrap(),
            300.0,
            "no day boundary frees it"
        );
        late.sync().await.unwrap();
        let status = w
            .store
            .option_order_by_ref(Mode::Paper, &r)
            .unwrap()
            .unwrap()
            .status;
        if broker > 0.0 {
            assert_eq!(status, "gone");
            assert_eq!(
                w.store.option_tied_buy_value("me", Mode::Paper).unwrap(),
                300.0
            );
            assert_eq!(option_halts(&w, Mode::Paper).len(), 1);
        } else {
            assert_eq!(status, "cancelled");
            assert_eq!(
                w.store.option_tied_buy_value("me", Mode::Paper).unwrap(),
                0.0
            );
            assert_eq!(w.notes("option_gone_unfilled"), 1);
        }
    }
}

#[tokio::test]
async fn a_real_execution_after_a_hand_booked_fill_is_not_booked_again() {
    let w = world();
    let r = sent(&w.send(&buy(1, 3.0)).await);
    w.port.open.lock().unwrap()[0].status = "Cancelled".into();
    w.port.hold(1.0);
    w.engine
        .book_missed_option_fill(
            &w.key,
            &engine::options::OptionMissedFill {
                order_ref: r.clone(),
                contracts: 1.0,
                price: 2.9,
                commission: 0.65,
                filled_at: "2026-12-02T15:00:00Z".into(),
                exec_id: None,
            },
            "Jeszie",
        )
        .await
        .unwrap();
    assert_eq!(w.held(), 1.0);
    let cash = w.cash();
    w.port
        .execs
        .lock()
        .unwrap()
        .push(exec(&r, "0095.01", Side::Buy, 1.0, 2.95, Some(0.65)));
    w.engine.sync().await.unwrap();
    w.engine.sync().await.unwrap();
    assert_eq!(w.held(), 1.0, "not booked twice");
    assert!((w.cash() - cash).abs() < 1e-9, "cash taken once");
    let h = option_halts(&w, Mode::Paper);
    assert_eq!(h.len(), 1, "{h:?}");
    assert_eq!(h[0].reason, "option_hand_and_real");
    let manual = format!("manual-{r}-1");
    assert!(
        h[0].detail.contains("0095.01") && h[0].detail.contains(&manual),
        "both shown: {}",
        h[0].detail
    );
    assert_eq!(said(&w, "the order carries"), 1);
    w.engine
        .take_back_missed_option_fill(&w.key, &manual, "Jeszie")
        .await
        .unwrap();
    w.engine.sync().await.unwrap();
    assert_eq!(w.held(), 1.0);
    let fills = w.store.option_fills(Mode::Paper, &r).unwrap();
    assert_eq!(fills.len(), 1);
    assert_eq!(fills[0].exec_id, "0095.01");
    assert!((w.cash() - (10000.0 - 295.0 - 0.65)).abs() < 1e-6);
    w.engine
        .option_checked(&w.key, CON as i64, "Jeszie")
        .await
        .unwrap();
    assert!(option_halts(&w, Mode::Paper).is_empty());
}

fn missed(r: &str, n: f64, price: f64) -> engine::options::OptionMissedFill {
    engine::options::OptionMissedFill {
        order_ref: r.into(),
        contracts: n,
        price,
        commission: 0.65,
        filled_at: "2026-12-02T15:00:00Z".into(),
        exec_id: None,
    }
}

#[tokio::test]
async fn a_real_execution_after_a_hand_booked_part_of_a_larger_order_is_not_booked_again() {
    let w = world();
    let r = sent(&w.send(&buy(3, 3.0)).await);
    w.port.open.lock().unwrap()[0].status = "Cancelled".into();
    w.port.hold(1.0);
    w.engine
        .book_missed_option_fill(&w.key, &missed(&r, 1.0, 2.9), "Jeszie")
        .await
        .unwrap();
    let cash = w.cash();
    w.port
        .execs
        .lock()
        .unwrap()
        .push(exec(&r, "0096.01", Side::Buy, 1.0, 2.95, Some(0.65)));
    w.engine.sync().await.unwrap();
    w.engine.sync().await.unwrap();
    assert_eq!(w.held(), 1.0, "not booked beside it");
    assert!((w.cash() - cash).abs() < 1e-9, "cash taken once");
    let h = option_halts(&w, Mode::Paper);
    assert_eq!(h.len(), 1, "{h:?}");
    assert_eq!(h[0].reason, "option_hand_and_real");
    let manual = format!("manual-{r}-1");
    assert!(
        h[0].detail.contains("0096.01") && h[0].detail.contains(&manual),
        "both shown: {}",
        h[0].detail
    );
    assert_eq!(said(&w, "the order carries"), 1);
    let e = w
        .engine
        .option_checked(&w.key, CON as i64, "Jeszie")
        .await
        .unwrap_err()
        .to_string();
    assert!(e.contains("Swap"), "{e}");
    w.port.execs.lock().unwrap().clear();
    let late = engine_at(
        &w,
        chrono::Utc::now().date_naive() + chrono::Days::new(7),
        10,
        0,
    );
    let e = late
        .take_back_missed_option_fill(&w.key, &manual, "Jeszie")
        .await
        .unwrap_err()
        .to_string();
    assert!(e.contains("Swap"), "{e}");
    let line = late
        .swap_hand_fill(&w.key, &manual, "0096.01", "Jeszie")
        .await
        .unwrap();
    assert!(line.contains("0096.01"), "{line}");
    assert_eq!(w.held(), 1.0, "counted once");
    assert!(
        (w.cash() - (10000.0 - 295.0 - 0.65)).abs() < 1e-6,
        "IBKR's numbers: {}",
        w.cash()
    );
    let fills = w.store.option_fills(Mode::Paper, &r).unwrap();
    assert_eq!(fills.len(), 1);
    assert_eq!(fills[0].exec_id, "0096.01");
    assert!(option_halts(&w, Mode::Paper).is_empty());
    assert_eq!(changes(&w, "option_hand_fill_swapped").len(), 1);
    assert!(
        late.swap_hand_fill(&w.key, &manual, "0096.01", "J")
            .await
            .is_err()
    );
    late.sync().await.unwrap();
    assert!(option_halts(&w, Mode::Paper).is_empty());
    assert_eq!(w.held(), 1.0);
}

#[tokio::test]
async fn a_real_sale_after_a_hand_booked_sale_is_swapped_at_ibkrs_numbers() {
    let w = world();
    hold_two(&w).await;
    let cash0 = w.cash();
    let r = sent(&w.send(&sell(2, 3.0)).await);
    w.port.open.lock().unwrap()[0].status = "Cancelled".into();
    w.port.positions.lock().unwrap().clear();
    w.port.hold(1.0);
    w.engine
        .book_missed_option_fill(&w.key, &missed(&r, 1.0, 3.1), "Jeszie")
        .await
        .unwrap();
    assert_eq!(w.held(), 1.0);
    w.port
        .execs
        .lock()
        .unwrap()
        .push(exec(&r, "0097.01", Side::Sell, 1.0, 3.2, Some(0.7)));
    w.engine.sync().await.unwrap();
    w.engine.sync().await.unwrap();
    assert_eq!(w.held(), 1.0, "not sold twice");
    assert_eq!(
        option_halts(&w, Mode::Paper)[0].reason,
        "option_hand_and_real"
    );
    let manual = format!("manual-{r}-1");
    w.engine
        .swap_hand_fill(&w.key, &manual, "0097.01", "Jeszie")
        .await
        .unwrap();
    assert_eq!(w.held(), 1.0);
    assert!(
        (w.cash() - (cash0 + 320.0 - 0.7)).abs() < 1e-6,
        "{}",
        w.cash()
    );
    let p = w.store.option_positions("me", Mode::Paper).unwrap();
    assert!((p[0].avg_premium - 3.0).abs() < 1e-9);
    assert!(option_halts(&w, Mode::Paper).is_empty());
}

#[tokio::test]
async fn another_fill_of_the_order_is_booked_beside_the_hand_booked_one() {
    let w = world();
    let r = sent(&w.send(&buy(3, 3.0)).await);
    w.port.open.lock().unwrap()[0].status = "Cancelled".into();
    w.port.hold(1.0);
    w.engine
        .book_missed_option_fill(&w.key, &missed(&r, 1.0, 2.9), "Jeszie")
        .await
        .unwrap();
    w.port.positions.lock().unwrap().clear();
    w.port.hold(2.0);
    w.port
        .execs
        .lock()
        .unwrap()
        .push(exec(&r, "0098.01", Side::Buy, 1.0, 2.95, Some(0.65)));
    w.engine.sync().await.unwrap();
    assert_eq!(w.held(), 1.0);
    assert!(
        option_halts(&w, Mode::Paper)
            .iter()
            .any(|h| h.reason == "option_hand_and_real")
    );
    let cash = w.cash();
    w.port.positions.lock().unwrap().clear();
    w.port.hold(1.0);
    let e = w
        .engine
        .book_beside_hand_fill(&w.key, "0098.01", "Jeszie")
        .await
        .unwrap_err()
        .to_string();
    assert!(e.contains("Swap"), "{e}");
    assert_eq!(w.held(), 1.0);
    w.port.positions.lock().unwrap().clear();
    w.port.hold(2.0);
    w.engine
        .book_beside_hand_fill(&w.key, "0098.01", "Jeszie")
        .await
        .unwrap();
    assert_eq!(w.held(), 2.0);
    assert!((w.cash() - (cash - 295.0 - 0.65)).abs() < 1e-6);
    assert_eq!(changes(&w, "option_hand_fill_beside").len(), 1);
    w.engine.sync().await.unwrap();
    assert!(option_halts(&w, Mode::Paper).is_empty());
    let cash = w.cash();
    let e = w
        .store
        .swap_hand_fill(
            Mode::Paper,
            "0098.01",
            &store::OptionFill {
                mode: Mode::Paper,
                order_ref: r.clone(),
                exec_id: "0099.01".into(),
                con_id: CON as i64,
                side: Side::Buy,
                contracts: 1.0,
                price: 2.0,
                commission: 0.65,
                filled_at: "x".into(),
            },
            "test",
            "test",
        )
        .unwrap_err()
        .to_string();
    assert!(e.contains("not a fill booked by hand"), "{e}");
    assert_eq!(w.held(), 2.0);
    assert!((w.cash() - cash).abs() < 1e-9);
    assert_eq!(w.store.option_fills(Mode::Paper, &r).unwrap().len(), 2);
}

fn next_day() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, 3).unwrap()
}

#[tokio::test]
async fn a_gone_buy_the_program_calls_cancelled_is_said_on_telegram() {
    let w = world();
    let r = gone_buy(&w, false).await;
    let late = engine_at(&w, next_day(), 10, 0);
    late.sync().await.unwrap();
    late.sync().await.unwrap();
    assert_eq!(status(&w, &r), "cancelled");
    assert_eq!(said(&w, "the book holds neither trade"), 1, "once");
}

async fn gone_buy(w: &World, tick: bool) -> String {
    let r = sent(&w.send_with(&buy(1, 3.0), tick, false).await);
    w.port.open.lock().unwrap().clear();
    w.store
        .update_option_order(Mode::Paper, &r, "gone", None, "test")
        .unwrap();
    r
}

fn status(w: &World, r: &str) -> String {
    w.store
        .option_order_by_ref(Mode::Paper, r)
        .unwrap()
        .unwrap()
        .status
}

#[tokio::test]
async fn a_gone_buy_beside_contracts_of_jeszies_own_ends_on_their_word() {
    let w = world();
    w.port.hold(1.0);
    let r = gone_buy(&w, true).await;
    assert_eq!(w.store.option_own(Mode::Paper, CON as i64).unwrap(), 1.0);
    let late = engine_at(&w, next_day(), 10, 0);
    late.sync().await.unwrap();
    assert_eq!(status(&w, &r), "gone", "the program cannot tell");
    assert_eq!(
        w.store.option_tied_buy_value("me", Mode::Paper).unwrap(),
        300.0
    );
    assert_eq!(
        w.store.option_tied_buys("me", Mode::Paper).unwrap(),
        vec![(r.clone(), "gone".to_string(), 300.0)]
    );
    let behind = format!("{r} gone $300.00");
    outside(
        &w,
        "UPDATE books SET cash = 600.5 WHERE strategy = 'me' AND mode = 'paper'",
    );
    match late.preview_option(&w.key, &buy(1, 3.0)).await.unwrap() {
        OptionPreviewed::Refused { reason, detail } => {
            assert_eq!(reason, SkipReason::NoMoney);
            assert!(
                detail.contains("with IBKR's commission") && detail.contains(&behind),
                "{detail}"
            );
        }
        p => panic!("{p:?}"),
    }
    outside(
        &w,
        "UPDATE books SET cash = 400 WHERE strategy = 'me' AND mode = 'paper'",
    );
    match late.preview_option(&w.key, &buy(1, 3.0)).await.unwrap() {
        OptionPreviewed::Refused { reason, detail } => {
            assert_eq!(reason, SkipReason::NoMoney);
            assert!(detail.contains(&behind), "{detail}");
        }
        p => panic!("{p:?}"),
    }
    match late
        .submit_own(&w.key, &me_stock_buy(2), false)
        .await
        .unwrap()
    {
        Outcome::Skipped { reason, detail, .. } => {
            assert_eq!(reason, SkipReason::NoMoney);
            assert!(detail.contains(&behind), "{detail}");
        }
        other => panic!("{other:?}"),
    }
    let words = late
        .option_did_not_fill(&w.key, &r, "Jeszie")
        .await
        .unwrap();
    assert!(words.contains("did not fill"), "{words}");
    assert_eq!(status(&w, &r), "cancelled");
    assert_eq!(
        w.store.option_tied_buy_value("me", Mode::Paper).unwrap(),
        0.0
    );
    assert_eq!(changes(&w, "option_did_not_fill").len(), 1);
    assert_eq!(w.store.option_own(Mode::Paper, CON as i64).unwrap(), 1.0);
}

#[tokio::test]
async fn a_gone_buy_of_an_expired_contract_ends_on_jeszies_word() {
    let w = world();
    let r = gone_buy(&w, false).await;
    let late = engine_at(&w, NaiveDate::from_ymd_opt(2026, 12, 21).unwrap(), 10, 0);
    late.sync().await.unwrap();
    assert_eq!(status(&w, &r), "gone");
    assert_eq!(
        w.store.option_tied_buy_value("me", Mode::Paper).unwrap(),
        300.0
    );
    late.option_did_not_fill(&w.key, &r, "Jeszie")
        .await
        .unwrap();
    assert_eq!(status(&w, &r), "cancelled");
    assert_eq!(
        w.store.option_tied_buy_value("me", Mode::Paper).unwrap(),
        0.0
    );
}

#[tokio::test]
async fn jeszies_word_is_refused_while_another_order_may_hide_the_fill_in_the_count() {
    let w = world();
    hold_two(&w).await;
    let a = gone_buy(&w, true).await;
    let s = sent(&w.send_with(&sell(1, 3.0), true, false).await);
    w.port.open.lock().unwrap().clear();
    w.store
        .update_option_order(Mode::Paper, &s, "filled", None, "test")
        .unwrap();
    let late = engine_at(&w, next_day(), 10, 0);
    let e = late
        .option_did_not_fill(&w.key, &a, "Jeszie")
        .await
        .unwrap_err()
        .to_string();
    assert!(e.contains(&s) && e.contains("may hide"), "{e}");
    w.store
        .update_option_order(Mode::Paper, &s, "cancelled", None, "test")
        .unwrap();
    w.port
        .execs
        .lock()
        .unwrap()
        .push(exec(&s, "0100.01", Side::Sell, 1.0, 3.0, None));
    let e = late
        .option_did_not_fill(&w.key, &a, "Jeszie")
        .await
        .unwrap_err()
        .to_string();
    assert!(e.contains("0100.01"), "{e}");
    assert_eq!(status(&w, &a), "gone");
    assert_eq!(
        w.store.option_tied_buy_value("me", Mode::Paper).unwrap(),
        300.0
    );
}

#[tokio::test]
async fn jeszies_word_that_a_buy_did_not_fill_is_refused_when_the_count_shows_it() {
    let w = world();
    let r = gone_buy(&w, false).await;
    w.port.hold(1.0);
    let e = w
        .engine
        .option_did_not_fill(&w.key, &r, "Jeszie")
        .await
        .unwrap_err()
        .to_string();
    assert!(e.contains("after that session's close"), "{e}");
    let late = engine_at(&w, next_day(), 10, 0);
    let e = late
        .option_did_not_fill(&w.key, &r, "Jeszie")
        .await
        .unwrap_err()
        .to_string();
    assert!(e.contains("may be this buy"), "{e}");
    assert_eq!(status(&w, &r), "gone");
    assert_eq!(
        w.store.option_tied_buy_value("me", Mode::Paper).unwrap(),
        300.0
    );
}

#[tokio::test]
async fn missed_fill_option_moves_contracts_out_of_the_own_count() {
    let w = world();
    let r1 = sent(&w.send(&buy(1, 3.0)).await);
    w.store
        .update_option_order(Mode::Paper, &r1, "gone", None, "test")
        .unwrap();
    w.port.open.lock().unwrap().clear();
    w.port.hold(1.0);
    sent(&w.send_with(&buy(1, 3.0), true, false).await);
    assert_eq!(w.store.option_own(Mode::Paper, CON as i64).unwrap(), 1.0);
    w.port.open.lock().unwrap().retain(|o| o.order_ref != r1);
    let words = w
        .engine
        .book_missed_option_fill(
            &w.key,
            &engine::options::OptionMissedFill {
                order_ref: r1.clone(),
                contracts: 1.0,
                price: 3.0,
                commission: 0.65,
                filled_at: "2026-12-01T15:00:00Z".into(),
                exec_id: None,
            },
            "Jeszie",
        )
        .await
        .unwrap();
    assert!(words.contains("moved out of yours"), "{words}");
    assert_eq!(w.store.option_own(Mode::Paper, CON as i64).unwrap(), 0.0);
    assert_eq!(w.held(), 1.0);
    let rows = w.store.option_adjustments(Mode::Paper).unwrap();
    let mine: Vec<_> = rows
        .iter()
        .filter(|r| r["reason"].as_str().unwrap().starts_with("missed_fill:"))
        .collect();
    assert_eq!(mine.len(), 2, "position and own, one batch");
    assert_eq!(mine[0]["batch"], mine[1]["batch"]);
    assert!(w.engine.undo_option_adjustment(&w.key, "J").await.is_err());
    let id = format!("manual-{r1}-1");
    w.engine
        .take_back_missed_option_fill(&w.key, &id, "J")
        .await
        .unwrap();
    assert_eq!(w.store.option_own(Mode::Paper, CON as i64).unwrap(), 1.0);
    assert_eq!(w.held(), 0.0);
    assert_eq!(
        w.store
            .option_order_by_ref(Mode::Paper, &r1)
            .unwrap()
            .unwrap()
            .status,
        "gone"
    );
}

#[tokio::test]
async fn the_own_count_is_written_only_once_the_order_has_its_row() {
    let w = world();
    w.port.hold(2.0);
    let r = sent(&w.send_with(&buy(1, 3.0), true, false).await);
    assert_eq!(w.store.option_own(Mode::Paper, CON as i64).unwrap(), 2.0);
    let adj = &w.store.option_adjustments(Mode::Paper).unwrap()[0];
    assert!(adj["words"].as_str().unwrap().contains(&r));
    let row = store::NewOptionOrder {
        strategy: "me".into(),
        mode: Mode::Paper,
        version: "v".into(),
        order_ref: r.clone(),
        session_day: day().to_string(),
        contract: store::OptionContract {
            con_id: CON as i64,
            underlying: "SPY".into(),
            expiry: "2026-12-18".into(),
            strike: 600.0,
            right: "C".into(),
            multiplier: 100.0,
            local_symbol: "SPY   261218C00600000".into(),
            trading_class: "SPY".into(),
        },
        side: Side::Buy,
        contracts: 1.0,
        limit_price: 3.0,
    };
    let own = store::OwnWrite {
        before: 2.0,
        after: 5.0,
        words: "x".into(),
    };
    assert_eq!(
        w.store
            .insert_option_order_with_own(&row, Some(&own), "t")
            .unwrap(),
        store::OptionInsert::Duplicate
    );
    assert_eq!(w.store.option_own(Mode::Paper, CON as i64).unwrap(), 2.0);
    let other = store::NewOptionOrder {
        order_ref: format!("{r}-x"),
        ..row
    };
    let moved = store::OwnWrite { before: 1.0, ..own };
    assert!(
        w.store
            .insert_option_order_with_own(&other, Some(&moved), "t")
            .is_err()
    );
    assert!(
        w.store
            .option_order_by_ref(Mode::Paper, &other.order_ref)
            .unwrap()
            .is_none(),
        "no row without its own count"
    );
    assert_eq!(w.store.option_own(Mode::Paper, CON as i64).unwrap(), 2.0);
}

#[tokio::test]
async fn a_corrected_execution_is_shown_with_both_versions_and_one_way_out() {
    let w = world();
    let r = sent(&w.send(&buy(1, 3.0)).await);
    w.port.hold(1.0);
    w.port.execs.lock().unwrap().push(exec(
        &r,
        "0000e1a2.0070.01.01",
        Side::Buy,
        1.0,
        3.0,
        Some(0.65),
    ));
    w.port.open.lock().unwrap()[0].status = "Filled".into();
    w.engine.sync().await.unwrap();
    assert_eq!(w.held(), 1.0);
    w.port.execs.lock().unwrap().push(exec(
        &r,
        "0000e1a2.0070.01.02",
        Side::Buy,
        1.0,
        2.98,
        Some(0.65),
    ));
    w.engine.sync().await.unwrap();
    let h = option_halts(&w, Mode::Paper);
    assert_eq!(h.len(), 1);
    assert_eq!(h[0].reason, "option_corrected_fill");
    let d = &h[0].detail;
    assert!(
        d.contains("0000e1a2.0070.01.02") && d.contains("2.98"),
        "the correction: {d}"
    );
    assert!(
        d.contains("0000e1a2.0070.01.01") && d.contains("at 3,"),
        "as booked: {d}"
    );
    assert!(d.contains("then Checked"), "the way out: {d}");
    assert_eq!(w.held(), 1.0, "not booked twice");
    w.engine
        .option_checked(&w.key, CON as i64, "Jeszie")
        .await
        .unwrap();
    w.engine.sync().await.unwrap();
    assert!(option_halts(&w, Mode::Paper).is_empty());
    assert_eq!(w.held(), 1.0);
}

#[tokio::test]
async fn an_option_execution_under_a_stock_reference_is_never_counted_as_pending_shares() {
    let w = world();
    w.port.plain_all.store(true, SeqCst);
    let stock_ref = "me-20261202-SPY-BUY";
    w.store
        .insert_order(&store::NewOrder {
            strategy: "me".into(),
            mode: Mode::Paper,
            version: "v".into(),
            order_ref: stock_ref.into(),
            parent_ref: None,
            session_day: "2026-12-02".into(),
            symbol: "SPY".into(),
            side: Side::Buy,
            shares: 1.0,
            order_type: "LMT".into(),
            limit_price: Some(100.0),
            stop_price: None,
            est_price: 100.0,
        })
        .unwrap();
    w.port
        .execs
        .lock()
        .unwrap()
        .push(exec(stock_ref, "0080.01", Side::Buy, 1.0, 3.0, None));
    w.engine.sync().await.unwrap();
    assert!(
        !w.engine
            .last_reconcile()
            .iter()
            .any(|m| m.starts_with("SPY:")),
        "{:?}",
        w.engine.last_reconcile()
    );
    assert!(w.store.halts(None, Mode::Paper).unwrap().is_empty());
    assert!(option_halts(&w, Mode::Paper).is_empty());
    let n = w.store.notes("option_unbooked_fill", None).unwrap();
    assert_eq!(n.len(), 1);
    assert!(n[0].text.contains("stock order reference"), "{}", n[0].text);
    assert_eq!(w.store.position("me", Mode::Paper, "SPY").unwrap(), 0.0);
}

#[tokio::test]
async fn the_option_comparison_refuses_a_contract_listed_twice() {
    let w = world();
    hold_two(&w).await;
    w.port.positions.lock().unwrap().clear();
    w.port.hold(2.0);
    w.port.hold(1.0);
    w.engine.sync().await.unwrap();
    assert!(option_halts(&w, Mode::Paper).is_empty(), "decides nothing");
    let c = w.engine.last_option_compare();
    assert!(c.iter().any(|m| m.contains("on 2 rows")), "{c:?}");
    assert_eq!(w.notes("option_listed_twice"), 1);
}

#[tokio::test]
async fn an_expired_contract_still_held_is_said_and_halts_nothing() {
    let w = world();
    hold_two(&w).await;
    w.port.positions.lock().unwrap().clear();
    let settings = Settings::load(w.dir.path()).unwrap();
    let at = calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 21).unwrap(), 10, 0);
    let mut late = Engine::new(
        &settings,
        &settings.live_switch(),
        w.store.clone(),
        w.port.clone(),
        w.msgs.clone(),
        Arc::new(move || at),
    )
    .unwrap();
    late.confirm_after = std::time::Duration::ZERO;
    late.gone_after = chrono::Duration::zero();
    late.sync().await.unwrap();
    late.sync().await.unwrap();
    assert!(option_halts(&w, Mode::Paper).is_empty());
    let c = late.last_option_compare();
    assert!(
        c.iter()
            .any(|m| m.contains("expired on 2026-12-18: waits for the expiry step")),
        "{c:?}"
    );
    assert_eq!(w.notes("option_expired"), 1);
}

#[tokio::test]
async fn my_trade_option_makes_the_difference_yours_with_undo() {
    let w = world();
    hold_two(&w).await;
    let e = w
        .engine
        .my_trade_option(&w.key, CON as i64, "Jeszie")
        .await
        .unwrap_err();
    assert!(format!("{e:#}").contains("no halt"), "{e:#}");
    w.port.positions.lock().unwrap().clear();
    w.port.hold(3.0);
    w.engine.sync().await.unwrap();
    assert_eq!(option_halts(&w, Mode::Paper).len(), 1);
    let words = w
        .engine
        .my_trade_option(&w.key, CON as i64, "Jeszie")
        .await
        .unwrap();
    assert!(words.contains("yours 0 -> 1"), "{words}");
    assert_eq!(w.store.option_own(Mode::Paper, CON as i64).unwrap(), 1.0);
    assert!(option_halts(&w, Mode::Paper).is_empty(), "the counts agree");
    assert_eq!(w.held(), 2.0, "the book is not touched");
    w.engine
        .undo_option_adjustment(&w.key, "Jeszie")
        .await
        .unwrap();
    assert_eq!(w.store.option_own(Mode::Paper, CON as i64).unwrap(), 0.0);
    assert_eq!(option_halts(&w, Mode::Paper).len(), 1);
    w.port.positions.lock().unwrap().clear();
    w.port.hold(1.0);
    w.engine.sync().await.unwrap();
    let e = w
        .engine
        .my_trade_option(&w.key, CON as i64, "Jeszie")
        .await
        .unwrap_err();
    assert!(format!("{e:#}").contains("fewer than the book"), "{e:#}");
    assert_eq!(w.store.option_own(Mode::Paper, CON as i64).unwrap(), 0.0);
}

#[tokio::test]
async fn a_waiting_me_switch_counts_options() {
    let w = world();
    hold_two(&w).await;
    let words = w.engine.request_mode("me", Mode::Live, "test").unwrap();
    assert!(
        words.contains("once its paper book holds nothing"),
        "{words}"
    );
    assert!(words.contains("contracts"), "{words}");
    assert!(w.engine.waiting_switches().unwrap().contains_key("me"));
    assert_eq!(w.engine.strategy_mode("me").unwrap(), Mode::Paper);
    let w = world();
    sent(&w.send(&buy(1, 3.0)).await);
    let words = w.engine.request_mode("me", Mode::Live, "test").unwrap();
    assert!(
        words.contains("once its paper book holds nothing"),
        "{words}"
    );
    let w = world();
    let r = sent(&w.send(&buy(1, 3.0)).await);
    w.store
        .update_option_order(Mode::Paper, &r, "cancelled", None, "")
        .unwrap();
    assert!(w.engine.asks_broker_first("me", Mode::Paper).unwrap());
    let words = w.engine.request_mode("me", Mode::Live, "test").unwrap();
    assert!(words.contains("the broker agrees"), "{words}");
    assert_eq!(w.engine.strategy_mode("me").unwrap(), Mode::Paper);
}

async fn hand_and_held_back(w: &World, id: &str, price: f64, commission: f64) -> (String, String) {
    let r = sent(&w.send_with(&buy(3, 3.0), true, false).await);
    for o in w.port.open.lock().unwrap().iter_mut() {
        if o.order_ref == r {
            o.status = "Cancelled".into();
        }
    }
    w.port.hold(1.0);
    w.engine
        .book_missed_option_fill(&w.key, &missed(&r, 1.0, 2.9), "Jeszie")
        .await
        .unwrap();
    w.port
        .execs
        .lock()
        .unwrap()
        .push(exec(&r, id, Side::Buy, 1.0, price, Some(commission)));
    w.engine.sync().await.unwrap();
    w.engine.sync().await.unwrap();
    assert!(
        option_halts(w, Mode::Paper)
            .iter()
            .any(|h| h.reason == "option_hand_and_real"),
        "held back"
    );
    let manual = format!("manual-{r}-1");
    (r, manual)
}

fn broker_holds(w: &World, n: f64) {
    w.port.positions.lock().unwrap().clear();
    w.port.hold(n);
}

#[tokio::test]
async fn book_beside_is_refused_while_another_order_may_explain_the_count() {
    let w = world();
    let b = sent(&w.send(&buy(1, 3.0)).await);
    let (r, _) = hand_and_held_back(&w, "0110.01", 2.95, 0.65).await;
    broker_holds(&w, 2.0);
    let cash = w.cash();
    let e = w
        .engine
        .book_beside_hand_fill(&w.key, "0110.01", "Jeszie")
        .await
        .unwrap_err()
        .to_string();
    assert!(e.contains(&b) && e.contains("twice"), "{e}");
    assert_eq!(w.held(), 1.0);
    assert!((w.cash() - cash).abs() < 1e-9);
    assert!(changes(&w, "option_hand_fill_beside").is_empty());
    w.port.open.lock().unwrap().retain(|o| o.order_ref != b);
    w.store
        .update_option_order(Mode::Paper, &b, "cancelled", None, "test")
        .unwrap();
    w.port
        .execs
        .lock()
        .unwrap()
        .push(exec(&b, "0120.01", Side::Buy, 1.0, 3.0, None));
    let e = w
        .engine
        .book_beside_hand_fill(&w.key, "0110.01", "Jeszie")
        .await
        .unwrap_err()
        .to_string();
    assert!(e.contains("fills not booked 1"), "{e}");
    assert_eq!(w.held(), 1.0);
    w.port
        .execs
        .lock()
        .unwrap()
        .retain(|x| x.execution.exec_id != "0120.01");
    w.engine
        .book_beside_hand_fill(&w.key, "0110.01", "Jeszie")
        .await
        .unwrap();
    assert_eq!(w.held(), 2.0);
    assert_eq!(w.store.option_fills(Mode::Paper, &r).unwrap().len(), 2);
}

#[tokio::test]
async fn a_hand_fill_booked_beside_its_own_execution_is_taken_out() {
    let w = world();
    let (r, manual) = hand_and_held_back(&w, "0111.01", 2.95, 0.65).await;
    broker_holds(&w, 2.0);
    w.engine
        .book_beside_hand_fill(&w.key, "0111.01", "Jeszie")
        .await
        .unwrap();
    assert_eq!(w.held(), 2.0);
    let late = engine_at(
        &w,
        chrono::Utc::now().date_naive() + chrono::Days::new(7),
        10,
        0,
    );
    let e = late
        .take_out_hand_fill(&w.key, "0111.01", "0111.01", "Jeszie")
        .await
        .unwrap_err()
        .to_string();
    assert!(e.contains("not a fill booked by hand"), "{e}");
    let line = late
        .take_out_hand_fill(&w.key, &manual, "0111.01", "Jeszie")
        .await
        .unwrap();
    assert!(line.contains(&manual), "{line}");
    assert_eq!(w.held(), 1.0, "counted once");
    assert!(
        (w.cash() - (10000.0 - 295.0 - 0.65)).abs() < 1e-6,
        "IBKR's numbers only: {}",
        w.cash()
    );
    let fills = w.store.option_fills(Mode::Paper, &r).unwrap();
    assert_eq!(fills.len(), 1);
    assert_eq!(fills[0].exec_id, "0111.01");
    assert_eq!(changes(&w, "option_hand_fill_taken_out").len(), 1);
    assert!(
        late.take_out_hand_fill(&w.key, &manual, "0111.01", "Jeszie")
            .await
            .is_err(),
        "once"
    );
    assert_eq!(w.held(), 1.0);
}

#[tokio::test]
async fn swap_takes_only_a_hand_fill_whose_id_begins_manual() {
    let w = world();
    let r = sent(&w.send(&buy(3, 3.0)).await);
    w.port.open.lock().unwrap()[0].status = "Cancelled".into();
    w.port
        .execs
        .lock()
        .unwrap()
        .push(exec(&r, "0112.01", Side::Buy, 1.0, 2.9, None));
    w.port.hold(1.0);
    let mut m = missed(&r, 1.0, 2.9);
    m.exec_id = Some("0112.01".into());
    w.engine
        .book_missed_option_fill(&w.key, &m, "Jeszie")
        .await
        .unwrap();
    broker_holds(&w, 2.0);
    w.engine
        .book_missed_option_fill(&w.key, &missed(&r, 1.0, 2.9), "Jeszie")
        .await
        .unwrap();
    w.port
        .execs
        .lock()
        .unwrap()
        .push(exec(&r, "0113.01", Side::Buy, 1.0, 2.95, Some(0.65)));
    w.engine.sync().await.unwrap();
    w.engine.sync().await.unwrap();
    assert_eq!(w.held(), 2.0);
    let cash = w.cash();
    let e = w
        .engine
        .swap_hand_fill(&w.key, "0112.01", "0113.01", "Jeszie")
        .await
        .unwrap_err()
        .to_string();
    assert!(e.contains("manual-"), "{e}");
    assert_eq!(w.held(), 2.0);
    assert!((w.cash() - cash).abs() < 1e-9);
    let fills = w.store.option_fills(Mode::Paper, &r).unwrap();
    assert!(fills.iter().any(|f| f.exec_id == "0112.01"), "IBKR's stays");
    w.engine
        .swap_hand_fill(&w.key, &format!("manual-{r}-2"), "0113.01", "Jeszie")
        .await
        .unwrap();
    let fills = w.store.option_fills(Mode::Paper, &r).unwrap();
    let mut ids: Vec<&str> = fills.iter().map(|f| f.exec_id.as_str()).collect();
    ids.sort();
    assert_eq!(ids, vec!["0112.01", "0113.01"]);
}

#[tokio::test]
async fn swap_and_book_beside_hold_the_kept_numbers_to_the_orders_limit_and_the_cap() {
    let w = world();
    let (_, manual) = hand_and_held_back(&w, "0114.01", 2.95, 0.65).await;
    broker_holds(&w, 2.0);
    let edit = |from: &str, to: &str| {
        outside(
            &w,
            &format!(
                "UPDATE notes SET text = replace(text, '{from}', '{to}') WHERE kind = 'option_real_execution'"
            ),
        )
    };
    let cash = w.cash();
    edit("\"price\":2.95", "\"price\":3.5");
    for e in [
        w.engine
            .swap_hand_fill(&w.key, &manual, "0114.01", "J")
            .await
            .unwrap_err()
            .to_string(),
        w.engine
            .book_beside_hand_fill(&w.key, "0114.01", "J")
            .await
            .unwrap_err()
            .to_string(),
    ] {
        assert!(e.contains("outside") && e.contains("limit"), "{e}");
    }
    edit("\"price\":3.5", "\"price\":2.95");
    edit("\"commission\":0.65", "\"commission\":99.0");
    for e in [
        w.engine
            .swap_hand_fill(&w.key, &manual, "0114.01", "J")
            .await
            .unwrap_err()
            .to_string(),
        w.engine
            .book_beside_hand_fill(&w.key, "0114.01", "J")
            .await
            .unwrap_err()
            .to_string(),
    ] {
        assert!(e.contains("commission of 99"), "{e}");
    }
    assert_eq!(w.held(), 1.0);
    assert!((w.cash() - cash).abs() < 1e-9);
    edit("\"commission\":99.0", "\"commission\":0.65");
    w.engine
        .swap_hand_fill(&w.key, &manual, "0114.01", "J")
        .await
        .unwrap();
    assert_eq!(w.held(), 1.0);
}

#[tokio::test]
async fn the_did_not_fill_change_is_written_with_its_status() {
    let w = world();
    let r = gone_buy(&w, false).await;
    let late = engine_at(&w, next_day(), 10, 0);
    outside(
        &w,
        "CREATE TRIGGER no_change BEFORE INSERT ON changes WHEN NEW.what = 'option_did_not_fill' \
         BEGIN SELECT RAISE(ABORT, 'disk'); END",
    );
    assert!(
        late.option_did_not_fill(&w.key, &r, "Jeszie")
            .await
            .is_err()
    );
    assert_eq!(status(&w, &r), "gone", "nothing half done");
    assert_eq!(w.notes("option_gone_unfilled"), 0);
    assert_eq!(
        w.store.option_tied_buy_value("me", Mode::Paper).unwrap(),
        300.0
    );
    outside(&w, "DROP TRIGGER no_change");
    late.option_did_not_fill(&w.key, &r, "Jeszie")
        .await
        .unwrap();
    assert_eq!(status(&w, &r), "cancelled");
    assert_eq!(w.notes("option_gone_unfilled"), 1);
    assert_eq!(changes(&w, "option_did_not_fill").len(), 1);
}

#[tokio::test]
async fn swap_and_book_beside_mark_the_execution_with_the_books() {
    let w = world();
    let (r, manual) = hand_and_held_back(&w, "0116.01", 2.95, 0.65).await;
    outside(
        &w,
        "CREATE TRIGGER no_dealt BEFORE INSERT ON notes WHEN NEW.kind = 'option_dealt' \
         BEGIN SELECT RAISE(ABORT, 'disk'); END",
    );
    let cash = w.cash();
    assert!(
        w.engine
            .swap_hand_fill(&w.key, &manual, "0116.01", "J")
            .await
            .is_err()
    );
    assert!((w.cash() - cash).abs() < 1e-9, "the swap is not half done");
    assert!(
        w.store
            .option_fills(Mode::Paper, &r)
            .unwrap()
            .iter()
            .any(|f| f.exec_id == manual)
    );
    assert!(changes(&w, "option_hand_fill_swapped").is_empty());
    outside(&w, "DROP TRIGGER no_dealt");
    w.engine
        .swap_hand_fill(&w.key, &manual, "0116.01", "J")
        .await
        .unwrap();
    assert!(option_halts(&w, Mode::Paper).is_empty());
}

#[tokio::test]
async fn book_beside_marks_the_execution_with_the_books() {
    let w = world();
    let (r, _) = hand_and_held_back(&w, "0118.01", 2.95, 0.65).await;
    broker_holds(&w, 2.0);
    outside(
        &w,
        "CREATE TRIGGER no_dealt BEFORE INSERT ON notes WHEN NEW.kind = 'option_dealt' \
         BEGIN SELECT RAISE(ABORT, 'disk'); END",
    );
    let (cash, held) = (w.cash(), w.held());
    assert!(
        w.engine
            .book_beside_hand_fill(&w.key, "0118.01", "J")
            .await
            .is_err()
    );
    assert!((w.cash() - cash).abs() < 1e-9, "not half done");
    assert_eq!(w.held(), held);
    assert!(
        !w.store
            .option_fills(Mode::Paper, &r)
            .unwrap()
            .iter()
            .any(|f| f.exec_id == "0118.01")
    );
    outside(&w, "DROP TRIGGER no_dealt");
    w.engine
        .book_beside_hand_fill(&w.key, "0118.01", "J")
        .await
        .unwrap();
    assert_eq!(w.held(), 2.0);
    assert!(option_halts(&w, Mode::Paper).is_empty());
}

#[tokio::test]
async fn a_held_back_execution_no_way_out_takes_can_still_be_checked() {
    let w = world();
    let (_, manual) = hand_and_held_back(&w, "0115.01", 2.95, -0.5).await;
    assert!(
        w.engine
            .swap_hand_fill(&w.key, &manual, "0115.01", "J")
            .await
            .is_err()
    );
    assert!(
        w.engine
            .book_beside_hand_fill(&w.key, "0115.01", "J")
            .await
            .is_err()
    );
    let e = w
        .engine
        .option_checked(&w.key, CON as i64, "J")
        .await
        .unwrap_err()
        .to_string();
    assert!(e.contains("Swap"), "{e}");
    broker_holds(&w, 2.0);
    let e = w
        .engine
        .option_checked_keep_hand(&w.key, CON as i64, "0115.01", "J")
        .await
        .unwrap_err()
        .to_string();
    assert!(e.contains("they differ"), "{e}");
    broker_holds(&w, 1.0);
    let cash = w.cash();
    let words = w
        .engine
        .option_checked_keep_hand(&w.key, CON as i64, "0115.01", "J")
        .await
        .unwrap();
    assert!(
        words.contains("kept out") && words.contains("0115.01"),
        "{words}"
    );
    assert_eq!(w.held(), 1.0, "the hand fill's numbers stay");
    assert!((w.cash() - cash).abs() < 1e-9);
    assert_eq!(changes(&w, "option_hand_kept").len(), 1);
    assert!(option_halts(&w, Mode::Paper).is_empty());
    w.engine.sync().await.unwrap();
    w.engine.sync().await.unwrap();
    assert!(option_halts(&w, Mode::Paper).is_empty(), "not halted again");
}
