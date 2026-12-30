use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use alerts::FakeMessenger;
use broker::{
    BrokerExecution, BrokerPosition, BrokerResult, Change, OpenOrder, OrderKind, OrderSpec, Placed,
    Preview,
};
use chrono::{DateTime, NaiveDate, Utc};
use engine::{Engine, OrderPort, calendar};
use host::{Host, Sizing, market_from};
use station_core::{Bar, CostModel, Settings, Side, WindowDates};
use store::Store;
use strategies::account::{AccountSpec, stop_fill};
use strategies::ai_layer::{Call, CoreWithCalls};
use strategies::hosted::{Bot1, HostedStrategy};

const DAYS: usize = 60;

#[derive(Debug, Clone)]
struct SimOrder {
    id: i32,
    parent: i32,
    r: String,
    symbol: String,
    side: Side,
    shares: f64,
    stop: Option<f64>,
    status: &'static str,
}

struct Sim {
    dates: Vec<NaiveDate>,
    bars: BTreeMap<String, Vec<Bar>>,
    visible: Mutex<usize>,
    orders: Mutex<Vec<SimOrder>>,
    execs: Mutex<Vec<BrokerExecution>>,
    positions: Mutex<BTreeMap<String, f64>>,
    next: AtomicUsize,
    placed: AtomicUsize,
    bars_fail: Mutex<Vec<String>>,
    die_on_preview: AtomicUsize,
    previews: AtomicUsize,
    preview_timeout: std::sync::atomic::AtomicBool,
    costs: CostModel,
}

impl Sim {
    fn new(dates: Vec<NaiveDate>, bars: BTreeMap<String, Vec<Bar>>) -> Self {
        Self {
            dates,
            bars,
            visible: Mutex::new(0),
            orders: Mutex::new(vec![]),
            execs: Mutex::new(vec![]),
            positions: Mutex::new(BTreeMap::new()),
            next: AtomicUsize::new(1),
            placed: AtomicUsize::new(0),
            die_on_preview: AtomicUsize::new(0),
            previews: AtomicUsize::new(0),
            preview_timeout: Default::default(),
            costs: CostModel::ibkr_pro(),
            bars_fail: Default::default(),
        }
    }

    fn fill(&self, o: &mut SimOrder, price: f64, t: usize) {
        let n = self.next.fetch_add(1, Ordering::SeqCst);
        let cost = self.costs.commission(o.shares, price) + self.costs.slippage(o.shares, price);
        self.execs.lock().unwrap().push(BrokerExecution {
            exec_id: format!("x{n}"),
            order_id: o.id,
            order_ref: o.r.clone(),
            symbol: o.symbol.clone(),
            side: o.side,
            shares: o.shares,
            price,
            commission: Some(cost),
            time: self.dates[t].to_string(),
        });
        let signed = if o.side == Side::Buy {
            o.shares
        } else {
            -o.shares
        };
        *self
            .positions
            .lock()
            .unwrap()
            .entry(o.symbol.clone())
            .or_default() += signed;
        o.status = "Filled";
    }

    fn open(&self, t: usize) -> Vec<(String, Side, f64)> {
        let mut orders = self.orders.lock().unwrap().clone();
        let mut out = vec![];
        for o in orders.iter_mut() {
            if o.status == "PreSubmitted" && o.stop.is_none() {
                let px = self.bars[&o.symbol][t].open;
                self.fill(o, px, t);
                out.push((o.symbol.clone(), o.side, o.shares));
            }
        }
        *self.orders.lock().unwrap() = orders;
        out
    }

    fn stops(&self, t: usize) -> Vec<(String, f64)> {
        let mut orders = self.orders.lock().unwrap().clone();
        let filled: Vec<i32> = orders
            .iter()
            .filter(|o| o.status == "Filled")
            .map(|o| o.id)
            .collect();
        let mut out = vec![];
        for o in orders.iter_mut() {
            let Some(sp) = o.stop else { continue };
            if o.status != "PreSubmitted" || (o.parent != 0 && !filled.contains(&o.parent)) {
                continue;
            }
            if let Some(px) = stop_fill(&self.bars[&o.symbol][t], sp) {
                self.fill(o, px, t);
                out.push((o.symbol.clone(), o.shares));
            }
        }
        *self.orders.lock().unwrap() = orders;
        out
    }

    fn as_open(o: &SimOrder) -> OpenOrder {
        OpenOrder {
            order_id: o.id,
            parent_id: o.parent,
            order_ref: o.r.clone(),
            symbol: o.symbol.clone(),
            side: o.side.as_str().into(),
            shares: o.shares,
            order_type: if o.stop.is_some() { "STP" } else { "MKT" }.into(),
            status: o.status.into(),
            aux_price: o.stop,
        }
    }
}

impl OrderPort for Sim {
    async fn account(&self) -> BrokerResult<String> {
        Ok("DU0000001".into())
    }
    async fn preview_order(&self, _spec: &OrderSpec) -> BrokerResult<Preview> {
        let n = self.previews.fetch_add(1, Ordering::SeqCst) + 1;
        if n == self.die_on_preview.load(Ordering::SeqCst) {
            panic!("the program dies here");
        }
        if self.preview_timeout.load(Ordering::SeqCst) {
            return Err(broker::BrokerError::Timeout("what-if".into()));
        }
        Ok(Preview {
            status: "PreSubmitted".into(),
            commission: Some(1.0),
            initial_margin_change: None,
            warning: String::new(),
            reject_reason: String::new(),
            notices: vec![],
        })
    }
    async fn place_order(&self, spec: &OrderSpec) -> BrokerResult<Placed> {
        self.placed.fetch_add(1, Ordering::SeqCst);
        let id = 1000 + self.next.fetch_add(2, Ordering::SeqCst) as i32;
        let mut orders = self.orders.lock().unwrap();
        orders.push(SimOrder {
            id,
            parent: 0,
            r: spec.order_ref.clone(),
            symbol: spec.symbol.clone(),
            side: spec.side,
            shares: spec.shares as f64,
            stop: match spec.kind {
                OrderKind::Stop(p) => Some(p),
                _ => None,
            },
            status: "PreSubmitted",
        });
        if let Some((p, r)) = &spec.stop {
            orders.push(SimOrder {
                id: id + 1,
                parent: id,
                r: r.clone(),
                symbol: spec.symbol.clone(),
                side: spec.side.opposite(),
                shares: spec.shares as f64,
                stop: Some(*p),
                status: "PreSubmitted",
            });
        }
        Ok(Placed {
            order_id: id,
            stop_order_id: spec.stop.as_ref().map(|_| id + 1),
            status: "working".into(),
            detail: "PreSubmitted".into(),
        })
    }
    async fn cancel_order(&self, order_id: i32) -> BrokerResult<String> {
        for o in self.orders.lock().unwrap().iter_mut() {
            if o.id == order_id && o.status == "PreSubmitted" {
                o.status = "Cancelled";
                return Ok("cancelled".into());
            }
        }
        Ok("filled".into())
    }
    async fn modify_order(&self, change: &Change) -> BrokerResult<Placed> {
        for o in self.orders.lock().unwrap().iter_mut() {
            if o.id == change.order_id
                && let OrderKind::Stop(p) = change.spec.kind
            {
                o.stop = Some(p);
            }
        }
        Ok(Placed {
            order_id: change.order_id,
            stop_order_id: None,
            status: "working".into(),
            detail: "PreSubmitted".into(),
        })
    }
    async fn open_orders(&self) -> BrokerResult<Vec<OpenOrder>> {
        Ok(self
            .orders
            .lock()
            .unwrap()
            .iter()
            .filter(|o| o.status == "PreSubmitted")
            .map(Sim::as_open)
            .collect())
    }
    async fn completed_orders(&self) -> BrokerResult<Vec<OpenOrder>> {
        Ok(self
            .orders
            .lock()
            .unwrap()
            .iter()
            .filter(|o| o.status != "PreSubmitted")
            .map(Sim::as_open)
            .collect())
    }
    async fn executions(&self) -> BrokerResult<Vec<BrokerExecution>> {
        Ok(self.execs.lock().unwrap().clone())
    }
    async fn positions(&self) -> BrokerResult<Vec<BrokerPosition>> {
        Ok(self
            .positions
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, s)| s.abs() > 1e-9)
            .map(|(k, s)| BrokerPosition {
                symbol: k.clone(),
                shares: *s,
                average_cost: 0.0,
                sec_type: "STK".into(),
                currency: "USD".into(),
            })
            .collect())
    }
    async fn daily_bars(&self, symbol: &str, days: u32) -> BrokerResult<Vec<Bar>> {
        if let Some(e) = broker::days_refusal(days) {
            return Err(e);
        }
        self.bars_back(symbol, days)
    }
    async fn adjusted_daily_bars(
        &self,
        symbol: &str,
        span: broker::BarSpan,
    ) -> BrokerResult<Vec<Bar>> {
        if let Some(e) = broker::span_refusal(span) {
            return Err(e);
        }
        let days = match span {
            broker::BarSpan::Days(d) => d,
            broker::BarSpan::Years(y) => y * 365,
        };
        self.bars_back(symbol, days)
    }
}

impl Sim {
    fn bars_back(&self, symbol: &str, days: u32) -> BrokerResult<Vec<Bar>> {
        if self.bars_fail.lock().unwrap().iter().any(|t| t == symbol) {
            return Err(broker::BrokerError::Broker(
                "162: Historical Market Data Service error message".into(),
            ));
        }
        let v = *self.visible.lock().unwrap();
        let b = &self.bars[symbol][..=v];
        Ok(b[b.len().saturating_sub(days as usize)..].to_vec())
    }
}

type SimHost = Host<Arc<Sim>, Arc<FakeMessenger>>;

struct World {
    dir: tempfile::TempDir,
    store: Arc<Store>,
    sim: Arc<Sim>,
    clock: Arc<Mutex<DateTime<Utc>>>,
    spec: AccountSpec,
    calls: Vec<Call>,
}

fn project() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn fixture() -> (Vec<NaiveDate>, BTreeMap<String, Vec<Bar>>) {
    let text = std::fs::read_to_string(project().join("crates/host/tests/fixtures/ibkr_bars.json"))
        .expect("fixture");
    let all: BTreeMap<String, Vec<Bar>> = serde_json::from_str(&text).unwrap();
    market_from(all).unwrap()
}

impl World {
    fn new(calls: Vec<Call>) -> Self {
        Self::with(calls, |_, _| {}, |_| {})
    }

    fn with(
        calls: Vec<Call>,
        bars_fn: impl Fn(&[NaiveDate], &mut BTreeMap<String, Vec<Bar>>),
        system_fn: impl Fn(&mut String),
    ) -> Self {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("config")).unwrap();
        for f in [
            "system.yaml",
            "research.yaml",
            "exclusions.yaml",
            "tested.yaml",
        ] {
            std::fs::copy(
                project().join("config").join(f),
                dir.path().join("config").join(f),
            )
            .unwrap();
        }
        let mut sys = std::fs::read_to_string(dir.path().join("config/system.yaml")).unwrap();
        system_fn(&mut sys);
        std::fs::write(dir.path().join("config/system.yaml"), sys).unwrap();
        let (dates, mut bars) = fixture();
        bars_fn(&dates, &mut bars);
        let settings = Settings::load(dir.path()).unwrap();
        let spec = host::bot1_spec(&settings).unwrap();
        Self {
            store: Arc::new(Store::open(&dir.path().join("data/station.db")).unwrap()),
            dir,
            sim: Arc::new(Sim::new(dates, bars)),
            clock: Arc::new(Mutex::new(Utc::now())),
            spec,
            calls,
        }
    }

    fn host(&self, sizing: Sizing) -> SimHost {
        let settings = Settings::load(self.dir.path()).unwrap();
        let switch = settings.live_switch();
        let c = self.clock.clone();
        let clock: engine::Clock = Arc::new(move || *c.lock().unwrap());
        let engine = Engine::new(
            &settings,
            &switch,
            self.store.clone(),
            self.sim.clone(),
            Arc::new(FakeMessenger::new(1)),
            clock.clone(),
        )
        .unwrap();
        let strategies: Vec<Box<dyn HostedStrategy>> = vec![
            Box::new(Bot1::plain(self.spec.clone()).unwrap()),
            Box::new(Bot1::bot1_ai(self.spec.clone(), "BIL", self.calls.clone()).unwrap()),
        ];
        let mut h = Host::new(
            settings,
            Arc::new(engine),
            strategies,
            Arc::new(FakeMessenger::new(1)),
            clock,
        )
        .unwrap();
        h.sizing = sizing;
        h
    }

    fn at(&self, t: usize, h: u32, m: u32) {
        *self.clock.lock().unwrap() = calendar::ny_time(self.sim.dates[t], h, m);
    }

    fn see(&self, t: usize) {
        *self.sim.visible.lock().unwrap() = t;
    }

    fn at_open(&self) -> Sizing {
        let sim = self.sim.clone();
        Sizing::Given(Arc::new(move |t: &str, d: NaiveDate| {
            let i = sim.dates.iter().position(|x| *x == d)?;
            sim.bars.get(t).map(|b| b[i].open)
        }))
    }
}

type Orders = BTreeMap<(NaiveDate, String), Vec<(String, Side, u32)>>;

async fn replay(w: &World, sizing: Sizing) -> (Orders, BTreeMap<NaiveDate, Vec<(String, f64)>>) {
    let n = w.sim.dates.len();
    let s = n - DAYS;
    let h = w.host(sizing);
    w.see(s - 1);
    w.at(s - 1, 16, 30);
    h.evening(w.sim.dates[s - 1]).await.unwrap();
    let mut orders: Orders = BTreeMap::new();
    let mut stops = BTreeMap::new();
    for t in s..n {
        let d = w.sim.dates[t];
        w.at(t, 8, 45);
        let (_, sent) = h.pre_open(d).await.unwrap();
        for x in sent {
            assert!(
                x.outcome.starts_with("sent"),
                "{d} {}: {}",
                x.strategy,
                x.outcome
            );
            orders.entry((d, x.strategy.clone())).or_default().push((
                x.intent.symbol.clone(),
                x.intent.side,
                x.intent.shares,
            ));
        }
        w.sim.open(t);
        w.at(t, 9, 50);
        let check = h.morning_check(d).await.unwrap();
        assert!(
            !check.contains("WRONG") && !check.contains("NOT"),
            "{check}"
        );
        let st = w.sim.stops(t);
        if !st.is_empty() {
            stops.insert(d, st);
        }
        w.see(t);
        w.at(t, 16, 30);
        h.evening(d).await.unwrap();
    }
    (orders, stops)
}

fn backtest_orders(w: &World, ai: bool) -> (Orders, Vec<(NaiveDate, String, f64)>) {
    let n = w.sim.dates.len();
    let s = n - DAYS;
    let m = backtest::Market::new(
        WindowDates {
            start: w.sim.dates[s],
            end: w.sim.dates[n - 1],
        },
        w.sim.dates.clone(),
        w.sim.bars.clone(),
    )
    .unwrap();
    let run = if ai {
        backtest::account::run_account_core(
            &w.spec,
            &m,
            Box::new(CoreWithCalls::new(
                w.spec.core_rule(),
                "BIL",
                w.calls.clone(),
            )),
        )
        .unwrap()
    } else {
        backtest::account::run_account(&w.spec, &m).unwrap()
    };
    let name = if ai { "bot1_ai" } else { "bot1" };
    let mut out: Orders = BTreeMap::new();
    let mut stops = vec![];
    for o in &run.orders {
        if o.reason == "stop" {
            stops.push((o.date, o.ticker.clone(), o.shares));
            continue;
        }
        let side = if o.side == "buy" {
            Side::Buy
        } else {
            Side::Sell
        };
        let v = out.entry((o.date, name.to_string())).or_default();
        match v.iter_mut().find(|x| x.0 == o.ticker && x.1 == side) {
            Some(x) => x.2 += o.shares as u32,
            None => v.push((o.ticker.clone(), side, o.shares as u32)),
        }
    }
    for v in out.values_mut() {
        v.sort_by_key(|x| (x.1 == Side::Buy, x.0.clone()));
    }
    (out, stops)
}

fn the_call(w: &World) -> Vec<Call> {
    let n = w.sim.dates.len();
    vec![Call {
        statement_date: w.sim.dates[n - DAYS + 20],
        action: "cash".into(),
        days: 5,
    }]
}

#[tokio::test]
async fn replay_matches_the_backtester_for_bot1_and_bot1_ai() {
    let probe = World::new(vec![]);
    let w = World::new(the_call(&probe));
    let (host, stops) = replay(&w, w.at_open()).await;
    for ai in [false, true] {
        let name = if ai { "bot1_ai" } else { "bot1" };
        let (bt, bt_stops) = backtest_orders(&w, ai);
        let mine: Orders = host
            .iter()
            .filter(|((_, s), _)| s == name)
            .map(|(k, v)| {
                let mut v = v.clone();
                v.sort_by_key(|x| (x.1 == Side::Buy, x.0.clone()));
                (k.clone(), v)
            })
            .collect();
        assert!(!bt.is_empty(), "{name}: the backtest made no orders");
        assert_eq!(
            mine, bt,
            "{name}: the host's orders differ from the backtester's"
        );
        println!(
            "{name}: {} order days, {} orders, the same as the backtester's; backtest stops {:?}",
            bt.len(),
            bt.values().map(Vec::len).sum::<usize>(),
            bt_stops
        );
    }
    println!("broker stops filled in the replay: {stops:?}");
    let ai_bil = host
        .iter()
        .any(|((_, s), v)| s == "bot1_ai" && v.iter().any(|x| x.0 == "BIL"));
    let bot1_bil = host
        .iter()
        .any(|((_, s), v)| s == "bot1" && v.iter().any(|x| x.0 == "BIL"));
    assert!(ai_bil && !bot1_bil);
}

#[tokio::test]
async fn sized_at_the_last_close_the_trades_are_the_same_days_symbols_and_sides() {
    let w = World::new(vec![]);
    let (host, _) = replay(&w, Sizing::LastClose).await;
    let (bt, _) = backtest_orders(&w, false);
    let strip = |o: &Orders, who: &str| -> BTreeMap<NaiveDate, Vec<(String, Side)>> {
        o.iter()
            .filter(|((_, s), _)| s == who)
            .map(|((d, _), v)| {
                let mut v: Vec<_> = v.iter().map(|x| (x.0.clone(), x.1)).collect();
                v.sort_by_key(|x| (x.1 == Side::Buy, x.0.clone()));
                (*d, v)
            })
            .collect()
    };
    let (a, b) = (strip(&host, "bot1"), strip(&bt, "bot1"));
    let differ: Vec<_> = host
        .iter()
        .filter(|((_, s), _)| s == "bot1")
        .filter(|(k, v)| {
            let mut v = (*v).clone();
            v.sort_by_key(|x| (x.1 == Side::Buy, x.0.clone()));
            bt.get(k) != Some(&v)
        })
        .collect();
    println!(
        "sized at the last close: {} of {} bot1 order days differ in shares: {differ:?}",
        differ.len(),
        a.len()
    );
    assert_eq!(a, b);
}

#[tokio::test]
async fn the_pre_open_run_fixes_the_option_day_value_from_eight() {
    let row = |w: &World| {
        w.store
            .host_state("me", station_core::Mode::Paper, "option_day_value")
            .unwrap()
    };
    let mut texts = vec![];
    for (hh, mm) in [(7, 50), (8, 35)] {
        let w = World::new(vec![]);
        let n = w.sim.dates.len();
        let h = w.host(w.at_open());
        let t = n - 1;
        w.see(t - 1);
        w.at(t - 1, 16, 30);
        h.evening(w.sim.dates[t - 1]).await.unwrap();
        let session = w.sim.dates[t];
        w.at(t, hh, mm);
        let (text, sent) = h.pre_open(session).await.unwrap();
        texts.push((text, sent.len()));
        if hh < 8 {
            assert!(row(&w).is_none());
        } else {
            let v: serde_json::Value = serde_json::from_str(&row(&w).unwrap()).unwrap();
            assert_eq!(v["day"], session.to_string());
            assert_eq!(v["sig"].as_str().map(str::len), Some(64));
        }
    }
    assert_eq!(texts[0], texts[1], "the run says and sends the same");
}

#[tokio::test]
async fn one_bots_missing_signals_do_not_hold_back_the_others_orders() {
    let w = World::new(vec![]);
    let n = w.sim.dates.len();
    let h = w.host(w.at_open());
    let t = n - 1;
    w.see(t - 1);
    w.at(t - 1, 16, 30);
    h.evening(w.sim.dates[t - 1]).await.unwrap();
    let session = w.sim.dates[t];
    let raw = rusqlite::Connection::open(w.dir.path().join("data/station.db")).unwrap();
    raw.execute("DELETE FROM targets WHERE strategy = 'bot1_ai'", [])
        .unwrap();
    *w.sim.bars_fail.lock().unwrap() = vec!["GLD".into()];
    w.at(t, 8, 45);
    let (text, sent) = h.pre_open(session).await.unwrap();
    assert!(
        sent.iter()
            .any(|x| x.strategy == "bot1" && x.outcome.starts_with("sent")),
        "{text}"
    );
    assert!(!sent.iter().any(|x| x.strategy == "bot1_ai"), "{text}");
    assert!(text.contains("bot1_ai: no saved signals"), "{text}");
    assert!(!h.pre_open_done(session).unwrap());
    w.sim.bars_fail.lock().unwrap().clear();
    w.at(t, 8, 47);
    let placed = w.sim.placed.load(Ordering::SeqCst);
    let (text, sent) = h.pre_open(session).await.unwrap();
    assert!(text.contains("bot1: orders for"), "{text}");
    assert!(sent.iter().all(|x| x.strategy == "bot1_ai"), "{text}");
    assert!(w.sim.placed.load(Ordering::SeqCst) >= placed);
    assert!(h.pre_open_done(session).unwrap());
}

#[tokio::test]
async fn instructions_sit_over_the_rules_orders() {
    let w = World::new(vec![]);
    let n = w.sim.dates.len();
    let h = w.host(w.at_open());
    let t = n - 1;
    w.see(t - 1);
    w.at(t - 1, 16, 30);
    h.evening(w.sim.dates[t - 1]).await.unwrap();
    let session = w.sim.dates[t];
    let day = session.to_string();
    let plan = |h: &SimHost| -> Vec<(String, String, Side, u32)> {
        let mut out = vec![];
        for s in h.strategies() {
            let (_, _, json) = w
                .store
                .targets_for(s.name(), station_core::Mode::Paper, &day)
                .unwrap()
                .unwrap();
            let saved: host::Saved = serde_json::from_str(&json).unwrap();
            for i in h.intents(s, &saved, session).unwrap().0 {
                out.push((s.name().to_string(), i.symbol, i.side, i.shares));
            }
        }
        out
    };
    let before = plan(&h);
    assert!(before.iter().any(|x| x.2 == Side::Buy), "{before:?}");
    let id = w
        .store
        .add_instruction(
            "bot1",
            station_core::Mode::Paper,
            "hold_core",
            "",
            &day,
            &day,
            "test",
            "",
            "hold",
        )
        .unwrap();
    assert_eq!(plan(&h), before);
    w.store.cancel_instruction(id, "test").unwrap();
    let id = w
        .store
        .add_instruction(
            "bot1",
            station_core::Mode::Paper,
            "skip_entries",
            "",
            &day,
            &day,
            "test",
            "",
            "skip",
        )
        .unwrap();
    let with = plan(&h);
    assert!(
        !with.iter().any(|x| x.0 == "bot1" && x.2 == Side::Buy),
        "{with:?}"
    );
    assert_eq!(
        with.iter().filter(|x| x.0 == "bot1_ai").collect::<Vec<_>>(),
        before
            .iter()
            .filter(|x| x.0 == "bot1_ai")
            .collect::<Vec<_>>()
    );
    w.at(t, 8, 45);
    let (text, sent) = h.pre_open(session).await.unwrap();
    assert!(text.contains("no new entries"), "{text}");
    assert!(
        !sent
            .iter()
            .any(|x| x.strategy == "bot1" && x.intent.side == Side::Buy)
    );
    w.store.cancel_instruction(id, "test").unwrap();
    assert_eq!(plan(&h), before);
}

#[tokio::test]
async fn hold_core_and_exit_sleeve_change_only_their_own_orders() {
    let w = World::new(vec![]);
    let h = w.host(w.at_open());
    let session = w.sim.dates[w.sim.dates.len() - 1];
    let day = session.to_string();
    let s = h
        .strategies()
        .iter()
        .find(|s| s.name() == "bot1")
        .copied()
        .unwrap();
    let held = s.held();
    let (core_fund, _) = held[0].clone();
    let (other_fund, _) = held[1].clone();
    let (sleeve, k) = held.iter().find(|x| x.1.is_some()).cloned().unwrap();
    let k = k.unwrap();
    let mut hold = strategies::account::Holdings::new(1000.0, s.sleeves());
    hold.core = Some((core_fund.clone(), 10.0));
    hold.lots[k] = Some(strategies::account::Lot {
        shares: 5.0,
        entry_price: 50.0,
        entry_cost: 1.0,
        entry_date: session,
        stop_price: None,
        slot_dollars: 250.0,
        half: false,
    });
    let it = |sym: &str, side: Side, shares: u32, sleeve: bool| engine::Intent {
        strategy: "bot1".into(),
        version: s.version().to_string(),
        symbol: sym.into(),
        side,
        shares,
        kind: OrderKind::MarketOnOpen,
        est_price: 50.0,
        stop: None,
        sleeve,
        slot: if sleeve { Some(250.0) } else { None },
    };
    let other_sleeve = held
        .iter()
        .filter(|x| x.1.is_some())
        .nth(1)
        .map(|x| x.0.clone())
        .unwrap_or_else(|| "XLY".into());
    let rule = vec![
        it(&core_fund, Side::Sell, 10, false),
        it(&other_fund, Side::Buy, 9, false),
        it(&other_sleeve, Side::Buy, 4, true),
    ];
    let price = |_: &str| 50.0;
    let ins = |kind: &str, sym: &str| {
        w.store
            .add_instruction(
                "bot1",
                station_core::Mode::Paper,
                kind,
                sym,
                &day,
                &day,
                "test",
                "",
                kind,
            )
            .unwrap()
    };
    let id = ins("hold_core", "");
    let (kept, dropped, words) = h
        .apply_instructions(s, session, rule.clone(), &hold, &price)
        .unwrap();
    assert_eq!(
        kept.iter()
            .map(|x| (x.symbol.clone(), x.side))
            .collect::<Vec<_>>(),
        vec![(other_sleeve.clone(), Side::Buy)]
    );
    assert_eq!(dropped.len(), 2);
    assert!(words[0].contains("holds the core"), "{words:?}");
    w.store.cancel_instruction(id, "test").unwrap();
    let id = ins("exit_sleeve", &sleeve);
    let (kept, dropped, words) = h
        .apply_instructions(s, session, rule.clone(), &hold, &price)
        .unwrap();
    assert!(dropped.is_empty());
    let sells: Vec<_> = kept
        .iter()
        .filter(|x| x.symbol == sleeve && x.side == Side::Sell)
        .collect();
    assert_eq!(sells.len(), 1);
    assert_eq!(
        (sells[0].shares, sells[0].kind),
        (5, OrderKind::MarketOnOpen)
    );
    assert_eq!(kept.len(), rule.len() + 1, "the rules' own orders stay");
    assert!(words[0].contains("sells the"), "{words:?}");
    w.store.cancel_instruction(id, "test").unwrap();
    let (kept, _, _) = h
        .apply_instructions(s, session, rule.clone(), &hold, &price)
        .unwrap();
    assert_eq!(kept.len(), rule.len(), "cancelled: the rules' orders alone");
}

#[tokio::test]
async fn a_second_run_on_the_same_day_places_nothing_new() {
    let w = World::new(vec![]);
    let n = w.sim.dates.len();
    let h = w.host(w.at_open());
    let t = n - 1;
    w.see(t - 1);
    w.at(t - 1, 16, 30);
    h.evening(w.sim.dates[t - 1]).await.unwrap();
    h.evening(w.sim.dates[t - 1]).await.unwrap();
    w.at(t, 8, 45);
    let (_, first) = h.pre_open(w.sim.dates[t]).await.unwrap();
    let placed = w.sim.placed.load(Ordering::SeqCst);
    assert!(
        placed > 0 && !first.is_empty(),
        "the first run placed nothing"
    );
    w.at(t, 8, 55);
    let (text, again) = h.pre_open(w.sim.dates[t]).await.unwrap();
    assert!(again.is_empty(), "{again:?}");
    assert!(text.contains("already handed over"), "{text}");
    assert_eq!(w.sim.placed.load(Ordering::SeqCst), placed);
    println!(
        "second run: {} new orders (first run placed {placed})",
        again.len()
    );
}

#[tokio::test]
async fn a_restart_in_the_morning_window_places_nothing_twice() {
    let w = World::new(vec![]);
    let n = w.sim.dates.len();
    let t = n - 1;
    let d = w.sim.dates[t];
    {
        let h = w.host(w.at_open());
        w.see(t - 1);
        w.at(t - 1, 16, 30);
        h.evening(w.sim.dates[t - 1]).await.unwrap();
        w.at(t, 8, 45);
        h.pre_open(d).await.unwrap();
    }
    let placed = w.sim.placed.load(Ordering::SeqCst);
    assert!(placed > 0);
    for s in ["bot1", "bot1_ai"] {
        w.store
            .clear_host_state(s, station_core::Mode::Paper, &format!("sent:{d}"))
            .unwrap();
    }
    for (hh, mm) in [(8, 58), (9, 5)] {
        let h = w.host(w.at_open());
        w.at(t, hh, mm);
        let (_, sent) = h.pre_open(d).await.unwrap();
        for x in &sent {
            assert!(x.outcome.starts_with("already sent"), "{}", x.outcome);
        }
    }
    assert_eq!(w.sim.placed.load(Ordering::SeqCst), placed);
    w.sim.open(t);
    let h = w.host(w.at_open());
    w.at(t, 9, 50);
    let check = h.morning_check(d).await.unwrap();
    assert_eq!(w.sim.placed.load(Ordering::SeqCst), placed);
    assert!(check.contains("they match the account, no halt"), "{check}");
    println!("restart: {} orders placed once, none twice", placed);
}

#[test]
fn the_live_bot1_is_the_tested_account() {
    let settings = Settings::load(&project()).unwrap();
    let spec = host::bot1_spec(&settings).unwrap();
    assert_eq!(spec.version_id().unwrap(), "346add8c0c87020a");
    let saved: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(project().join("results/bot1/05_account/before_locked.json"))
            .unwrap(),
    )
    .unwrap();
    assert_eq!(serde_json::to_value(&spec).unwrap(), saved["spec"]);
    let bots = host::bot1_strategies(&settings).unwrap();
    assert_eq!(bots[0].name(), "bot1");
    assert_eq!(bots[0].version(), "346add8c0c87020a");
    assert_eq!(bots[1].name(), "bot1_ai");
    assert_ne!(bots[1].version(), "346add8c0c87020a");
}

fn of(host: &Orders, name: &str) -> Orders {
    host.iter()
        .filter(|((_, s), _)| s == name)
        .map(|(k, v)| {
            let mut v = v.clone();
            v.sort_by_key(|x| (x.1 == Side::Buy, x.0.clone()));
            (k.clone(), v)
        })
        .collect()
}

fn dip(dates: &[NaiveDate], bars: &mut BTreeMap<String, Vec<Bar>>, j: usize, crash: bool) {
    let b = bars.get_mut("XLC").unwrap();
    let c0 = b[j - 2].close;
    for (t, f) in [(j - 1, 0.97), (j, 0.94)] {
        let prev = b[t - 1].close;
        let c = c0 * f;
        b[t] = Bar {
            date: dates[t],
            open: prev,
            high: prev.max(c),
            low: prev.min(c),
            close: c,
            volume: b[t].volume,
        };
    }
    if crash {
        let o = c0 * 0.94;
        b[j + 1] = Bar {
            date: dates[j + 1],
            open: o,
            high: o,
            low: o * 0.85,
            close: o * 0.90,
            volume: b[j + 1].volume,
        };
    }
}

fn above_line(dates: &[NaiveDate], bars: &BTreeMap<String, Vec<Bar>>, from: usize) -> usize {
    let c: Vec<f64> = bars["XLC"].iter().map(|b| b.close).collect();
    (from..dates.len() - 3)
        .find(|&j| {
            let line: f64 = c[j + 1 - 200..=j].iter().sum::<f64>() / 200.0;
            c[j - 2] * 0.94 > line * 1.01
                && c[j - 2] <= c[j - 3] * 1.005
                && c[j - 3] <= c[j - 4] * 1.005
        })
        .expect("a day XLC is above its line")
}

#[tokio::test]
async fn a_dip_entry_a_stop_out_and_a_new_entry_match_the_backtester() {
    let shape = |dates: &[NaiveDate], bars: &mut BTreeMap<String, Vec<Bar>>| {
        let n = dates.len();
        for b in bars.get_mut("XLC").unwrap()[n - DAYS - 1..].iter_mut() {
            b.open *= 1.15;
            b.high *= 1.15;
            b.low *= 1.15;
            b.close *= 1.15;
        }
        let j = above_line(dates, bars, n - DAYS + 5);
        dip(dates, bars, j, true);
        let k = above_line(dates, bars, j + 12);
        dip(dates, bars, k, false);
    };
    let w = World::with(vec![], shape, |_| {});
    let (host, stops) = replay(&w, w.at_open()).await;
    let mut bt_stops_all = vec![];
    for name in ["bot1", "bot1_ai"] {
        let (bt, bt_stops) = backtest_orders(&w, name == "bot1_ai");
        assert_eq!(
            of(&host, name),
            bt,
            "{name}: the host's orders differ from the backtester's"
        );
        let entries: Vec<_> = bt
            .iter()
            .filter(|(_, v)| v.iter().any(|x| x.0 == "XLC" && x.1 == Side::Buy))
            .map(|((d, _), _)| *d)
            .collect();
        assert!(entries.len() >= 2, "{name}: XLC entries {entries:?}");
        assert!(!bt_stops.is_empty(), "{name}: no stop in the backtest");
        assert!(
            entries.iter().any(|d| *d > bt_stops[0].0),
            "{name}: no entry after the stop"
        );
        println!("{name}: XLC entries {entries:?}, stops {bt_stops:?}");
        bt_stops_all.extend(bt_stops);
    }
    let mut sim: Vec<(NaiveDate, String, f64)> = stops
        .iter()
        .flat_map(|(d, v)| v.iter().map(|(t, sh)| (*d, t.clone(), *sh)))
        .collect();
    sim.sort_by(|a, b| a.partial_cmp(b).unwrap());
    bt_stops_all.sort_by(|a, b| a.partial_cmp(b).unwrap());
    assert_eq!(sim, bt_stops_all);
}

#[tokio::test]
async fn an_entry_that_never_became_a_trade_waits_for_a_new_signal() {
    let w = World::new(vec![]);
    let h = w.host(w.at_open());
    let bot1 = h.strategies()[0];
    assert_eq!(h.holdings(bot1).unwrap().blocked, vec![false, false]);
    w.store
        .set_host_state("bot1", station_core::Mode::Paper, "entry:XLC", "2026-11-25")
        .unwrap();
    assert_eq!(h.holdings(bot1).unwrap().blocked, vec![true, false]);
    assert_eq!(h.holdings(bot1).unwrap().blocked, vec![true, false]);
    assert!(
        w.store
            .host_state("bot1", station_core::Mode::Paper, "entry:XLC")
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn a_mismatch_halts_a_strategy_on_auto_and_is_reported_for_one_on_alerts() {
    let alerts = |sys: &mut String| {
        *sys = sys.replacen(
            "bot1_ai:\n    paper: auto",
            "bot1_ai:\n    paper: alerts",
            1,
        );
    };
    let w = World::with(vec![], |_, _| {}, alerts);
    let n = w.sim.dates.len();
    let s = n - DAYS;
    let h = w.host(w.at_open());
    w.see(s - 1);
    w.at(s - 1, 16, 30);
    h.evening(w.sim.dates[s - 1]).await.unwrap();
    w.at(s, 8, 45);
    let (_, sent) = h.pre_open(w.sim.dates[s]).await.unwrap();
    let mine: Vec<_> = sent.iter().filter(|x| x.strategy == "bot1").collect();
    let theirs: Vec<_> = sent.iter().filter(|x| x.strategy == "bot1_ai").collect();
    assert!(mine[0].outcome.starts_with("sent"), "{:?}", mine[0].outcome);
    assert!(
        theirs[0].outcome.contains("autonomy_alerts"),
        "{:?}",
        theirs[0].outcome
    );
    let sym = mine[0].intent.symbol.clone();
    w.sim.open(s);
    *w.sim.positions.lock().unwrap().get_mut(&sym).unwrap() += 3.0;
    w.store
        .insert_order(&store::NewOrder {
            strategy: "bot1_ai".into(),
            mode: station_core::Mode::Paper,
            version: "v".into(),
            order_ref: "planted".into(),
            parent_ref: None,
            session_day: w.sim.dates[s].to_string(),
            symbol: sym.clone(),
            side: Side::Buy,
            shares: 2.0,
            order_type: "LMT".into(),
            limit_price: Some(1.0),
            stop_price: None,
            est_price: 1.0,
        })
        .unwrap();
    w.store
        .record_fill(&store::Fill {
            mode: station_core::Mode::Paper,
            order_ref: "planted".into(),
            exec_id: "planted-x".into(),
            symbol: sym.clone(),
            side: Side::Buy,
            shares: 2.0,
            price: 1.0,
            commission: 1.0,
            filled_at: w.sim.dates[s].to_string(),
        })
        .unwrap();
    w.see(s);
    w.at(s, 16, 30);
    let text = h.evening(w.sim.dates[s]).await.unwrap();
    let halted: Vec<String> = w
        .store
        .halts(None, station_core::Mode::Paper)
        .unwrap()
        .into_iter()
        .map(|h| h.strategy)
        .collect();
    assert_eq!(halted, vec!["bot1".to_string()]);
    assert!(text.contains("bot1_ai (version"), "{text}");
    assert!(!w.store.notes("mismatch_reported", None).unwrap().is_empty());
}

#[test]
fn a_crash_between_two_orders_sends_the_rest_once() {
    let w = Arc::new(World::new(vec![]));
    let n = w.sim.dates.len();
    let s = n - DAYS;
    let d = w.sim.dates[s];
    let rt = || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
    };
    rt().block_on(async {
        let h = w.host(w.at_open());
        w.see(s - 1);
        w.at(s - 1, 16, 30);
        h.evening(w.sim.dates[s - 1]).await.unwrap();
    });
    w.sim.die_on_preview.store(2, Ordering::SeqCst);
    w.at(s, 8, 45);
    let w2 = w.clone();
    let died = std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let h = w2.host(w2.at_open());
                h.pre_open(w2.sim.dates[n - DAYS]).await.unwrap();
            })
    })
    .join();
    assert!(died.is_err(), "the run should have died");
    assert_eq!(w.sim.placed.load(Ordering::SeqCst), 1);
    w.sim.die_on_preview.store(0, Ordering::SeqCst);
    w.at(s, 8, 58);
    let sent = rt().block_on(async {
        let h = w.host(w.at_open());
        h.pre_open(d).await.unwrap().1
    });
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0].strategy, "bot1_ai");
    assert!(sent[0].outcome.starts_with("sent"), "{}", sent[0].outcome);
    assert_eq!(w.sim.placed.load(Ordering::SeqCst), 2);
    let refs: Vec<String> = w
        .sim
        .orders
        .lock()
        .unwrap()
        .iter()
        .map(|o| o.r.clone())
        .collect();
    let mut uniq = refs.clone();
    uniq.sort();
    uniq.dedup();
    assert_eq!(
        refs.len(),
        uniq.len(),
        "a reference reached the broker twice: {refs:?}"
    );
}

#[tokio::test]
async fn a_preview_with_no_answer_is_tried_again_in_the_same_window() {
    let at = Mutex::new(0usize);
    let shape = |dates: &[NaiveDate], bars: &mut BTreeMap<String, Vec<Bar>>| {
        let n = dates.len();
        for b in bars.get_mut("XLC").unwrap()[n - DAYS - 1..].iter_mut() {
            b.open *= 1.15;
            b.high *= 1.15;
            b.low *= 1.15;
            b.close *= 1.15;
        }
        let j = above_line(dates, bars, n - DAYS + 5);
        dip(dates, bars, j, false);
        *at.lock().unwrap() = j;
    };
    let w = World::with(vec![], shape, |_| {});
    let j = *at.lock().unwrap();
    let d = w.sim.dates[j + 1];
    let h = w.host(w.at_open());
    w.see(j);
    w.at(j, 16, 30);
    h.evening(w.sim.dates[j]).await.unwrap();
    w.sim.preview_timeout.store(true, Ordering::SeqCst);
    w.at(j + 1, 8, 45);
    let (text, first) = h.pre_open(d).await.unwrap();
    assert!(!first.is_empty());
    assert!(
        first.iter().all(|x| x.outcome.starts_with("not sent yet")),
        "{text}"
    );
    assert!(text.contains("goes again on the next try"), "{text}");
    assert_eq!(w.sim.placed.load(Ordering::SeqCst), 0);
    assert!(!h.pre_open_done(d).unwrap());
    w.sim.preview_timeout.store(false, Ordering::SeqCst);
    w.at(j + 1, 8, 50);
    let (text, again) = h.pre_open(d).await.unwrap();
    assert!(
        again.iter().all(|x| x.outcome.starts_with("sent")),
        "{text}"
    );
    for name in ["bot1", "bot1_ai"] {
        assert!(
            again.iter().any(|x| x.strategy == name
                && x.intent.symbol == "XLC"
                && x.intent.side == Side::Buy),
            "{name}: {text}"
        );
    }
    let sent_now: Vec<_> = again.iter().map(|x| (&x.strategy, &x.intent)).collect();
    let tried: Vec<_> = first.iter().map(|x| (&x.strategy, &x.intent)).collect();
    assert_eq!(sent_now, tried, "the same orders as the first try");
    assert!(h.pre_open_done(d).unwrap());
}

#[tokio::test]
async fn rules_that_are_not_the_tested_ones_are_refused_at_start_and_before_each_run() {
    let w = World::new(vec![]);
    let n = w.sim.dates.len();
    let t = n - 1;
    let h = w.host(w.at_open());
    assert!(h.refused().is_empty(), "{:?}", h.refused());
    let sys = w.dir.path().join("config/system.yaml");
    let original = std::fs::read_to_string(&sys).unwrap();
    std::fs::write(&sys, original.replace("  slot: 0.20\n", "  slot: 0.25\n")).unwrap();
    w.see(t - 1);
    w.at(t - 1, 16, 30);
    let report = h.evening(w.sim.dates[t - 1]).await.unwrap();
    assert!(report.contains("bot1 is not trading"), "{report}");
    assert!(report.contains("bot1_ai is not trading"), "{report}");
    let session = w.sim.dates[t].to_string();
    for s in ["bot1", "bot1_ai"] {
        assert!(
            w.store
                .targets_for(s, station_core::Mode::Paper, &session)
                .unwrap()
                .is_none()
        );
    }
    w.at(t, 8, 45);
    let (text, sent) = h.pre_open(w.sim.dates[t]).await.unwrap();
    assert!(sent.is_empty(), "{text}");
    assert_eq!(w.sim.placed.load(Ordering::SeqCst), 0);
    assert!(!h.pre_open_done(w.sim.dates[t]).unwrap());
    assert_eq!(
        w.store.notes("rules_refused", None).unwrap().len(),
        2,
        "one note per strategy"
    );
    let settings = Settings::load(w.dir.path()).unwrap();
    let spec = host::bot1_spec(&settings).unwrap();
    assert_ne!(spec.version_id().unwrap(), "346add8c0c87020a");
    let engine = Engine::new(
        &settings,
        &settings.live_switch(),
        w.store.clone(),
        w.sim.clone(),
        Arc::new(FakeMessenger::new(1)),
        Arc::new(Utc::now),
    )
    .unwrap();
    let h2 = Host::new(
        settings.clone(),
        Arc::new(engine),
        host::bot1_strategies(&settings).unwrap(),
        Arc::new(FakeMessenger::new(1)),
        Arc::new(Utc::now),
    )
    .unwrap();
    assert!(
        h2.refused()["bot1"].contains("runs rules"),
        "{:?}",
        h2.refused()
    );
    std::fs::write(&sys, original).unwrap();
    assert!(h.refresh().unwrap().is_empty());
    assert!(h.refused().is_empty());
}

/// The program started with a slip in `file`: the bots are refused where they need it, and the rest
/// is there.
fn starts_with_a_slip_in(file: &str, refused: bool) {
    let w = World::new(vec![]);
    let root = w.dir.path();
    std::fs::create_dir_all(root.join("data/fed_calls")).unwrap();
    std::fs::write(root.join(file), "a slip: [broken\n").unwrap();
    let down = |e: anyhow::Error| -> ! { panic!("{file} keeps the program down: {e:#}") };
    let (settings, said) = engine::load_settings(root, &w.store).unwrap_or_else(|e| down(e));
    let engine = Engine::new(
        &settings,
        &settings.live_switch(),
        w.store.clone(),
        w.sim.clone(),
        Arc::new(FakeMessenger::new(1)),
        Arc::new(Utc::now),
    )
    .unwrap();
    let bots = host::bot1_strategies_to_start(&settings).unwrap_or_else(|e| down(e));
    let phone = Arc::new(FakeMessenger::new(1));
    let clock: engine::Clock = Arc::new(Utc::now);
    let h = Host::new(settings, Arc::new(engine), bots, phone.clone(), clock)
        .unwrap_or_else(|e| down(e));
    if refused {
        for bot in ["bot1", "bot1_ai"] {
            assert!(h.refused()[bot].contains(file), "{:?}", h.refused());
        }
        assert!(phone.sent()[0].contains(file), "{:?}", phone.sent());
        if file == host::FED_CALLS {
            // Mended while running: the calls are read at a start alone, so bot1_ai still has none.
            std::fs::write(root.join(file), "").unwrap();
            h.refresh().unwrap();
            let left = h.refused();
            assert!(!left.contains_key("bot1"), "{left:?}");
            assert!(left["bot1_ai"].contains("restart"), "{left:?}");
        }
    } else {
        assert!(h.refused().is_empty(), "{:?}", h.refused());
        assert!(said.unwrap().contains(file));
        assert!(Settings::load(root).is_err(), "research goes by the file");
    }
}

#[test]
fn a_slip_in_the_tested_versions_keeps_only_the_bots_down() {
    starts_with_a_slip_in("config/tested.yaml", true);
}

#[test]
fn a_slip_in_the_bots_calls_keeps_only_the_bots_down() {
    starts_with_a_slip_in(host::FED_CALLS, true);
}

#[test]
fn a_slip_in_the_research_settings_keeps_nothing_else_down() {
    starts_with_a_slip_in("config/research.yaml", false);
}

#[tokio::test]
async fn limits_and_autonomy_changed_while_running_take_effect_at_the_next_run() {
    let w = World::new(vec![]);
    let n = w.sim.dates.len();
    let t = n - 1;
    let h = w.host(w.at_open());
    w.see(t - 1);
    w.at(t - 1, 16, 30);
    h.evening(w.sim.dates[t - 1]).await.unwrap();
    let sys = w.dir.path().join("config/system.yaml");
    let text = std::fs::read_to_string(&sys).unwrap();
    let edited = text.replace("  bot1:\n    paper: auto", "  bot1:\n    paper: alerts");
    assert_ne!(edited, text);
    std::fs::write(&sys, edited).unwrap();
    h.engine
        .change_limits(
            &Default::default(),
            &[
                ("bot1".to_string(), station_core::Autonomy::Alerts),
                ("bot1_ai".to_string(), station_core::Autonomy::Alerts),
            ]
            .into(),
            "test",
        )
        .unwrap();
    w.at(t, 8, 45);
    let (text, sent) = h.pre_open(w.sim.dates[t]).await.unwrap();
    assert!(!sent.is_empty());
    assert!(
        sent.iter().all(|x| x.outcome.contains("autonomy_alerts")),
        "{text}"
    );
    assert_eq!(w.sim.placed.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_broken_settings_file_never_stops_a_run() {
    let w = World::new(vec![]);
    let n = w.sim.dates.len();
    let t = n - 1;
    let h = w.host(w.at_open());
    w.see(t - 1);
    w.at(t - 1, 16, 30);
    h.evening(w.sim.dates[t - 1]).await.unwrap();
    std::fs::write(w.dir.path().join("config/system.yaml"), "mode: [broken\n").unwrap();
    w.at(t, 8, 45);
    let (text, sent) = h.pre_open(w.sim.dates[t]).await.unwrap();
    assert!(text.contains("the last copy that read cleanly"), "{text}");
    assert!(!sent.is_empty());
    assert!(sent.iter().all(|x| x.outcome.starts_with("sent")), "{text}");
}

#[test]
fn the_fixture_ends_at_the_gate_tests_last_day_and_the_calendar_knows_its_days() {
    let settings = Settings::load(&project()).unwrap();
    let w = settings.research.windows;
    let (dates, bars) = fixture();
    assert_eq!(*dates.last().unwrap(), w.gate_test.end);
    for (t, b) in &bars {
        assert!(b.iter().all(|x| x.date <= w.gate_test.end), "{t}");
    }
    let mut d = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
    while d <= w.gate_test.end {
        assert_eq!(
            dates.binary_search(&d).is_ok(),
            calendar::is_trading_day(d),
            "{d}"
        );
        d = d.succ_opt().unwrap();
    }
}

#[tokio::test]
async fn bars_that_cannot_be_read_are_said_and_nothing_is_decided_on_old_ones() {
    let w = World::new(vec![]);
    let n = w.sim.dates.len();
    let t = n - 1;
    let h = w.host(w.at_open());
    w.see(t - 1);
    w.at(t - 1, 16, 30);
    *w.sim.bars_fail.lock().unwrap() = vec!["GLD".into()];
    let e = h.evening(w.sim.dates[t - 1]).await.unwrap_err();
    assert!(format!("{e:#}").contains("GLD: "), "{e:#}");
    let state = w
        .store
        .host_state("host", station_core::Mode::Paper, host::BARS_PROBLEM)
        .unwrap()
        .unwrap();
    assert!(state.contains("162"), "{state}");
    let session = w.sim.dates[t].to_string();
    assert!(
        w.store
            .targets_for("bot1", station_core::Mode::Paper, &session)
            .unwrap()
            .is_none()
    );
    w.sim.bars_fail.lock().unwrap().clear();
    let text = h.evening(w.sim.dates[t - 1]).await.unwrap();
    assert!(text.contains("read again for every ticker"), "{text}");
    assert!(
        w.store
            .host_state("host", station_core::Mode::Paper, host::BARS_PROBLEM)
            .unwrap()
            .is_none()
    );
    assert!(
        w.store
            .targets_for("bot1", station_core::Mode::Paper, &session)
            .unwrap()
            .is_some()
    );
}

fn monday_world(at: DateTime<Utc>) -> (World, std::path::PathBuf, Vec<Vec<String>>) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("config")).unwrap();
    std::fs::create_dir_all(dir.path().join("data")).unwrap();
    for f in [
        "system.yaml",
        "research.yaml",
        "exclusions.yaml",
        "tested.yaml",
    ] {
        std::fs::copy(
            project().join("config").join(f),
            dir.path().join("config").join(f),
        )
        .unwrap();
    }
    let db = dir.path().join("data/station.db");
    let sig = r#"{"signals":{"core":"GLD","want":[false,false],"wild":[true,true],"equity":5000.0,"core_value":0.0},"closes":{CLOSES}}"#;
    let bot1 = sig.replace(
        "CLOSES",
        r#""GLD":334.4,"GLDM":72.16,"QQQ":650.99,"QQQM":268.05,"XLC":107.48,"XLY":119.97"#,
    );
    let ai = sig.replace(
        "CLOSES",
        r#""BIL":91.67,"GLD":334.4,"GLDM":72.16,"QQQ":650.99,"QQQM":268.05,"XLC":107.48,"XLY":119.97"#,
    );
    let targets: Vec<[&str; 7]> = vec![
        [
            "bot1",
            "paper",
            "2026-11-27",
            "2026-11-30",
            "346add8c0c87020a",
            &bot1,
            "2026-11-27T18:08:18.958Z",
        ],
        [
            "bot1_ai",
            "paper",
            "2026-11-27",
            "2026-11-30",
            "751cfeea9c4d1c1d",
            &ai,
            "2026-11-27T18:08:18.976Z",
        ],
    ];
    {
        let c = rusqlite::Connection::open(&db).unwrap();
        c.execute_batch("CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL);")
            .unwrap();
        for (v, sql) in store::MIGRATIONS.iter().filter(|m| m.0 <= 20) {
            c.execute_batch(sql).unwrap();
            c.execute(
                "INSERT INTO schema_migrations VALUES (?1, '2026-11-28T05:41:26Z')",
                [v],
            )
            .unwrap();
        }
        c.execute("DELETE FROM books", []).unwrap();
        for (s, t) in [
            ("bot1", "2026-11-27T16:28:13.023Z"),
            ("bot1_ai", "2026-11-27T16:28:13.029Z"),
            ("claude", "2026-11-27T16:28:13.038Z"),
            ("me", "2026-11-27T21:42:00.501Z"),
        ] {
            c.execute(
                "INSERT INTO books VALUES (?1, 'paper', 5000.0, 5000.0, ?2)",
                [s, t],
            )
            .unwrap();
        }
        for r in &targets {
            c.execute(
                "INSERT INTO targets VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                *r,
            )
            .unwrap();
        }
        for r in [
            [
                "bot1",
                "paper",
                "start_close",
                "2026-11-27",
                "2026-11-27T18:08:18.949Z",
            ],
            [
                "bot1_ai",
                "paper",
                "start_close",
                "2026-11-27",
                "2026-11-27T18:08:18.967Z",
            ],
            [
                "host",
                "paper",
                "evening:2026-11-27",
                "2026-11-27T18:08:18.984387487+00:00",
                "2026-11-27T18:08:18.984Z",
            ],
        ] {
            c.execute("INSERT INTO host_state VALUES (?1, ?2, ?3, ?4, ?5)", r)
                .unwrap();
        }
    }
    let want: Vec<Vec<String>> = targets
        .iter()
        .map(|r| r.iter().map(|x| x.to_string()).collect())
        .collect();
    let store = Arc::new(Store::open(&db).unwrap());
    assert_eq!(
        store.schema_version().unwrap(),
        store::MIGRATIONS.last().unwrap().0
    );
    assert_eq!(
        monday_targets(&db),
        want,
        "a migration moved Monday's targets"
    );
    let (dates, bars) = fixture();
    let settings = Settings::load(dir.path()).unwrap();
    let w = World {
        spec: host::bot1_spec(&settings).unwrap(),
        store,
        dir,
        sim: Arc::new(Sim::new(dates, bars)),
        clock: Arc::new(Mutex::new(at)),
        calls: vec![],
    };
    (w, db, want)
}

fn monday_targets(db: &std::path::Path) -> Vec<Vec<String>> {
    let c = rusqlite::Connection::open(db).unwrap();
    let mut st = c
        .prepare("SELECT strategy, mode, signal_day, session_day, version, signals, created_at FROM targets ORDER BY strategy")
        .unwrap();
    st.query_map([], |r| (0..7).map(|i| r.get::<_, String>(i)).collect())
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

#[tokio::test]
async fn mondays_saved_targets_are_picked_up_unchanged_after_every_new_migration() {
    let (w, db, want) = monday_world(calendar::ny_time(
        NaiveDate::from_ymd_opt(2026, 11, 30).unwrap(),
        8,
        45,
    ));
    let h = w.host(Sizing::LastClose);
    let versions: Vec<(String, String)> = h
        .strategies()
        .iter()
        .map(|s| (s.name().to_string(), s.version().to_string()))
        .collect();
    assert_eq!(
        versions,
        vec![
            ("bot1".to_string(), "346add8c0c87020a".to_string()),
            ("bot1_ai".to_string(), "751cfeea9c4d1c1d".to_string())
        ],
        "the tested versions moved: the pin would refuse both bots on Monday"
    );
    let monday = NaiveDate::from_ymd_opt(2026, 11, 30).unwrap();
    let (text, sent) = h.pre_open(monday).await.unwrap();
    let got: Vec<_> = sent
        .iter()
        .map(|x| {
            (
                x.strategy.clone(),
                x.intent.symbol.clone(),
                x.intent.side,
                x.intent.shares,
                x.intent.kind,
                x.intent.version.clone(),
                x.outcome.starts_with("sent"),
            )
        })
        .collect();
    assert_eq!(
        got,
        vec![
            (
                "bot1".to_string(),
                "GLDM".to_string(),
                Side::Buy,
                69,
                OrderKind::MarketOnOpen,
                "346add8c0c87020a".to_string(),
                true
            ),
            (
                "bot1_ai".to_string(),
                "GLDM".to_string(),
                Side::Buy,
                69,
                OrderKind::MarketOnOpen,
                "751cfeea9c4d1c1d".to_string(),
                true
            ),
        ],
        "{text}"
    );
    assert!(!text.contains("instruction"), "{text}");
    assert!(!text.contains("catch-up"), "no bars read on Monday: {text}");
    assert_eq!(
        monday_targets(&db),
        want,
        "the run changed Monday's targets"
    );
    assert_eq!(w.sim.placed.load(Ordering::SeqCst), 2);
    assert!(w.store.strategy_mode_rows().unwrap().is_empty());
    assert!(w.store.mode_switch_rows().unwrap().is_empty());
    assert!(w.store.books(station_core::Mode::Live).unwrap().is_empty());
    assert!(h.runs("bot1") && h.runs("bot1_ai"));
}

#[tokio::test]
async fn mondays_rows_are_picked_up_unchanged_after_the_kalshi_migration() {
    let schema = |c: &rusqlite::Connection| -> Vec<(String, String)> {
        let mut st = c
            .prepare("SELECT name, COALESCE(sql, '') FROM sqlite_master WHERE name NOT LIKE 'kalshi%' AND name NOT LIKE 'research%' AND name NOT LIKE 'schwab%' AND name NOT LIKE 'reconcile%' AND name NOT LIKE 'book_adjustments%' AND name NOT LIKE 'signin_keys%' AND name NOT LIKE '%option_%' AND name NOT LIKE 'alpaca_%' AND name NOT LIKE 'webull_%' AND name NOT LIKE 'moomoo_%' AND name NOT LIKE 'layout%' AND name NOT LIKE 'scanner_%' AND name <> 'news_by_source_time' AND name <> 'chart_settings' AND name NOT LIKE 'ticket_guard%' AND name <> 'kalshi_event_caps' AND name <> 'futures_caps' AND name NOT LIKE 'sqlite_%' AND name NOT IN ('replays', 'replay_notes', 'replays_by_symbol', 'replays_by_trade', 'replay_notes_by_replay', 'askj_memory', 'idx_askj_memory_kind_active', 'askj_eval_runs', 'idx_askj_eval_runs_role_model', 'askj_threads', 'askj_model_favorites', 'account_days', 'bots', 'bots_keep_their_mode', 'idx_bots_state', 'bot_rules', 'bot_numbers', 'bot_signals', 'bot_trades', 'idx_bot_trades_state', 'idx_bot_trades_bot', 'bot_days', 'watch_roles', 'watch_picks', 'watch_picks_open', 'stock_notes', 'idx_stock_notes_symbol') ORDER BY name")
            .unwrap();
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    };
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("at20.db");
    let before = {
        let c = rusqlite::Connection::open(&db).unwrap();
        c.execute_batch("CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL);")
            .unwrap();
        for (v, sql) in store::MIGRATIONS.iter().filter(|m| m.0 <= 20) {
            c.execute_batch(sql).unwrap();
            c.execute("INSERT INTO schema_migrations VALUES (?1, 't')", [v])
                .unwrap();
        }
        schema(&c)
    };
    let s = Store::open(&db).unwrap();
    assert!(s.schema_version().unwrap() >= 21);
    drop(s);
    let c = rusqlite::Connection::open(&db).unwrap();
    let after: Vec<(String, String)> = schema(&c)
        .into_iter()
        .map(|(n, sql)| {
            let sql = sql
                .replace(", session TEXT NOT NULL DEFAULT 'regular'", "")
                .replace(", limit_day TEXT", "");
            (n, sql)
        })
        .collect();
    assert_eq!(
        after, before,
        "migrations 21 to 25 moved something not Kalshi's, the Research desk's, Schwab's or Reconcile's"
    );
    for t in [
        "kalshi_orders",
        "kalshi_fills",
        "kalshi_limits",
        "kalshi_event_caps",
        "kalshi_stops",
        "kalshi_day_loss",
        "kalshi_live_trading",
    ] {
        let n: i64 = c
            .query_row(&format!("SELECT COUNT(*) FROM {t}"), [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0, "{t}");
    }
    let (w, db, want) = monday_world(calendar::ny_time(
        NaiveDate::from_ymd_opt(2026, 11, 30).unwrap(),
        8,
        45,
    ));
    assert!(w.store.schema_version().unwrap() >= 21);
    let h = w.host(Sizing::LastClose);
    let (text, sent) = h
        .pre_open(NaiveDate::from_ymd_opt(2026, 11, 30).unwrap())
        .await
        .unwrap();
    let got: Vec<_> = sent
        .iter()
        .map(|x| {
            (
                x.strategy.clone(),
                x.intent.symbol.clone(),
                x.intent.shares,
                x.intent.version.clone(),
            )
        })
        .collect();
    assert_eq!(
        got,
        vec![
            (
                "bot1".to_string(),
                "GLDM".to_string(),
                69,
                "346add8c0c87020a".to_string()
            ),
            (
                "bot1_ai".to_string(),
                "GLDM".to_string(),
                69,
                "751cfeea9c4d1c1d".to_string()
            ),
        ],
        "{text}"
    );
    assert_eq!(
        monday_targets(&db),
        want,
        "the run changed Monday's targets"
    );
    assert_eq!(w.store.count("kalshi_orders").unwrap(), 0);
}

#[tokio::test]
async fn a_sleeve_sold_by_instruction_is_not_bought_back_in_the_same_signal() {
    let shape = |dates: &[NaiveDate], bars: &mut BTreeMap<String, Vec<Bar>>| {
        let n = dates.len();
        for b in bars.get_mut("XLC").unwrap()[n - DAYS - 1..].iter_mut() {
            b.open *= 1.15;
            b.high *= 1.15;
            b.low *= 1.15;
            b.close *= 1.15;
        }
        let j = above_line(dates, bars, n - DAYS + 5);
        dip(dates, bars, j, false);
        let c = bars["XLC"][j].close;
        for t in j + 1..=j + 6 {
            let b = &mut bars.get_mut("XLC").unwrap()[t];
            (b.open, b.high, b.low, b.close) = (c, c, c, c);
        }
    };
    let w = World::with(vec![], shape, |_| {});
    let h = w.host(w.at_open());
    let n = w.sim.dates.len();
    let s0 = n - DAYS;
    w.see(s0 - 1);
    w.at(s0 - 1, 16, 30);
    h.evening(w.sim.dates[s0 - 1]).await.unwrap();
    let mut entered: Option<usize> = None;
    let mut xlc: Vec<(usize, Side)> = vec![];
    for t in s0..n.min(s0 + 40) {
        let d = w.sim.dates[t];
        w.at(t, 8, 45);
        let (_, sent) = h.pre_open(d).await.unwrap();
        for x in sent
            .iter()
            .filter(|x| x.strategy == "bot1" && x.intent.symbol == "XLC")
        {
            xlc.push((t, x.intent.side));
            if x.intent.side == Side::Buy && entered.is_none() {
                entered = Some(t);
            }
        }
        w.sim.open(t);
        w.at(t, 9, 50);
        h.morning_check(d).await.unwrap();
        w.sim.stops(t);
        w.see(t);
        w.at(t, 16, 30);
        h.evening(d).await.unwrap();
        if entered == Some(t) {
            let next = w.sim.dates[t + 1].to_string();
            w.store
                .add_instruction(
                    "bot1",
                    station_core::Mode::Paper,
                    "exit_sleeve",
                    "XLC",
                    &next,
                    &next,
                    "test",
                    "",
                    "exit XLC",
                )
                .unwrap();
        }
        if let Some(e) = entered
            && t == e + 2
        {
            break;
        }
    }
    let e = entered.expect("the dip-buy entered XLC");
    assert!(
        xlc.contains(&(e + 1, Side::Sell)),
        "the instruction's sale: {xlc:?}"
    );
    let (_, _, json) = w
        .store
        .targets_for(
            "bot1",
            station_core::Mode::Paper,
            &w.sim.dates[e + 2].to_string(),
        )
        .unwrap()
        .unwrap();
    let saved: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(saved["signals"]["want"][0], true, "{saved}");
    assert!(
        !xlc.contains(&(e + 2, Side::Buy)),
        "bought back mid-signal: {xlc:?}"
    );
    assert!(
        h.holdings(h.strategies()[0]).unwrap().blocked[0],
        "the sleeve waits for a new entry signal"
    );
}

#[tokio::test]
async fn an_instruction_given_after_the_pre_open_send_starts_next_session() {
    let w = World::new(vec![]);
    let h = w.host(w.at_open());
    let mon = NaiveDate::from_ymd_opt(2026, 11, 30).unwrap();
    let tue = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
    let at =
        |d: NaiveDate, hh: u32, mm: u32| *w.clock.lock().unwrap() = calendar::ny_time(d, hh, mm);
    at(NaiveDate::from_ymd_opt(2026, 11, 28).unwrap(), 12, 0);
    assert_eq!(
        h.first_instruction_session_in("bot1", station_core::Mode::Paper)
            .unwrap(),
        (mon, false)
    );
    at(mon, 8, 20);
    assert_eq!(
        h.first_instruction_session_in("bot1", station_core::Mode::Paper)
            .unwrap(),
        (mon, false)
    );
    w.store
        .set_host_state(
            "bot1",
            station_core::Mode::Paper,
            &format!("sent:{mon}"),
            "x",
        )
        .unwrap();
    assert_eq!(
        h.first_instruction_session_in("bot1", station_core::Mode::Paper)
            .unwrap(),
        (tue, true)
    );
    assert_eq!(
        h.first_instruction_session_in("bot1_ai", station_core::Mode::Paper)
            .unwrap(),
        (mon, false)
    );
    at(mon, 8, 50);
    assert_eq!(
        h.first_instruction_session_in("bot1_ai", station_core::Mode::Paper)
            .unwrap(),
        (tue, true)
    );
    at(mon, 9, 20);
    assert_eq!(
        h.first_instruction_session_in("bot1_ai", station_core::Mode::Paper)
            .unwrap(),
        (tue, true)
    );
    at(mon, 10, 0);
    assert_eq!(
        h.first_instruction_session_in("bot1_ai", station_core::Mode::Paper)
            .unwrap(),
        (tue, false)
    );
}

#[tokio::test]
async fn skip_entries_previews_exactly_what_it_holds_back() {
    let (w, db, want) = monday_world(calendar::ny_time(
        NaiveDate::from_ymd_opt(2026, 11, 28).unwrap(),
        12,
        0,
    ));
    let h = w.host(Sizing::LastClose);
    let bot1 = h.strategies()[0];
    let row = store::Instruction {
        id: 0,
        strategy: "bot1".into(),
        kind: "skip_entries".into(),
        symbol: String::new(),
        first_session: "2026-11-30".into(),
        last_session: "2026-11-30".into(),
        given_by: "test".into(),
        given_at: String::new(),
        note: String::new(),
        cancelled_at: None,
    };
    let (now, with, words) = h.preview_instruction(bot1, &row).unwrap().unwrap();
    let line = |v: &[engine::Intent]| -> Vec<(String, Side, u32)> {
        v.iter()
            .map(|i| (i.symbol.clone(), i.side, i.shares))
            .collect()
    };
    assert_eq!(line(&now), vec![("GLDM".to_string(), Side::Buy, 69)]);
    assert!(with.is_empty(), "{:?}", line(&with));
    assert!(words[0].contains("no new entries"), "{words:?}");
    assert!(
        w.store
            .instructions(None, station_core::Mode::Paper, "2026-11-30")
            .unwrap()
            .is_empty()
    );
    assert_eq!(monday_targets(&db), want);
}

#[tokio::test]
async fn a_bot_switched_away_with_shares_left_keeps_only_its_exits_there() {
    let w = World::new(vec![]);
    let n = w.sim.dates.len();
    let t = n - 2;
    let h = w.host(w.at_open());
    w.see(t - 1);
    w.at(t - 1, 16, 30);
    h.evening(w.sim.dates[t - 1]).await.unwrap();
    w.at(t, 8, 45);
    h.pre_open(w.sim.dates[t]).await.unwrap();
    w.sim.open(t);
    w.at(t, 9, 50);
    h.morning_check(w.sim.dates[t]).await.unwrap();
    let held = w
        .store
        .positions("bot1", station_core::Mode::Paper)
        .unwrap();
    assert!(
        !held.is_empty(),
        "bot1 holds something after its first open"
    );
    h.engine
        .set_strategy_mode("bot1", station_core::Mode::Live, "test")
        .unwrap();
    assert!(!h.runs("bot1"));
    assert!(h.winding_down().contains("bot1"));
    let (_, version, json) = w
        .store
        .targets_for(
            "bot1",
            station_core::Mode::Paper,
            &w.sim.dates[t].to_string(),
        )
        .unwrap()
        .expect("the signals of the first open");
    let mut saved: serde_json::Value = serde_json::from_str(&json).unwrap();
    let core_held = held.iter().any(|p| p.symbol == "GLDM");
    saved["signals"]["core"] = serde_json::json!(if core_held { "QQQ" } else { "GLD" });
    let wants = saved["signals"]["want"].as_array().unwrap().len();
    saved["signals"]["want"] = serde_json::json!(vec![false; wants]);
    for (fund, px) in [("GLDM", 72.0), ("QQQM", 200.0)] {
        if saved["closes"].get(fund).is_none() {
            saved["closes"][fund] = serde_json::json!(px);
        }
    }
    assert!(
        w.store
            .save_targets(
                "bot1",
                station_core::Mode::Paper,
                &w.sim.dates[t].to_string(),
                &w.sim.dates[t + 1].to_string(),
                &version,
                &saved.to_string(),
            )
            .unwrap()
    );
    w.see(t);
    w.at(t, 16, 30);
    let text = h.evening(w.sim.dates[t]).await.unwrap();
    assert!(text.contains("only its exits run here"), "{text}");
    w.at(t + 1, 8, 45);
    let (text, sent) = h.pre_open(w.sim.dates[t + 1]).await.unwrap();
    let bot1: Vec<_> = sent.iter().filter(|x| x.strategy == "bot1").collect();
    assert!(!bot1.is_empty(), "the core's sell was due and went: {text}");
    for x in &bot1 {
        assert_eq!(x.intent.side, Side::Sell, "{text}");
    }
    assert!(
        text.contains("not sent: it is set to the other mode"),
        "the buy that was due was dropped, and said: {text}"
    );
    assert!(h.pre_open_done(w.sim.dates[t + 1]).unwrap(), "{text}");
    h.engine
        .set_strategy_mode("bot1", station_core::Mode::Paper, "test")
        .unwrap();
    assert!(h.winding_down().is_empty());
}

#[tokio::test]
async fn a_waiting_switch_sells_everything_at_the_next_open_then_flips() {
    let w = World::new(vec![]);
    let n = w.sim.dates.len();
    let t = n - 3;
    let h = w.host(w.at_open());
    w.see(t - 1);
    w.at(t - 1, 16, 30);
    h.evening(w.sim.dates[t - 1]).await.unwrap();
    w.at(t, 8, 45);
    h.pre_open(w.sim.dates[t]).await.unwrap();
    w.sim.open(t);
    w.at(t, 9, 50);
    h.morning_check(w.sim.dates[t]).await.unwrap();
    let held = w
        .store
        .positions("bot1", station_core::Mode::Paper)
        .unwrap();
    assert!(
        !held.is_empty(),
        "bot1 holds something after its first open"
    );
    let ai_before = w
        .store
        .positions("bot1_ai", station_core::Mode::Paper)
        .unwrap();
    let words = h
        .engine
        .request_mode("bot1", station_core::Mode::Live, "test")
        .unwrap();
    assert!(words.contains("switching to live"), "{words}");
    assert!(h.runs("bot1"), "still paper while it waits");
    assert_eq!(h.switching_away().len(), 1);
    let next = w.sim.dates[t + 1].to_string();
    w.store
        .add_instruction(
            "bot1",
            station_core::Mode::Paper,
            "hold_core",
            "",
            &next,
            &w.sim.dates[t + 2].to_string(),
            "test",
            "",
            "hold the core",
        )
        .unwrap();
    w.see(t);
    w.at(t, 16, 30);
    let text = h.evening(w.sim.dates[t]).await.unwrap();
    assert!(text.contains("bot1: switching to live once"), "{text}");
    w.at(t + 1, 8, 45);
    let (text, sent) = h.pre_open(w.sim.dates[t + 1]).await.unwrap();
    let mut bot1: Vec<(String, Side, u32, OrderKind)> = sent
        .iter()
        .filter(|x| x.strategy == "bot1")
        .map(|x| {
            (
                x.intent.symbol.clone(),
                x.intent.side,
                x.intent.shares,
                x.intent.kind,
            )
        })
        .collect();
    bot1.sort_by(|a, b| a.0.cmp(&b.0));
    let mut want: Vec<(String, Side, u32, OrderKind)> = held
        .iter()
        .map(|p| {
            (
                p.symbol.clone(),
                Side::Sell,
                p.shares as u32,
                OrderKind::MarketOnOpen,
            )
        })
        .collect();
    want.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(bot1, want, "{text}");
    assert!(
        sent.iter()
            .filter(|x| x.strategy == "bot1")
            .all(|x| x.outcome.starts_with("sent")),
        "{text}"
    );
    assert!(text.contains("bot1: switching to live: SELL"), "{text}");
    assert!(h.pre_open_done(w.sim.dates[t + 1]).unwrap(), "{text}");
    assert_eq!(
        h.engine.strategy_mode("bot1").unwrap(),
        station_core::Mode::Paper
    );
    w.sim.open(t + 1);
    w.at(t + 1, 9, 50);
    h.morning_check(w.sim.dates[t + 1]).await.unwrap();
    assert!(
        w.store
            .positions("bot1", station_core::Mode::Paper)
            .unwrap()
            .is_empty(),
        "nothing left behind on paper"
    );
    assert_eq!(
        h.engine.strategy_mode("bot1").unwrap(),
        station_core::Mode::Live
    );
    assert!(h.engine.waiting_switches().unwrap().is_empty());
    assert!(!h.runs("bot1") && h.winding_down().is_empty());
    assert_eq!(
        w.store
            .book("bot1", station_core::Mode::Live)
            .unwrap()
            .map(|b| b.money),
        Some(0.0)
    );
    assert!(h.runs("bot1_ai"));
    let ai = |sent: &[host::Sent]| -> Vec<(String, Side, u32, OrderKind)> {
        sent.iter()
            .filter(|x| x.strategy == "bot1_ai")
            .map(|x| {
                (
                    x.intent.symbol.clone(),
                    x.intent.side,
                    x.intent.shares,
                    x.intent.kind,
                )
            })
            .collect()
    };
    let ai_sent = ai(&sent);
    let ai_after = w
        .store
        .positions("bot1_ai", station_core::Mode::Paper)
        .unwrap();
    h.engine
        .set_strategy_mode("bot1", station_core::Mode::Paper, "test")
        .unwrap();
    let w2 = World::new(vec![]);
    let h2 = w2.host(w2.at_open());
    w2.see(t - 1);
    w2.at(t - 1, 16, 30);
    h2.evening(w2.sim.dates[t - 1]).await.unwrap();
    w2.at(t, 8, 45);
    h2.pre_open(w2.sim.dates[t]).await.unwrap();
    w2.sim.open(t);
    w2.at(t, 9, 50);
    h2.morning_check(w2.sim.dates[t]).await.unwrap();
    assert_eq!(
        w2.store
            .positions("bot1_ai", station_core::Mode::Paper)
            .unwrap(),
        ai_before
    );
    w2.see(t);
    w2.at(t, 16, 30);
    h2.evening(w2.sim.dates[t]).await.unwrap();
    w2.at(t + 1, 8, 45);
    let (_, sent2) = h2.pre_open(w2.sim.dates[t + 1]).await.unwrap();
    assert_eq!(ai_sent, ai(&sent2), "bot1_ai's orders as with no switch");
    w2.sim.open(t + 1);
    w2.at(t + 1, 9, 50);
    h2.morning_check(w2.sim.dates[t + 1]).await.unwrap();
    assert_eq!(
        ai_after,
        w2.store
            .positions("bot1_ai", station_core::Mode::Paper)
            .unwrap(),
        "bot1_ai's book as with no switch"
    );
}

struct Reads {
    sim: Arc<Sim>,
    account: String,
    n: AtomicUsize,
    accounts: AtomicUsize,
    fail_positions_at: AtomicUsize,
    positions_reads: AtomicUsize,
}

impl Reads {
    fn on(sim: &Arc<Sim>, account: &str) -> Self {
        Self {
            sim: sim.clone(),
            account: account.into(),
            n: AtomicUsize::new(0),
            accounts: AtomicUsize::new(0),
            fail_positions_at: AtomicUsize::new(0),
            positions_reads: AtomicUsize::new(0),
        }
    }
}

impl OrderPort for Reads {
    fn accounts_reported(&self) -> usize {
        self.accounts.load(Ordering::SeqCst).max(1)
    }
    async fn account(&self) -> BrokerResult<String> {
        self.n.fetch_add(1, Ordering::SeqCst);
        Ok(self.account.clone())
    }
    async fn preview_order(&self, _spec: &OrderSpec) -> BrokerResult<Preview> {
        panic!("paper-reset-books asked for a what-if")
    }
    async fn place_order(&self, _spec: &OrderSpec) -> BrokerResult<Placed> {
        panic!("paper-reset-books sent an order")
    }
    async fn cancel_order(&self, _order_id: i32) -> BrokerResult<String> {
        panic!("paper-reset-books sent a cancel")
    }
    async fn modify_order(&self, _change: &Change) -> BrokerResult<Placed> {
        panic!("paper-reset-books changed an order")
    }
    async fn open_orders(&self) -> BrokerResult<Vec<OpenOrder>> {
        self.n.fetch_add(1, Ordering::SeqCst);
        self.sim.open_orders().await
    }
    async fn completed_orders(&self) -> BrokerResult<Vec<OpenOrder>> {
        self.n.fetch_add(1, Ordering::SeqCst);
        self.sim.completed_orders().await
    }
    async fn executions(&self) -> BrokerResult<Vec<BrokerExecution>> {
        self.n.fetch_add(1, Ordering::SeqCst);
        self.sim.executions().await
    }
    async fn positions(&self) -> BrokerResult<Vec<BrokerPosition>> {
        self.n.fetch_add(1, Ordering::SeqCst);
        let k = self.positions_reads.fetch_add(1, Ordering::SeqCst) + 1;
        if self.fail_positions_at.load(Ordering::SeqCst) == k {
            return Err(broker::BrokerError::Timeout("positions".into()));
        }
        self.sim.positions().await
    }
    async fn daily_bars(&self, symbol: &str, days: u32) -> BrokerResult<Vec<Bar>> {
        self.sim.daily_bars(symbol, days).await
    }
    async fn adjusted_daily_bars(
        &self,
        symbol: &str,
        span: broker::BarSpan,
    ) -> BrokerResult<Vec<Bar>> {
        self.sim.adjusted_daily_bars(symbol, span).await
    }
}

#[tokio::test]
async fn paper_reset_books_says_an_error_after_the_write_and_refuses_two_accounts() {
    let w = World::new(vec![]);
    let (h, t) = reset_at_the_broker(&w).await;
    w.at(t, 10, 0);
    let money = money_of(&w);
    let tg = FakeMessenger::new(1);
    let two = Reads::on(&w.sim, "DU0000001");
    two.accounts.store(2, Ordering::SeqCst);
    let rows = every_row(&w.store);
    let l = host::reset::apply(&h.engine, &two, &money, &tg, h.now(), w.dir.path())
        .await
        .unwrap();
    let why = l.refusal.unwrap();
    assert!(why.contains("2 accounts"), "{why}");
    assert_eq!(every_row(&w.store), rows, "a refusal wrote");
    assert_eq!(two.n.load(Ordering::SeqCst), 1, "only the account was read");
    let reads = Reads::on(&w.sim, "DU0000001");
    reads.fail_positions_at.store(2, Ordering::SeqCst);
    let l = host::reset::apply(&h.engine, &reads, &money, &tg, h.now(), w.dir.path())
        .await
        .unwrap();
    assert_eq!(l.refusal, None);
    let text = l.lines.join("\n");
    assert!(text.contains("could not be read again"), "{text}");
    assert!(text.contains("Halt still on"), "{text}");
    let log =
        std::fs::read_to_string(w.dir.path().join("logs/paper/paper-reset-books.log")).unwrap();
    assert!(log.contains("could not be read again"), "{log}");
    assert!(holders(&w).is_empty(), "the write stands");
}

fn every_row(store: &Store) -> Vec<(String, Vec<serde_json::Map<String, serde_json::Value>>)> {
    let tables = store
        .query_json(
            "SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name",
            &[],
        )
        .unwrap();
    tables
        .into_iter()
        .map(|t| {
            let name = t["name"].as_str().unwrap().to_string();
            let rows = store
                .query_json(&format!("SELECT * FROM \"{name}\""), &[])
                .unwrap();
            (name, rows)
        })
        .collect()
}

fn rows_of(store: &Store, table: &str) -> Vec<serde_json::Map<String, serde_json::Value>> {
    store
        .query_json(&format!("SELECT * FROM {table} ORDER BY rowid"), &[])
        .unwrap()
}

async fn reset_at_the_broker(w: &World) -> (SimHost, usize) {
    let n = w.sim.dates.len();
    let s = n - DAYS;
    let h = w.host(w.at_open());
    w.see(s - 1);
    w.at(s - 1, 16, 30);
    h.evening(w.sim.dates[s - 1]).await.unwrap();
    w.at(s, 8, 45);
    h.pre_open(w.sim.dates[s]).await.unwrap();
    w.sim.open(s);
    w.see(s);
    w.at(s, 16, 30);
    h.evening(w.sim.dates[s]).await.unwrap();
    assert!(
        !w.store
            .all_positions(station_core::Mode::Paper)
            .unwrap()
            .is_empty()
    );
    w.sim.positions.lock().unwrap().clear();
    for o in w.sim.orders.lock().unwrap().iter_mut() {
        if o.status == "PreSubmitted" {
            o.status = "Cancelled";
        }
    }
    w.at(s + 1, 8, 45);
    h.pre_open(w.sim.dates[s + 1]).await.unwrap();
    (h, s + 1)
}

fn money_of(w: &World) -> BTreeMap<String, f64> {
    Settings::load(w.dir.path()).unwrap().system.paper_money
}

fn holders(w: &World) -> Vec<String> {
    let mut v: Vec<String> = w
        .store
        .all_positions(station_core::Mode::Paper)
        .unwrap()
        .into_iter()
        .map(|p| p.0)
        .collect();
    v.dedup();
    v
}

#[tokio::test]
async fn paper_reset_books_dry_run_reads_and_writes_nothing() {
    let w = World::new(vec![]);
    let (h, t) = reset_at_the_broker(&w).await;
    w.at(t, 10, 0);
    let held = holders(&w);
    let rows = every_row(&w.store);
    let placed = w.sim.placed.load(Ordering::SeqCst);
    let reads = Reads::on(&w.sim, "DU0000001");
    let l = host::reset::look(
        station_core::Mode::Paper,
        &reads,
        &w.store,
        &money_of(&w),
        h.now(),
    )
    .await
    .unwrap();
    let text = l.lines.join("\n");
    assert_eq!(l.refusal, None, "{text}");
    assert!(text.contains("holds nothing"), "{text}");
    for who in &held {
        assert!(text.contains(&format!("{who}: ")), "{text}");
        assert!(
            text.contains("closed out of the book at no trade"),
            "{text}"
        );
    }
    assert_eq!(l.resets.len(), held.len());
    let (lines, ok) = l.dry_run();
    assert!(ok);
    assert!(lines.last().unwrap().starts_with("Every condition holds"));
    assert_eq!(every_row(&w.store), rows, "the dry run wrote");
    assert_eq!(w.sim.placed.load(Ordering::SeqCst), placed);
    assert!(
        !w.dir
            .path()
            .join("logs/paper/paper-reset-books.log")
            .exists()
    );
}

#[tokio::test]
async fn the_paper_reset_refuses_while_the_me_book_holds_an_option() {
    let w = World::new(vec![]);
    let (h, t) = reset_at_the_broker(&w).await;
    w.at(t, 10, 0);
    let r = "meopt-20261202-756733123-BUY";
    let inserted = w
        .store
        .insert_option_order_with_own(
            &store::NewOptionOrder {
                strategy: "me".into(),
                mode: station_core::Mode::Paper,
                version: "v".into(),
                order_ref: r.into(),
                session_day: "2026-12-02".into(),
                contract: store::OptionContract {
                    con_id: 756733123,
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
                limit_price: 3.10,
            },
            None,
            "t",
        )
        .unwrap();
    assert!(
        matches!(inserted, store::OptionInsert::Inserted(_)),
        "{inserted:?}"
    );
    let reads = Reads::on(&w.sim, "DU0000001");
    let tg = FakeMessenger::new(1);
    let refused = |l: &host::reset::Look| l.refusal.clone().unwrap_or_default();
    let rows = every_row(&w.store);
    let l = host::reset::apply(&h.engine, &reads, &money_of(&w), &tg, h.now(), w.dir.path())
        .await
        .unwrap();
    assert!(
        refused(&l).contains(&format!("working option order {r}")),
        "{:?}",
        l.refusal
    );
    assert_eq!(every_row(&w.store), rows, "nothing written");
    w.store
        .update_option_order(station_core::Mode::Paper, r, "filled", Some(7), "test")
        .unwrap();
    w.store
        .record_option_fill(&store::OptionFill {
            mode: station_core::Mode::Paper,
            order_ref: r.into(),
            exec_id: "0001.01".into(),
            con_id: 756733123,
            side: Side::Buy,
            contracts: 1.0,
            price: 3.10,
            commission: 1.30,
            filled_at: "2026-12-02T15:01:00Z".into(),
        })
        .unwrap();
    let rows = every_row(&w.store);
    let l = host::reset::look(
        station_core::Mode::Paper,
        &reads,
        &w.store,
        &money_of(&w),
        h.now(),
    )
    .await
    .unwrap();
    assert!(
        refused(&l).contains("holds an option or has one working (1 of con id 756733123)"),
        "{:?}",
        l.refusal
    );
    let l = host::reset::apply(&h.engine, &reads, &money_of(&w), &tg, h.now(), w.dir.path())
        .await
        .unwrap();
    assert!(refused(&l).contains("Nothing changed"), "{:?}", l.refusal);
    assert_eq!(every_row(&w.store), rows, "nothing written");
    assert!(tg.sent().is_empty());
}

#[tokio::test]
async fn paper_reset_books_sets_flat_books_and_the_halts_clear_only_by_the_comparison() {
    let w = World::new(vec![]);
    let (h, t) = reset_at_the_broker(&w).await;
    w.at(t, 10, 0);
    let held = holders(&w);
    let mut halted: Vec<String> = w
        .store
        .halts(None, station_core::Mode::Paper)
        .unwrap()
        .into_iter()
        .map(|x| x.strategy)
        .collect();
    halted.sort();
    assert_eq!(halted, held, "the read-back halts the books that hold");
    let untouched: Vec<_> = w
        .store
        .books(station_core::Mode::Paper)
        .unwrap()
        .into_iter()
        .filter(|b| !held.contains(&b.strategy))
        .collect();
    assert!(untouched.iter().any(|b| b.strategy == "claude"));
    assert!(untouched.iter().any(|b| b.strategy == "me"));
    let (orders, fills) = (rows_of(&w.store, "orders"), rows_of(&w.store, "fills"));
    let interest = rows_of(&w.store, "interest");
    let placed = w.sim.placed.load(Ordering::SeqCst);
    let tg = FakeMessenger::new(1);
    let reads = Reads::on(&w.sim, "DU0000001");
    let l = host::reset::apply(&h.engine, &reads, &money_of(&w), &tg, h.now(), w.dir.path())
        .await
        .unwrap();
    let text = l.lines.join("\n");
    assert_eq!(l.refusal, None, "{text}");
    assert!(text.contains("they agree (both flat)"), "{text}");
    assert!(text.contains("Halts: none."), "{text}");
    for b in w.store.books(station_core::Mode::Paper).unwrap() {
        if held.contains(&b.strategy) {
            assert_eq!(b.cash, b.money, "{} is flat at its money", b.strategy);
            assert_eq!(b.money, 5000.0);
            assert_eq!(h.engine.overdraft(&b.strategy).unwrap(), 0.0);
        } else {
            assert!(untouched.contains(&b), "{} untouched", b.strategy);
        }
    }
    assert!(holders(&w).is_empty());
    assert_eq!(rows_of(&w.store, "orders"), orders);
    assert_eq!(rows_of(&w.store, "fills"), fills);
    assert_eq!(rows_of(&w.store, "interest"), interest);
    assert_eq!(w.sim.placed.load(Ordering::SeqCst), placed);
    let cleared = w
        .store
        .query_json(
            "SELECT strategy, cleared_by FROM halts WHERE reason = 'books_mismatch' ORDER BY strategy",
            &[],
        )
        .unwrap();
    assert_eq!(cleared.len(), held.len());
    assert!(cleared.iter().all(|r| r["cleared_by"] == "reconcile"));
    let changes = w
        .store
        .query_json(
            "SELECT before, after FROM changes WHERE what = 'paper_books_reset'",
            &[],
        )
        .unwrap();
    assert_eq!(changes.len(), held.len());
    assert!(changes[0]["after"].as_str().unwrap().contains("your word"));
    assert_eq!(tg.sent().len(), 1, "one Telegram line");
    assert!(tg.sent()[0].contains("no trade"));
    let log =
        std::fs::read_to_string(w.dir.path().join("logs/paper/paper-reset-books.log")).unwrap();
    assert!(log.contains("Written in one transaction"));

    let rows = every_row(&w.store);
    let again = host::reset::apply(&h.engine, &reads, &money_of(&w), &tg, h.now(), w.dir.path())
        .await
        .unwrap();
    assert!(
        again
            .refusal
            .as_deref()
            .unwrap()
            .contains("already reset today"),
        "{:?}",
        again.refusal
    );
    assert_eq!(every_row(&w.store), rows);
    let (lines, ok) = host::reset::look(
        station_core::Mode::Paper,
        &reads,
        &w.store,
        &money_of(&w),
        h.now(),
    )
    .await
    .unwrap()
    .dry_run();
    assert!(ok, "{lines:?}");
    assert_eq!(
        lines.last().unwrap(),
        "Books and broker agree (both flat); nothing to do."
    );

    w.see(t);
    w.at(t, 16, 30);
    let report = h.evening(w.sim.dates[t]).await.unwrap();
    assert!(!report.contains("Overdraft"), "{report}");
    w.at(t + 1, 8, 45);
    let (_, sent) = h.pre_open(w.sim.dates[t + 1]).await.unwrap();
    for who in &held {
        let mine: Vec<_> = sent.iter().filter(|x| &x.strategy == who).collect();
        assert!(!mine.is_empty(), "{who} plans nothing");
        assert!(
            mine.iter().all(|x| x.intent.side == Side::Buy),
            "{who}: {mine:?}"
        );
        assert!(
            mine.iter().all(|x| x.outcome.starts_with("sent")),
            "{mine:?}"
        );
        let core: Vec<_> = mine
            .iter()
            .filter(|x| ["QQQM", "GLDM"].contains(&x.intent.symbol.as_str()))
            .collect();
        assert_eq!(core.len(), 1, "{who}: {mine:?}");
        let v = core[0].intent.value();
        assert!(
            v <= 5000.0 && v > 5000.0 - core[0].intent.est_price - 20.0,
            "{who}'s core buy of ${v:.2} is not its whole money"
        );
    }
}

#[tokio::test]
async fn paper_reset_books_refuses_each_case_and_writes_nothing() {
    let w = World::new(vec![]);
    let (h, t) = reset_at_the_broker(&w).await;
    w.at(t, 10, 0);
    let money = money_of(&w);
    let tg = FakeMessenger::new(1);
    let reads = Reads::on(&w.sim, "DU0000001");
    async fn refusal(
        w: &World,
        h: &SimHost,
        reads: &Reads,
        money: &BTreeMap<String, f64>,
        tg: &FakeMessenger,
    ) -> String {
        let rows = every_row(&w.store);
        let l = host::reset::apply(&h.engine, reads, money, tg, h.now(), w.dir.path())
            .await
            .unwrap();
        assert_eq!(every_row(&w.store), rows, "a refusal wrote");
        l.refusal.expect("refused")
    }
    let held = holders(&w);

    w.sim.positions.lock().unwrap().insert("GLDM".into(), 1.0);
    let r = refusal(&w, &h, &reads, &money, &tg).await;
    assert!(r.contains("not empty") && r.contains("1 GLDM"), "{r}");
    let (lines, ok) =
        host::reset::look(station_core::Mode::Paper, &reads, &w.store, &money, h.now())
            .await
            .unwrap()
            .dry_run();
    assert!(!ok);
    assert!(
        lines
            .last()
            .unwrap()
            .starts_with("--apply would refuse: the broker's paper account is not empty"),
        "{lines:?}"
    );
    w.sim.positions.lock().unwrap().clear();
    w.sim.orders.lock().unwrap().push(SimOrder {
        id: 9001,
        parent: 0,
        r: "by-hand".into(),
        symbol: "GLDM".into(),
        side: Side::Buy,
        shares: 1.0,
        stop: None,
        status: "PreSubmitted",
    });
    let r = refusal(&w, &h, &reads, &money, &tg).await;
    assert!(r.contains("working order by-hand"), "{r}");
    w.sim.orders.lock().unwrap().retain(|o| o.r != "by-hand");

    let who = held[0].clone();
    let detail = w
        .store
        .halts(Some(&who), station_core::Mode::Paper)
        .unwrap()[0]
        .detail
        .clone();
    w.store
        .clear_halt(&who, station_core::Mode::Paper, "books_mismatch", "test")
        .unwrap();
    let r = refusal(&w, &h, &reads, &money, &tg).await;
    assert!(
        r.contains(&format!("{who} has no books_mismatch halt")),
        "{r}"
    );
    w.store
        .set_halt(&who, station_core::Mode::Paper, "books_mismatch", &detail)
        .unwrap();

    let today = w.sim.dates[t];
    w.store
        .insert_order(&store::NewOrder {
            strategy: "claude".into(),
            mode: station_core::Mode::Paper,
            version: "v".into(),
            order_ref: "claude-unsettled".into(),
            parent_ref: None,
            session_day: today.to_string(),
            symbol: "SPY".into(),
            side: Side::Buy,
            shares: 1.0,
            order_type: "LMT".into(),
            limit_price: Some(1.0),
            stop_price: None,
            est_price: 1.0,
        })
        .unwrap();
    let r = refusal(&w, &h, &reads, &money, &tg).await;
    assert!(r.contains("claude-unsettled (sending)"), "{r}");
    w.store
        .update_order(
            station_core::Mode::Paper,
            "claude-unsettled",
            "cancelled",
            None,
            "",
        )
        .unwrap();

    let mut other = money.clone();
    other.insert(who.clone(), 6000.0);
    let r = refusal(&w, &h, &reads, &other, &tg).await;
    assert!(
        r.contains("paper_money in config/system.yaml says $6000.00"),
        "{r}"
    );

    let log = w.dir.path().join("logs/paper/paper-reset-books.log");
    let _ = std::fs::remove_file(&log);
    let live = Reads::on(&w.sim, "U1234567");
    let r = refusal(&w, &h, &live, &money, &tg).await;
    assert!(r.contains("not a paper account"), "{r}");
    assert_eq!(live.n.load(Ordering::SeqCst), 1);
    assert!(!log.exists(), "a live account's refusal wrote the log");

    assert!(tg.sent().is_empty());
    assert!(!holders(&w).is_empty());
}

#[tokio::test]
async fn paper_reset_books_refuses_the_live_side_before_reading_or_writing() {
    let w = World::new(vec![]);
    let (_, t) = reset_at_the_broker(&w).await;
    w.at(t, 10, 0);
    let settings = Settings::load(w.dir.path()).unwrap();
    let c = w.clock.clone();
    let live = Engine::new(
        &settings,
        &station_core::LiveSwitch {
            mode: station_core::Mode::Live,
            mismatch: None,
        },
        w.store.clone(),
        w.sim.clone(),
        Arc::new(FakeMessenger::new(1)),
        Arc::new(move || *c.lock().unwrap()),
    )
    .unwrap();
    let _ = std::fs::remove_dir_all(w.dir.path().join("logs"));
    let rows = every_row(&w.store);
    let reads = Reads::on(&w.sim, "DU0000001");
    let tg = FakeMessenger::new(1);
    let now = *w.clock.lock().unwrap();
    let l = host::reset::apply(&live, &reads, &money_of(&w), &tg, now, w.dir.path())
        .await
        .unwrap();
    assert!(
        l.refusal.as_deref().unwrap().contains("paper only"),
        "{:?}",
        l.refusal
    );
    assert_eq!(reads.n.load(Ordering::SeqCst), 0, "read before refusing");
    assert_eq!(every_row(&w.store), rows, "wrote before refusing");
    assert!(!w.dir.path().join("logs").exists());
    let dry = host::reset::look(
        station_core::Mode::Live,
        &reads,
        &w.store,
        &money_of(&w),
        Utc::now(),
    )
    .await
    .unwrap();
    assert!(dry.refusal.is_some());
    let (lines, ok) = dry.dry_run();
    assert!(!ok && lines[0].starts_with("Refused: this is the live side"));
    assert_eq!(reads.n.load(Ordering::SeqCst), 0);
    assert!(tg.sent().is_empty());
}
