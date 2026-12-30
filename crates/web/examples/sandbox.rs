use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use alerts::FakeMessenger;
use broker::{
    BrokerExecution, BrokerPosition, BrokerResult, Change, OpenOrder, OrderSpec, Placed, Preview,
};
use chrono::{Datelike, NaiveDate};
use engine::{Engine, OrderPort};
use station_core::Settings;
use store::Store;

struct Fake;

fn bars() -> Vec<station_core::Bar> {
    bars_back(420)
}

fn bars_back(days: i64) -> Vec<station_core::Bar> {
    let mut out = vec![];
    let mut d = chrono::Utc::now().date_naive() - chrono::Duration::days(days);
    let end = chrono::Utc::now().date_naive();
    let mut p = 70.0_f64;
    let mut i = 0u32;
    while d < end {
        if d.weekday().num_days_from_monday() < 5 {
            i += 1;
            let w = ((i as f64) * 0.37).sin() * 0.8;
            let o = p;
            let c = p + w;
            out.push(station_core::Bar {
                date: d,
                open: o,
                high: o.max(c) + 0.6,
                low: o.min(c) - 0.6,
                close: c,
                volume: 1_000_000.0 + (i % 7) as f64 * 100_000.0,
            });
            p = c;
        }
        d += chrono::Duration::days(1);
    }
    out
}

fn history(size: broker::BarSize, span: broker::Span) -> Vec<broker::TimedBar> {
    use broker::SpanUnit as U;
    let n = span.count() as i64;
    if !size.intraday() {
        let days = match span.unit() {
            U::Seconds => 1,
            U::Days => n,
            U::Weeks => n * 7,
            U::Months => n * 31,
            U::Years => n * 366,
        };
        return bars_back(days)
            .into_iter()
            .map(|b| broker::TimedBar {
                at: broker::BarTime::Day(b.date),
                open: b.open,
                high: b.high,
                low: b.low,
                close: b.close,
                volume: b.volume,
            })
            .collect();
    }
    let sessions = match span.unit() {
        U::Seconds => 1,
        U::Days => n,
        U::Weeks => n * 5,
        U::Months => n * 21,
        U::Years => n * 252,
    };
    let step: i64 = match size {
        broker::BarSize::M1 => 1,
        broker::BarSize::M2 => 2,
        broker::BarSize::M3 => 3,
        broker::BarSize::M5 => 5,
        broker::BarSize::M10 => 10,
        broker::BarSize::M15 => 15,
        broker::BarSize::M30 => 30,
        broker::BarSize::H1 => 60,
        broker::BarSize::H2 => 120,
        broker::BarSize::H3 => 180,
        broker::BarSize::H4 => 240,
        broker::BarSize::D1 => 390,
    };
    let mut days = vec![];
    let mut d = chrono::Utc::now().date_naive();
    while (days.len() as i64) < sessions {
        if d.weekday().num_days_from_monday() < 5 {
            days.push(d);
        }
        d -= chrono::Duration::days(1);
    }
    days.reverse();
    let (mut out, mut p, mut i) = (vec![], 70.0_f64, 0u32);
    for d in days {
        let open = engine::calendar::ny_time(d, 9, 30).timestamp();
        let mut m = 0;
        while m < 390 {
            i += 1;
            let w = ((i as f64) * 0.37).sin() * 0.08;
            let (o, c) = (p, p + w);
            out.push(broker::TimedBar {
                at: broker::BarTime::At(open + m * 60),
                open: o,
                high: o.max(c) + 0.05,
                low: o.min(c) - 0.05,
                close: c,
                volume: 10_000.0 + (i % 7) as f64 * 1_000.0,
            });
            p = c;
            m += step;
        }
    }
    out
}

impl OrderPort for Fake {
    async fn account(&self) -> BrokerResult<String> {
        Ok("DU0000000".into())
    }
    async fn preview_order(&self, _s: &OrderSpec) -> BrokerResult<Preview> {
        Err(broker::BrokerError::Broker("sandbox: no orders".into()))
    }
    async fn place_order(&self, _s: &OrderSpec) -> BrokerResult<Placed> {
        Err(broker::BrokerError::Broker("sandbox: no orders".into()))
    }
    async fn cancel_order(&self, _id: i32) -> BrokerResult<String> {
        Err(broker::BrokerError::Broker("sandbox: no orders".into()))
    }
    async fn modify_order(&self, _c: &Change) -> BrokerResult<Placed> {
        Err(broker::BrokerError::Broker("sandbox: no orders".into()))
    }
    async fn open_orders(&self) -> BrokerResult<Vec<OpenOrder>> {
        Ok(vec![])
    }
    async fn completed_orders(&self) -> BrokerResult<Vec<OpenOrder>> {
        Ok(vec![])
    }
    async fn executions(&self) -> BrokerResult<Vec<BrokerExecution>> {
        Ok(vec![])
    }
    async fn positions(&self) -> BrokerResult<Vec<BrokerPosition>> {
        Ok(vec![])
    }
    async fn daily_bars(&self, s: &str, d: u32) -> BrokerResult<Vec<station_core::Bar>> {
        if let Some(e) = broker::days_refusal(d) {
            return Err(e);
        }
        if s == "ERR162" || s == "NOBARS" {
            return Err(broker::BrokerError::Broker("daily bars: [162] Historical Market Data Service error message:Trading TWS session is connected from a different IP address".into()));
        }
        Ok(bars())
    }
    async fn adjusted_daily_bars(
        &self,
        s: &str,
        span: broker::BarSpan,
    ) -> BrokerResult<Vec<station_core::Bar>> {
        if let Some(e) = broker::span_refusal(span) {
            return Err(e);
        }
        if s == "NOBARS" {
            return Err(broker::BrokerError::Broker("adjusted bars: [162] Historical Market Data Service error message:Trading TWS session is connected from a different IP address".into()));
        }
        Ok(bars())
    }
    async fn history_bars(
        &self,
        s: &str,
        size: broker::BarSize,
        span: broker::Span,
    ) -> BrokerResult<Vec<broker::TimedBar>> {
        if let Some(e) = broker::history_refusal(size, span) {
            return Err(e);
        }
        if !broker::PROBE
            .iter()
            .any(|p| p.size == size && p.span == span)
        {
            return Err(broker::BrokerError::Broker(format!(
                "{} bars over {}: never seen answered by the paper Gateway",
                size.sent(),
                span.sent()
            )));
        }
        if s == "ERR162" || s == "NOBARS" {
            return Err(broker::BrokerError::Broker(format!(
                "{} bars: [162] Historical Market Data Service error message:Trading TWS session is connected from a different IP address",
                size.sent()
            )));
        }
        Ok(history(size, span))
    }
    async fn quote(&self, _s: &str) -> BrokerResult<broker::Quote> {
        Ok(broker::Quote {
            last: Some(72.0),
            close: Some(71.5),
            data_type: Some("delayed (sandbox)".into()),
            ..Default::default()
        })
    }
    async fn news_providers(&self) -> BrokerResult<Vec<broker::NewsProvider>> {
        Ok(vec![])
    }
    async fn news(
        &self,
        _symbol: &str,
        _p: &[String],
        _n: u8,
        _d: u16,
    ) -> BrokerResult<Vec<broker::Headline>> {
        Ok(vec![])
    }
    async fn details(&self, s: &str, _t: &str) -> BrokerResult<Vec<broker::ContractInfo>> {
        Ok(vec![broker::ContractInfo {
            symbol: s.into(),
            sec_type: "STK".into(),
            stock_type: "ETF".into(),
            long_name: "A SANDBOX FUND".into(),
            primary_exchange: "ARCA".into(),
            currency: "USD".into(),
            category: String::new(),
            order_types: vec![],
        }])
    }
}

struct Askj;

/// The recorded answer to one of the sentences for a bot, and to the answer to its question;
/// any other sentence is no wish for a bot.
fn bot_answer(asked: &str) -> String {
    let all = [
        include_str!("../tests/alpaca/bots_said.json"),
        include_str!("../tests/alpaca/bots_typed.json"),
    ];
    let all = all.map(|t| serde_json::from_str::<Vec<serde_json::Value>>(t).unwrap_or_default());
    let said = |v: &serde_json::Value| v["said"].as_str().is_some_and(|s| asked.contains(s));
    // The longest one that is in it: "hey bot" is a sentence of its own.
    let all = all.into_iter().flatten().rev().filter(said);
    let Some(row) = all.max_by_key(|v| v["said"].as_str().map(str::len)) else {
        return "{\"kind\":\"none\"}".into();
    };
    let then = Some(&row["then"]).filter(|t| t.is_object() && asked.contains("The user's answer:"));
    then.unwrap_or(&row)["answer"].to_string()
}

impl web::chat::ChatModel for Askj {
    fn model(&self) -> String {
        "sandbox".into()
    }
    fn call(
        &self,
        body: &serde_json::Value,
        _betas: &[&str],
        _on_text: &mut dyn FnMut(&str),
    ) -> Result<claude::Streamed, claude::StreamError> {
        let content = body["messages"][0]["content"].as_str().unwrap_or("");
        let told = body["system"].as_str().unwrap_or("");
        note_call("AskJ", &told.chars().take(40).collect::<String>());
        let asked = content
            .split_once("idea:\n")
            .map_or(content, |(_, w)| w)
            .to_string();
        let rule = body["system"]
            .as_str()
            .is_some_and(|s| s.contains("You turn the user's trading idea"));
        let bot = body["system"]
            .as_str()
            .is_some_and(|s| s.starts_with("You read one sentence"));
        let of = |start: &str| {
            body["system"]
                .as_str()
                .is_some_and(|s| s.starts_with(start))
        };
        let text = if bot {
            bot_answer(content)
        } else if of("You are AskJ, inside a trader's screen.") {
            made_up_inplay::words(content)
        } else if of("You are ASKJ Live Tape") {
            "Buyers are taking the ask while the book stays thin above the price. The spread is one cent.".into()
        } else if rule {
            let (family, ticker) = if asked.contains("three") {
                ("THREE-DOWN", "SPY")
            } else if asked.contains("XLK") {
                ("DIP-BUY", "XLK")
            } else {
                ("DIP-BUY", "SPY")
            };
            serde_json::json!({"fits": !asked.contains("poetry"), "family": family, "ticker": ticker, "said": {}, "why": "sandbox"})
                .to_string()
        } else {
            if asked.contains("Fed") {
                std::thread::sleep(std::time::Duration::from_secs(600));
            }
            "Gold rose this month as the dollar weakened and real yields fell [1].\n\nSources:\n1. Gold and the dollar (sandbox) — https://example.com/gold".into()
        };
        Ok(claude::Streamed {
            content: vec![serde_json::json!({"type": "text", "text": text})],
            stop_reason: "end_turn".into(),
            model: "sandbox".into(),
            usage: claude::Usage {
                input: 1500,
                output: 200,
                cache_read: 0,
                cache_write: 0,
                web_searches: 0,
                ..Default::default()
            },
            ..Default::default()
        })
    }
}

fn research_data(root: &Path, project: &Path) -> anyhow::Result<()> {
    let start = NaiveDate::from_ymd_opt(2019, 6, 3).expect("date");
    let end = NaiveDate::from_ymd_opt(2025, 6, 30).expect("date");
    let mut s = std::collections::BTreeMap::new();
    s.insert(
        "SPY".to_string(),
        backtest::desk::made_up_bars(start, end, true),
    );
    s.insert(
        "XLK".to_string(),
        backtest::desk::made_up_bars(start, end, false),
    );
    backtest::desk::write_prices(&root.join("data/prices.parquet"), &s)?;
    std::fs::create_dir_all(root.join("results"))?;
    for f in ["ideas.csv", "engine_check.json"] {
        let _ = std::fs::copy(
            project.join("results").join(f),
            root.join("results").join(f),
        );
    }
    Ok(())
}

fn research_seeds<P: OrderPort + 'static, M: alerts::Messenger + Clone + 'static>(
    app: &web::App<P, M>,
) -> anyhow::Result<()> {
    let store = &app.host.engine.store;
    let idea = |words: &str, family: &str, ticker: &str| -> anyhow::Result<()> {
        let params = backtest::desk::defaults(family)?;
        let spec = strategies::rules::RuleSpec::new(family, ticker, params);
        let filled: serde_json::Map<String, serde_json::Value> = spec
            .params
            .keys()
            .map(|k| {
                (
                    k.clone(),
                    serde_json::json!({"from": "default", "why": format!("Sandbox: {family}'s own default.")}),
                )
            })
            .collect();
        store.research_add(&store::NewTry {
            kind: "idea".into(),
            words: words.into(),
            family: family.into(),
            ticker: ticker.into(),
            settings: serde_json::to_string(&spec.params)?,
            filled: serde_json::Value::Object(filled).to_string(),
            version_id: spec.version_id()?,
            state: "queued".into(),
            ..Default::default()
        })?;
        Ok(())
    };
    let question = |words: &str| -> anyhow::Result<()> {
        store.research_add(&store::NewTry {
            kind: "question".into(),
            words: words.into(),
            state: "queued".into(),
            ..Default::default()
        })?;
        Ok(())
    };
    idea(
        "Buy SPY when it dips hard but is still in an uptrend.",
        "DIP-BUY",
        "SPY",
    )?;
    idea("Buy XLK when it dips hard in an uptrend.", "DIP-BUY", "XLK")?;
    question("What moved gold this month?")?;
    question("How has XLC done the week after a Fed meeting?")?;
    idea("Buy SPY after three down days.", "THREE-DOWN", "SPY")?;
    Ok(())
}

/// `SANDBOX_KEEP=<folder>` keeps the data there, so that a second start finds what the first one
/// left. Only an empty folder or one of the sandbox's own: a .env is written in it.
fn kept_folder() -> anyhow::Result<Option<PathBuf>> {
    let Some(dir) = std::env::var_os("SANDBOX_KEEP").map(PathBuf::from) else {
        return Ok(None);
    };
    std::fs::create_dir_all(&dir)?;
    let mark = dir.join("made-by-the-sandbox");
    let empty = std::fs::read_dir(&dir)?.next().is_none();
    anyhow::ensure!(
        empty || mark.exists(),
        "SANDBOX_KEEP: only an empty folder or the sandbox's own"
    );
    std::fs::write(mark, "")?;
    Ok(Some(dir))
}

/// `SANDBOX_CALLS=<path>`: a line for every request a made-up broker, price source or AskJ gets,
/// so that they can be counted.
fn note_call(who: &str, what: &str) {
    use std::io::Write as _;
    static FILE: std::sync::OnceLock<Option<std::fs::File>> = std::sync::OnceLock::new();
    let file = FILE.get_or_init(|| {
        let path = std::env::var_os("SANDBOX_CALLS")?;
        let mut o = std::fs::OpenOptions::new();
        o.create(true).append(true).open(path).ok()
    });
    if let Some(mut f) = file.as_ref() {
        let at = chrono::Utc::now().timestamp_millis();
        let _ = f.write_all(format!("{at} {who} {what}\n").as_bytes());
    }
}

/// The part of an address after the host, without its questions.
fn path_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let rest = rest.find('/').map_or("", |i| &rest[i..]);
    rest.split('?').next().unwrap_or("")
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let port: u16 = std::env::args()
        .nth(1)
        .and_then(|p| p.parse().ok())
        .unwrap_or(8791);
    anyhow::ensure!(port != web::PORT, "never the live screen's port");
    let gone_after = tempfile::tempdir()?;
    let kept = kept_folder()?;
    let dir = kept.as_deref().unwrap_or(gone_after.path());
    let again = dir.join("data/station.db").exists();
    let project = std::env::var_os("SANDBOX_CONFIG_FROM")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."));
    std::fs::create_dir_all(dir.join("config"))?;
    std::fs::create_dir_all(dir.join("data"))?;
    for f in ["system.yaml", "research.yaml", "tested.yaml"] {
        std::fs::copy(project.join("config").join(f), dir.join("config").join(f))?;
    }
    std::fs::write(dir.join("config/exclusions.yaml"), "items: []\n")?;
    std::fs::write(dir.join(".env"), "")?;
    let settings = Settings::load(dir)?;
    let store = Arc::new(Store::open(&dir.join("data/station.db"))?);
    let msgs = Arc::new(FakeMessenger::new(1));
    let clock = clock_from_env()?;
    let engine = Engine::new(
        &settings,
        &settings.live_switch(),
        store,
        Arc::new(Fake),
        msgs.clone(),
        clock.clone(),
    )?;
    let strategies = host::bot1_strategies(&settings)?;
    let told = msgs.clone();
    let h = host::Host::new(settings, Arc::new(engine), strategies, msgs, clock.clone())?;
    let me = h.engine.claim("me")?;
    if std::env::args().nth(2).as_deref() == Some("reconcile") {
        made_up_mismatch(&h).await?;
    }
    let kalshi_fake = kalshi::fake::Fake::start();
    kalshi::fake::point(dir, &kalshi_fake.base);
    kalshi_fake.instrument();
    kalshi_fake.finder();
    let pem = {
        use ed25519_dalek::pkcs8::EncodePrivateKey as _;
        ed25519_dalek::SigningKey::from_bytes(&[9; 32])
            .to_pkcs8_pem(Default::default())
            .map_err(|e| anyhow::anyhow!("{e}"))?
            .to_string()
    };
    kalshi::save_key(
        dir,
        kalshi::Site::Demo,
        "7a1e0c2d-aaaa-4bbb-8ccc-0123456789ab",
        &pem,
    )
    .map_err(anyhow::Error::msg)?;
    let address = format!("http://127.0.0.1:{port}");
    research_data(dir, &project)?;
    let app = web::app(Arc::new(h), me, &address)?;
    app.set_chat_model(Arc::new(Askj));
    if !again {
        research_seeds(&app)?;
        app.add_made_up_key("MacBook Touch ID", "device", 21, true)?;
        app.add_made_up_key("YubiKey 5C", "security_key", 22, false)?;
        app.add_made_up_key("Mac app", "mac_app", 23, true)?;
    }
    web::research::start(&app);
    app.answer_tests_here();
    if let Some(p) = std::env::var_os("SANDBOX_GATEWAY") {
        app.moomoo.gateway().use_place(p.into());
    }
    let extra = std::env::args().nth(2);
    if extra.as_deref() == Some("alpaca") {
        made_up_alpaca::start(dir, &app, &clock)?;
        print_told(told.clone());
    }
    if extra.as_deref() == Some("webull") {
        made_up_webull::start(dir, &app, &clock)?;
        print_told(told.clone());
    }
    if matches!(extra.as_deref(), Some("schwab" | "alpaca" | "webull")) {
        made_up_schwab::start(dir, &app, clock.clone())?;
    } else {
        app.schwab
            .use_client(schwab::Client::with(Arc::new(made_up_schwab::Nothing)));
    }
    if std::env::args().nth(2).as_deref() == Some("logins") {
        made_up_logins(dir, &app)?;
    }
    if !matches!(extra.as_deref(), Some("alpaca" | "webull")) {
        made_up_alpaca::exit_prices(&app, &clock);
        print_told(told.clone());
    }
    made_up_halts(app.clone(), clock.clone());
    made_up_inplay::start(dir, &app, &clock)?;
    if let Some(path) = std::env::var_os("SANDBOX_NEWS") {
        tokio::spawn(news_by_hand(app.clone(), clock.clone(), path.into()));
    }
    // They watch while a session is on: `SANDBOX_AT=2026-12-28T10:00` starts in one.
    web::bots::start(&app);
    app.use_halt_lines(Arc::new(made_up_halt_line));
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let listener = tokio::net::TcpListener::bind(addr).await?;
    eprintln!("sandbox: serving on {address} (store in {})", dir.display());
    axum::serve(
        listener,
        web::router(app).into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await?;
    let _ = NaiveDate::MIN;
    Ok(())
}

/// What would go to Telegram, on this terminal.
fn print_told(msgs: Arc<FakeMessenger>) {
    std::thread::spawn(move || {
        let mut n = 0;
        loop {
            for t in msgs.sent().iter().skip(n) {
                eprintln!("sandbox: Telegram would say: {t}");
                n += 1;
            }
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
    });
}

/// A halt list with BRKW on it since a moment before the start, read every minute as the real one
/// is.
fn made_up_halts<P: OrderPort + 'static, M: alerts::Messenger + Clone + 'static>(
    app: web::App<P, M>,
    clock: engine::Clock,
) {
    let (day, at) = engine::calendar::ny(clock() - chrono::Duration::minutes(2));
    std::thread::spawn(move || {
        loop {
            let xml = format!(
                "<rss version=\"2.0\" xmlns:ndaq=\"http://www.nasdaqtrader.com/\"><channel>\
                 <pubDate>{}</pubDate><ndaq:numItems>1</ndaq:numItems><item><title>BRKW</title>\
                 <ndaq:HaltDate>{}</ndaq:HaltDate><ndaq:HaltTime>{}</ndaq:HaltTime>\
                 <ndaq:IssueSymbol>BRKW</ndaq:IssueSymbol><ndaq:IssueName>Brackwell Mining</ndaq:IssueName>\
                 <ndaq:Market>NASDAQ</ndaq:Market><ndaq:ReasonCode>LUDP</ndaq:ReasonCode>\
                 <ndaq:ResumptionDate></ndaq:ResumptionDate>\
                 <ndaq:ResumptionQuoteTime></ndaq:ResumptionQuoteTime>\
                 <ndaq:ResumptionTradeTime></ndaq:ResumptionTradeTime></item></channel></rss>",
                clock().format("%a, %d %b %Y %H:%M:%S GMT"),
                day.format("%m/%d/%Y"),
                at.format("%H:%M:%S%.3f"),
            );
            let feed = news::FEEDS.iter().find(|f| f.code == "NASDAQ-HALTS");
            match news::parse_halts(feed.expect("the halt list"), &xml, false) {
                Ok(list) => web::halts::list_for_tests(&app, list),
                Err(e) => eprintln!("sandbox: the made-up halt list: {e:#}"),
            }
            std::thread::sleep(std::time::Duration::from_secs(60));
        }
    });
}

/// `SANDBOX_AT=2026-12-23T10:00` starts the app's clock at that New York time.
fn clock_from_env() -> anyhow::Result<engine::Clock> {
    let Some(at) = std::env::var_os("SANDBOX_AT") else {
        return Ok(Arc::new(chrono::Utc::now));
    };
    let at = chrono::NaiveDateTime::parse_from_str(&at.to_string_lossy(), "%Y-%m-%dT%H:%M")?;
    let t = chrono::Timelike::hour(&at);
    let start = engine::calendar::ny_time(at.date(), t, chrono::Timelike::minute(&at));
    let ahead = start - chrono::Utc::now();
    Ok(Arc::new(move || chrono::Utc::now() + ahead))
}

/// A price file, `SYMBOL price` a line, moves a stock by hand: `SANDBOX_PRICES=<path>`. It is read
/// again for every price; `SYMBOL:close price` is yesterday's close.
fn price(sym: &str, now: f64) -> f64 {
    let by_hand = std::env::var_os("SANDBOX_PRICES")
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| {
            t.lines().find_map(|l| {
                let (k, v) = l.split_once(' ')?;
                (k == sym).then(|| v.trim().parse().ok())?
            })
        });
    by_hand
        .or_else(|| made_up_inplay::close(sym.strip_suffix(":close")?))
        .unwrap_or_else(|| made_up_schwab::px(sym, now))
}

/// Headlines by hand: `SANDBOX_NEWS=<path>`, a file of `SYMBOL The headline` lines. A line added to
/// it arrives within a second, as a story WireAlpha lists for the first time and published then; with
/// `SANDBOX_NEWS_PACE=live` at WireAlpha's own pace. Between the symbols (`WXYZ,ABCD`) and the headline
/// may stand `by=alpaca` or `by=marketnews` for a story of theirs, `ago=90` for one published 90
/// minutes ago, and a change, `+12.4%`: the stock is on the scanner too then, and the story waits
/// for that: the scanner looks for stocks once a minute. While the last line is `! HTTP 503`,
/// MarketNewsAPI answers with that.
async fn news_by_hand<P: OrderPort + 'static, M: alerts::Messenger + Clone + 'static>(
    app: web::App<P, M>,
    clock: engine::Clock,
    path: std::path::PathBuf,
) {
    let on = web::scanner::engine::Settings {
        on: true,
        ..Default::default()
    };
    let store = &app.host.engine.store;
    let _ = store.set_scanner_setting("on", "true", "sandbox");
    let movers = Arc::new(Movers::default());
    let from = web::scanner::feed::Sources {
        market_wide: vec![movers.clone()],
        sweep: None,
        prints: movers.clone(),
        history: movers.clone(),
        float: movers.clone(),
        news: movers.clone(),
        instrument: None,
        overnight: None,
    };
    let live_pace = std::env::var("SANDBOX_NEWS_PACE").is_ok_and(|v| v == "live");
    let mut out: Vec<(String, String, serde_json::Value)> = vec![];
    loop {
        let now = clock();
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let lines: Vec<ByHand> = text.lines().filter_map(line_by_hand).collect();
        for l in &lines {
            if let Some(c) = l.change {
                let mut all = movers.0.lock().unwrap();
                all.entry(l.symbols[0].to_string()).or_default().0 = c;
            }
        }
        if !movers.0.lock().unwrap().is_empty() {
            app.scanner_step(&from, &on, now);
        }
        for l in lines {
            let waits = l.change.is_some() && !movers.0.lock().unwrap()[l.symbols[0]].1;
            if waits || out.iter().any(|(k, ..)| k == l.line) {
                continue;
            }
            let n = out.len();
            let at = (now - chrono::Duration::minutes(l.ago)).to_rfc3339();
            let story = if l.by == "marketnews" {
                let text = l.symbols.iter().map(|t| format!("(Nasdaq: {t})"));
                serde_json::json!({
                    "id": format!("art_{n}"),
                    "title": l.headline,
                    "source": {"domain": "globenewswire.com"},
                    "url": format!("https://www.globenewswire.com/made-up-{n}"),
                    "published_at": at,
                    "ingested_at": at,
                    "body": format!("{}: {}", l.headline, text.collect::<Vec<_>>().join(" ")),
                    "publisher": "A made-up company",
                    "summary": format!("In short: {}.", l.headline),
                    "sentiment": {"headline": {"score": 0.41}, "body": {"score": -0.07}},
                })
            } else if l.by == "alpaca" {
                serde_json::json!({
                    "id": 1000 + n,
                    "headline": l.headline,
                    "source": "benzinga",
                    "symbols": l.symbols,
                    "url": format!("https://www.benzinga.com/made-up-{n}"),
                    "created_at": at,
                    "updated_at": at,
                })
            } else {
                let tickers = l.symbols.iter();
                serde_json::json!({
                    "id": format!("sandbox-{n}"),
                    "title": l.headline,
                    "source": "prnewswire",
                    "tickers": tickers.map(|t| serde_json::json!({"exchange": "NASDAQ", "ticker": t})).collect::<Vec<_>>(),
                    "url": format!("https://www.prnewswire.com/made-up-{n}"),
                    "published_at": at,
                })
            };
            out.push((l.line.to_string(), l.by.to_string(), story));
        }
        let newest = |by: &str| -> Vec<_> {
            let of = out.iter().rev().filter(|(_, b, _)| b == by);
            of.take(50).map(|(.., s)| s).collect()
        };
        let answer = |v: serde_json::Value| move |_| Ok(v.to_string().into_bytes());
        let listed = newest("alpaca");
        if !listed.is_empty() {
            let page = answer(serde_json::json!({"news": listed}));
            app.press_round_with(&web::newsfeed::ALPACA, page).await;
        }
        let listed = newest("marketnews");
        let down = text.lines().last().and_then(|l| l.strip_prefix("! "));
        if !listed.is_empty() || down.is_some() {
            let page = serde_json::json!({"data": listed}).to_string();
            let said = down.map_or(Ok(page.into_bytes()), |why| Err(why.to_string()));
            let no_limit = || Ok(br#"{"data":{"plan":"pro"}}"#.to_vec());
            app.marketnews_round_with(no_limit, move |_, _| said.clone())
                .await;
        }
        let page = answer(serde_json::json!({"data": newest("wirealpha"), "offset": 0}));
        let wait = app.press_round_with(&web::newsfeed::WIREALPHA, page).await;
        let soon = std::time::Duration::from_secs(1);
        tokio::time::sleep(if live_pace { wait } else { soon }).await;
    }
}

struct ByHand<'a> {
    line: &'a str,
    symbols: Vec<&'a str>,
    change: Option<f64>,
    by: &'a str,
    /// Minutes since it was published.
    ago: i64,
    headline: &'a str,
}

fn line_by_hand(line: &str) -> Option<ByHand<'_>> {
    let (symbols, mut rest) = line.split_once(' ').filter(|(s, _)| *s != "!")?;
    let mut of = ByHand {
        line,
        symbols: symbols.split(',').collect(),
        change: None,
        by: "wirealpha",
        ago: 0,
        headline: "",
    };
    while let Some((word, more)) = rest.split_once(' ') {
        if let Some(c) = word.strip_suffix('%').and_then(|c| c.parse().ok()) {
            of.change = Some(c);
        } else if let Some(by) = word.strip_prefix("by=") {
            of.by = by;
        } else if let Some(m) = word.strip_prefix("ago=").and_then(|m| m.parse().ok()) {
            of.ago = m;
        } else {
            break;
        }
        rest = more;
    }
    of.headline = rest;
    Some(of)
}

/// Stocks for the scanner: the change today, and true once the scanner has taken it.
#[derive(Default)]
struct Movers(std::sync::Mutex<std::collections::BTreeMap<String, (f64, bool)>>);

impl web::scanner::feed::Feed for Movers {
    fn name(&self) -> &'static str {
        "made up"
    }
    fn discover(
        &self,
        now: chrono::DateTime<chrono::Utc>,
    ) -> Result<Vec<web::scanner::feed::Found>, String> {
        let mut out = vec![];
        for (sym, (change, taken)) in self.0.lock().unwrap().iter_mut() {
            *taken = true;
            let last = 5.0 * (1.0 + *change / 100.0);
            out.push(web::scanner::feed::Found {
                symbol: sym.clone(),
                feed: self.name(),
                rank: None,
                at: now,
                print: Some(web::scanner::feed::Print {
                    symbol: sym.clone(),
                    last: Some(last),
                    bid: Some(last - 0.01),
                    ask: Some(last + 0.01),
                    prev_close: Some(5.0),
                    change_pct: Some(*change),
                    volume: Some(2_000_000.0),
                    high: Some(last),
                    low: Some(5.0),
                    open: Some(5.0),
                    week52_high: None,
                    week52_low: None,
                    regular_last: None,
                    print_at: Some(now),
                    realtime: Some(true),
                    exchange: Some("NASDAQ".into()),
                    asset_sub_type: None,
                    source: self.name(),
                    tape: web::scanner::feed::Tape::Whole,
                    read_at: now,
                }),
            });
        }
        Ok(out)
    }
}

/// Halt lines around the made-up price of up to half a minute ago: official ones for ABCD, LMNO
/// halted, WXYZ without any, and worked out ones for every other stock.
fn made_up_halt_line(
    sym: &str,
    now: chrono::DateTime<chrono::Utc>,
) -> Result<serde_json::Value, String> {
    use engine::luld;
    if sym == "WXYZ" {
        return Err("No trades in the last 5 minutes.".into());
    }
    let at = now.timestamp().div_euclid(30) * 30;
    let price = luld::micros(price(sym, at as f64)).ok_or("No live trades for it yet.")?;
    let width = luld::width(price, Some(luld::Tier::Two), luld::late(now))
        .ok_or("Yesterday's close is not known yet.")?;
    let b = width.bands(price);
    Ok(serde_json::json!({
        "up": luld::text(b.up),
        "down": b.down.map(luld::text),
        "src": if sym == "ABCD" { "official" } else { "worked out" },
        "at": chrono::DateTime::from_timestamp(at, 0),
        "pct": width.percent(price),
        "halted": sym == "LMNO",
    }))
}

fn made_up_logins<P: OrderPort + 'static, M: alerts::Messenger + Clone + 'static>(
    root: &Path,
    app: &web::App<P, M>,
) -> anyhow::Result<()> {
    std::fs::write(
        root.join(".env"),
        "TELEGRAM_BOT_TOKEN=1234567890:MADEUPmadeupMADEUPmadeupMADEUP12345\n\
         TELEGRAM_CHAT_ID=-1000000001\n\
         BIGDATA_API_KEY=made-up-bigdata-key-0001\n\
         IBKR_PAPER_ACCOUNT=DU0000000\n",
    )?;
    app.set_tested_for_tests("telegram", true);
    app.set_tested_for_tests("bigdata", false);
    app.set_tested_for_tests("kalshi_demo", true);
    Ok(())
}

async fn made_up_mismatch<P: OrderPort + 'static, M: alerts::Messenger + Clone + 'static>(
    h: &host::Host<P, M>,
) -> anyhow::Result<()> {
    let store = &h.engine.store;
    for (s, r) in [("bot1", "made-up-1"), ("bot1_ai", "made-up-2")] {
        store.insert_order(&store::NewOrder {
            strategy: s.into(),
            mode: station_core::Mode::Paper,
            version: "made-up".into(),
            order_ref: r.into(),
            parent_ref: None,
            session_day: "2026-11-30".into(),
            symbol: "GLDM".into(),
            side: station_core::Side::Buy,
            shares: 69.0,
            order_type: "MOO".into(),
            limit_price: None,
            stop_price: None,
            est_price: 71.5,
        })?;
        store.record_fill(&store::Fill {
            mode: station_core::Mode::Paper,
            order_ref: r.into(),
            exec_id: format!("{r}-x"),
            symbol: "GLDM".into(),
            side: station_core::Side::Buy,
            shares: 69.0,
            price: 71.5,
            commission: 0.35,
            filled_at: "2026-11-30T14:30:00Z".into(),
        })?;
    }
    h.engine.sync().await?;
    Ok(())
}

mod made_up_schwab {
    use std::collections::HashMap;
    use std::path::Path;
    use std::sync::Arc;

    use chrono::{DateTime, Datelike, NaiveDate, Utc};
    use engine::calendar;
    use serde_json::{Value, json};

    /// On the app's own clock, so a day set by hand has quotes of that day.
    struct MadeUp(engine::Clock);

    fn query(url: &str) -> HashMap<String, String> {
        url.split_once('?')
            .map(|(_, q)| q)
            .unwrap_or("")
            .split('&')
            .filter_map(|kv| {
                let (k, v) = kv.split_once('=')?;
                Some((k.to_string(), schwab::words::decode(v)?))
            })
            .collect()
    }

    fn base(sym: &str) -> f64 {
        if let Some(s) = super::made_up_inplay::of(sym) {
            return s.price;
        }
        let h = sym
            .bytes()
            .fold(7u64, |a, b| a.wrapping_mul(31).wrapping_add(b as u64));
        60.0 + (h % 540) as f64
    }

    pub fn px(sym: &str, t: f64) -> f64 {
        let b = base(sym.trim_end_matches(":close"));
        b * (1.0 + 0.012 * (t / 5400.0).sin() + 0.002 * (t / 300.0).sin()) + 0.04 * (t / 7.0).sin()
    }

    fn candle(sym: &str, a: i64, secs: i64, stamp_ms: i64) -> Value {
        let samples: Vec<f64> = (0..=4)
            .map(|k| px(sym, (a + secs * k / 4) as f64))
            .collect();
        let hi = samples.iter().cloned().fold(f64::MIN, f64::max);
        let lo = samples.iter().cloned().fold(f64::MAX, f64::min);
        json!({"open": samples[0], "high": hi, "low": lo, "close": samples[4],
               "volume": 1000 + (a / 60 % 97) * 37, "datetime": stamp_ms})
    }

    fn trading_days_back(from: NaiveDate, n: usize) -> Vec<NaiveDate> {
        let mut out = vec![];
        let mut d = from;
        while out.len() < n {
            let trading = if (from - d).num_days() > 400 {
                d.weekday().num_days_from_monday() < 5
            } else {
                calendar::is_trading_day(d)
            };
            if trading {
                out.push(d);
            }
            d = d.pred_opt().expect("date");
        }
        out.reverse();
        out
    }

    fn last_trade(now: DateTime<Utc>) -> DateTime<Utc> {
        if calendar::is_open(now) {
            return now;
        }
        let (mut d, _) = calendar::ny(now);
        loop {
            let close = calendar::ny_time(d, 15, 59) + chrono::Duration::seconds(59);
            if calendar::is_trading_day(d) && close <= now {
                return close;
            }
            d = d.pred_opt().expect("date");
        }
    }

    fn history(q: &HashMap<String, String>, now: DateTime<Utc>) -> Value {
        let sym = q.get("symbol").cloned().unwrap_or_default();
        let period: usize = q.get("period").and_then(|p| p.parse().ok()).unwrap_or(1);
        let today = calendar::ny(now).0;
        let mut candles = vec![];
        if q.get("frequencyType").map(String::as_str) == Some("minute") {
            let step: i64 = q.get("frequency").and_then(|f| f.parse().ok()).unwrap_or(1) * 60;
            let ext = q.get("needExtendedHoursData").map(String::as_str) == Some("true");
            let days = match q.get("startDate").and_then(|s| s.parse::<i64>().ok()) {
                Some(ms) => {
                    let n = (now.timestamp_millis() - ms) / 86_400_000;
                    trading_days_back(today, (n as usize * 5 / 7).max(1))
                }
                None => trading_days_back(today, period),
            };
            for d in days {
                let (from, to) = if ext {
                    (calendar::ny_time(d, 7, 0), calendar::ny_time(d, 20, 0))
                } else {
                    (calendar::ny_time(d, 9, 30), calendar::ny_time(d, 16, 0))
                };
                let mut t = from.timestamp();
                while t < to.timestamp() && t <= now.timestamp() {
                    candles.push(candle(&sym, t, step, t * 1000));
                    t += step;
                }
            }
        } else {
            let n = match q.get("periodType").map(String::as_str) {
                Some("year") => period * 252,
                _ => period * 21,
            };
            for d in trading_days_back(today.pred_opt().expect("date"), n) {
                let open = calendar::ny_time(d, 9, 30).timestamp();
                candles.push(candle(
                    &sym,
                    open,
                    390 * 60,
                    calendar::ny_time(d, 1, 0).timestamp_millis(),
                ));
            }
        }
        json!({"symbol": sym, "empty": candles.is_empty(), "candles": candles})
    }

    fn quotes(q: &HashMap<String, String>, now: DateTime<Utc>) -> Value {
        let at = last_trade(now);
        let t = at.timestamp() as f64;
        let day = calendar::ny(at).0;
        let open = calendar::ny_time(day, 9, 30).timestamp();
        let prev = trading_days_back(day.pred_opt().expect("date"), 1)[0];
        let mut out = serde_json::Map::new();
        for s in q
            .get("symbols")
            .map(String::as_str)
            .unwrap_or("")
            .split(',')
        {
            if s.is_empty() {
                continue;
            }
            if s == "ETF" || s.starts_with("ZZ") {
                out.entry("errors")
                    .or_insert_with(|| json!({"invalidSymbols": []}))["invalidSymbols"]
                    .as_array_mut()
                    .expect("list")
                    .push(json!(s));
                continue;
            }
            if s == "NOQT" {
                out.insert(s.to_string(), json!({
                    "symbol": s, "assetMainType": "EQUITY", "assetSubType": "ETF",
                    "reference": {"description": "Made-up Fund With No Prices", "exchangeName": "Made-up Exchange"},
                }));
                continue;
            }
            if schwab::trade::osi(s).is_some() {
                let last = 2.0 + (base(s) % 600.0) / 100.0;
                out.insert(s.to_string(), json!({
                    "symbol": s, "assetMainType": "OPTION", "realtime": true,
                    "quote": {"lastPrice": last, "bidPrice": last - 0.05, "askPrice": last + 0.05, "quoteTime": now.timestamp_millis()},
                    "reference": {"description": format!("Made-up option {s}"), "exchangeName": "Made-up Options Exchange"},
                }));
                continue;
            }
            let last = super::price(s, t);
            let close = super::made_up_inplay::close(s)
                .unwrap_or_else(|| px(s, calendar::ny_time(prev, 16, 0).timestamp() as f64));
            let name = super::made_up_inplay::of(s)
                .map_or_else(|| format!("Made-up {s} Fund"), |s| s.name.to_string());
            let seen: Vec<f64> = (open..=at.timestamp())
                .step_by(300)
                .map(|x| px(s, x as f64))
                .chain([last])
                .collect();
            out.insert(s.to_string(), json!({
                "symbol": s, "assetMainType": "EQUITY", "realtime": true, "quoteType": "NBBO",
                "quote": {
                    "lastPrice": last, "bidPrice": last - 0.01, "askPrice": last + 0.01, "bidSize": 3, "askSize": 5,
                    "mark": last, "openPrice": px(s, open as f64),
                    "highPrice": seen.iter().cloned().fold(f64::MIN, f64::max),
                    "lowPrice": seen.iter().cloned().fold(f64::MAX, f64::min),
                    "closePrice": close, "netChange": last - close, "netPercentChange": (last - close) / close * 100.0,
                    "totalVolume": 1_000_000 + (at.timestamp() % 86_400) * 11,
                    "quoteTime": now.timestamp_millis(), "tradeTime": at.timestamp_millis(),
                },
                "regular": {"regularMarketLastPrice": last, "regularMarketTradeTime": at.timestamp_millis()},
                "assetSubType": "ETF",
                "reference": {"description": name, "exchange": "P", "exchangeName": "Made-up Exchange"},
            }));
        }
        Value::Object(out)
    }

    fn fridays(now: DateTime<Utc>) -> Vec<NaiveDate> {
        let mut d = calendar::ny(now).0;
        let mut out = vec![];
        while out.len() < 8 {
            if d.weekday() == chrono::Weekday::Fri {
                out.push(d);
            }
            d = d.succ_opt().expect("date");
        }
        out
    }

    fn chain(q: &HashMap<String, String>, now: DateTime<Utc>) -> Value {
        let sym = q.get("symbol").cloned().unwrap_or_default();
        let date = q.get("fromDate").cloned().unwrap_or_default();
        let n: i64 = q
            .get("strikeCount")
            .and_then(|s| s.parse().ok())
            .unwrap_or(10);
        let p = px(&sym, last_trade(now).timestamp() as f64);
        let step = if p < 50.0 {
            1.0
        } else if p < 200.0 {
            2.5
        } else {
            5.0
        };
        let center = (p / step).round() * step;
        let exp = NaiveDate::parse_from_str(&date, "%Y-%m-%d").unwrap_or(calendar::ny(now).0);
        let days = (exp - calendar::ny(now).0).num_days().max(0);
        let years = (days.max(1) as f64) / 365.0;
        let (mut calls, mut puts) = (serde_json::Map::new(), serde_json::Map::new());
        for k in -n..=n {
            let strike = center + k as f64 * step;
            for (call, map) in [(true, &mut calls), (false, &mut puts)] {
                let intrinsic = if call {
                    (p - strike).max(0.0)
                } else {
                    (strike - p).max(0.0)
                };
                let tv =
                    p * 0.18 * years.sqrt() * (-((strike - p) / (p * 0.08)).powi(2)).exp() + 0.02;
                let mid = intrinsic + tv;
                let d_call = (0.5 + (p - strike) / (p * 0.12)).clamp(0.01, 0.99);
                let kind = if call { 'C' } else { 'P' };
                map.insert(format!("{strike:.1}"), json!([{
                    "putCall": if call { "CALL" } else { "PUT" },
                    "symbol": format!("{sym:<6}{}{kind}{:08}", exp.format("%y%m%d"), (strike * 1000.0) as i64),
                    "description": format!("{sym} {} {strike} {}", exp.format("%b %d %Y"), if call { "Call" } else { "Put" }),
                    "bid": (mid - 0.05).max(0.01), "ask": mid + 0.05, "last": mid, "mark": mid,
                    "bidSize": 10, "askSize": 12, "totalVolume": 50 + (strike as i64 % 37) * 13,
                    "openInterest": 400 + (strike as i64 % 53) * 71,
                    "volatility": 16.0 + ((strike - p) / p * 100.0).abs() * 0.8,
                    "delta": if call { d_call } else { d_call - 1.0 },
                    "gamma": 0.04 * (-((strike - p) / (p * 0.05)).powi(2)).exp(),
                    "theta": -tv / days.max(1) as f64, "vega": tv * 0.2, "rho": if call { 0.05 } else { -0.05 },
                    "inTheMoney": intrinsic > 0.0, "strikePrice": strike,
                    "expirationDate": format!("{date}T20:00:00.000+00:00"), "daysToExpiration": days,
                    "multiplier": 100.0, "theoreticalOptionValue": mid, "timeValue": tv, "intrinsicValue": intrinsic,
                    "quoteTimeInLong": now.timestamp_millis(), "tradeTimeInLong": now.timestamp_millis(),
                }]));
            }
        }
        let key = format!("{date}:{days}");
        let mut call_map = serde_json::Map::new();
        call_map.insert(key.clone(), Value::Object(calls));
        let mut put_map = serde_json::Map::new();
        put_map.insert(key, Value::Object(puts));
        json!({
            "symbol": sym, "status": "SUCCESS", "isDelayed": false, "underlyingPrice": p,
            "underlying": {"last": p, "bid": p - 0.01, "ask": p + 0.01, "mark": p, "quoteTime": now.timestamp_millis()},
            "callExpDateMap": call_map, "putExpDateMap": put_map,
        })
    }

    static PLACED: std::sync::Mutex<Vec<Value>> = std::sync::Mutex::new(Vec::new());

    fn resp(status: u16, body: Value, location: Option<String>) -> schwab::Resp {
        schwab::Resp {
            status,
            body: if body.is_null() {
                String::new()
            } else {
                body.to_string()
            },
            location,
        }
    }

    fn account(req: &schwab::Req, path: &str, now: DateTime<Utc>) -> Option<schwab::Resp> {
        const HASHES: [&str; 2] = ["MADEUPHASHONE0001", "MADEUPHASHTWO0002"];
        if path == schwab::ACCOUNT_NUMBERS_PATH {
            return Some(resp(
                200,
                json!([{"accountNumber": "90000123", "hashValue": HASHES[0]}, {"accountNumber": "90000456", "hashValue": HASHES[1]}]),
                None,
            ));
        }
        let rest = path.strip_prefix(schwab::ACCOUNT_PATH)?;
        let (hash, tail) = rest.split_once('/').unwrap_or((rest, ""));
        if !HASHES.contains(&hash) {
            return Some(resp(
                404,
                json!({"message": "made up: no such account"}),
                None,
            ));
        }
        let ords = ["ord", "ers"].concat();
        let mut placed = PLACED.lock().expect("made up");
        let order_of = |n: u64, body: &Value, status: &str| {
            let leg = &body["orderLegCollection"][0];
            json!({
                "orderId": n, "status": status, "enteredTime": now.format("%Y-%m-%dT%H:%M:%S+0000").to_string(),
                "orderType": body["orderType"], "duration": body["duration"], "session": "NORMAL",
                "price": body["price"].as_str().and_then(|p| p.parse::<f64>().ok()),
                "quantity": leg["quantity"], "filledQuantity": 0, "remainingQuantity": leg["quantity"],
                "cancelable": status == "WORKING", "orderLegCollection": [leg],
            })
        };
        let out = match (req.method, tail) {
            ("GET", "") if hash == HASHES[1] => {
                json!({"securitiesAccount": {"type": "CASH", "accountNumber": "90000456", "positions": [],
                    "currentBalances": {"cashAvailableForTrading": 0.0, "buyingPower": 0.0}}})
            }
            ("POST", "previewOrder") if hash == HASHES[1] => {
                json!({
                    "orderId": 0,
                    "orderStrategy": {"accountNumber": "90000456", "orderBalance": {"orderValue": 12.34, "projectedBuyingPower": -12.35, "projectedAvailableFund": -12.35, "projectedCommission": 0.0}},
                    "orderValidationResult": {"warns": [], "rejects": [{"message": "Made up: You do not have enough available cash/buying power for this order. This made-up sentence goes on to be long, so the Journal's row must wrap inside its box at any width rather than run past its right edge."}]},
                })
            }
            ("GET", "") => {
                json!({"securitiesAccount": {"type": "MARGIN", "accountNumber": "90000123", "positions": [
                    {"longQuantity": 10.0, "shortQuantity": 0.0, "averagePrice": 70.1, "marketValue": 715.0, "currentDayProfitLoss": 2.0, "instrument": {"symbol": "GLDM", "assetType": "EQUITY"}},
                    {"longQuantity": 3.0, "shortQuantity": 0.0, "averagePrice": 590.0, "marketValue": 1800.0, "instrument": {"symbol": "SPY", "assetType": "EQUITY"}},
                ]}})
            }
            ("POST", "previewOrder") => {
                let b: Value =
                    serde_json::from_str(req.json.as_deref().unwrap_or("{}")).unwrap_or_default();
                let leg = &b["orderLegCollection"][0];
                let q = leg["quantity"].as_f64().unwrap_or(0.0);
                let p = b["price"]
                    .as_str()
                    .and_then(|p| p.parse::<f64>().ok())
                    .unwrap_or(100.0);
                let m = if leg["instrument"]["assetType"] == "OPTION" {
                    100.0
                } else {
                    1.0
                };
                json!({
                    "orderId": 0,
                    "orderStrategy": {"accountNumber": "90000123", "orderBalance": {"orderValue": q * p * m, "projectedBuyingPower": 10_000.0 - q * p * m, "projectedAvailableFund": 10_000.0 - q * p * m, "projectedCommission": 0.0}},
                    "orderValidationResult": {"warns": [{"message": "A made-up warning from the sandbox's made-up Schwab"}], "rejects": []},
                    "commissionAndFee": {"commission": {"commissionLegs": [{"commissionValues": [{"value": if m > 1.0 { 0.65 * q } else { 0.0 }, "type": "COMMISSION"}]}]}, "fee": {"feeLegs": [{"feeValues": [{"value": 0.01, "type": "SEC_FEE"}]}]}},
                })
            }
            ("POST", t) if t == ords => {
                let b: Value =
                    serde_json::from_str(req.json.as_deref().unwrap_or("{}")).unwrap_or_default();
                let n = 1_000_000 + placed.len() as u64;
                placed.push(order_of(n, &b, "WORKING"));
                return Some(resp(
                    201,
                    Value::Null,
                    Some(format!(
                        "{}{}{hash}/{ords}/{n}",
                        schwab::BASE,
                        schwab::ACCOUNT_PATH
                    )),
                ));
            }
            ("GET", t) if t == ords => Value::Array(placed.clone()),
            ("GET", t) | ("DELETE", t) if t.starts_with(&format!("{ords}/")) => {
                let id: u64 = t[ords.len() + 1..].parse().ok()?;
                let Some(o) = placed.iter_mut().find(|o| o["orderId"] == id) else {
                    return Some(resp(
                        404,
                        json!({"message": "made up: no such order"}),
                        None,
                    ));
                };
                if req.method == "DELETE" {
                    o["status"] = json!("CANCELED");
                    o["cancelable"] = json!(false);
                    return Some(resp(200, Value::Null, None));
                }
                o.clone()
            }
            _ => return Some(resp(404, json!({"message": "made up: not answered"}), None)),
        };
        Some(resp(200, out, None))
    }

    impl schwab::Transport for MadeUp {
        fn call(&self, req: &schwab::Req) -> Result<schwab::Resp, String> {
            let now = (self.0)();
            let path = req
                .url
                .strip_prefix(schwab::BASE)
                .unwrap_or("")
                .split('?')
                .next()
                .unwrap_or("");
            super::note_call("Schwab", &format!("{} {path}", req.method));
            let q = query(&req.url);
            if let Some(r) = account(req, path, now) {
                return Ok(r);
            }
            let body = match path {
                p if p == schwab::TOKEN_PATH => json!({
                    "expires_in": 1800, "token_type": "Bearer", "scope": "api",
                    "access_token": "MADE-UP-ACCESS", "refresh_token": "MADE-UP-REFRESH",
                }),
                p if p == schwab::QUOTES_PATH => quotes(&q, now),
                p if p == schwab::PRICE_HISTORY_PATH => history(&q, now),
                p if p == schwab::market::EXPIRATIONS_PATH => json!({
                    "expirationList": fridays(now).iter().map(|d| json!({
                        "expirationDate": d.to_string(),
                        "daysToExpiration": (*d - calendar::ny(now).0).num_days(),
                        "expirationType": if (15..=21).contains(&d.day()) { "S" } else { "W" },
                        "standard": true,
                    })).collect::<Vec<_>>(),
                }),
                p if p == schwab::market::CHAINS_PATH => chain(&q, now),
                p if p == schwab::market::HOURS_PATH => {
                    let d = q.get("date").cloned().unwrap_or_default();
                    json!({"equity": {"EQ": {"isOpen": true, "sessionHours": {
                        "preMarket": [{"start": format!("{d}T07:00:00-05:00"), "end": format!("{d}T09:30:00-05:00")}],
                        "regularMarket": [{"start": format!("{d}T09:30:00-05:00"), "end": format!("{d}T16:00:00-05:00")}],
                        "postMarket": [{"start": format!("{d}T16:00:00-05:00"), "end": format!("{d}T20:00:00-05:00")}],
                    }}}})
                }
                _ => {
                    return Ok(schwab::Resp {
                        status: 404,
                        body: r#"{"errors":[{"status":"404","title":"Not Found"}]}"#.into(),
                        location: None,
                    });
                }
            };
            Ok(schwab::Resp {
                status: 200,
                body: body.to_string(),
                location: None,
            })
        }
    }

    pub struct Nothing;

    impl schwab::Transport for Nothing {
        fn call(&self, _: &schwab::Req) -> Result<schwab::Resp, String> {
            Err("the sandbox: nothing reaches Schwab".into())
        }
    }

    pub fn start<P: engine::OrderPort + 'static, M: alerts::Messenger + Clone + 'static>(
        root: &Path,
        app: &web::App<P, M>,
        clock: engine::Clock,
    ) -> anyhow::Result<()> {
        schwab::keep::save_app(root, "MADE-UP-CLIENT-ID", "MADE-UP-CLIENT-SECRET")
            .map_err(anyhow::Error::msg)?;
        let client = schwab::Client::with(Arc::new(MadeUp(clock.clone())));
        schwab::auth::sign_in(
            root,
            &client,
            "MADE-UP-CODE",
            "https://127.0.0.1",
            &[],
            Utc::now(),
        )
        .map_err(|e| anyhow::anyhow!(e.words()))?;
        app.schwab.use_client(client.clone());
        let date = calendar::ny(clock()).0.to_string();
        let mut v =
            schwab::market::probe(root, &client, &date, &Utc::now, &|_| {}, &mut |_| {}, None);
        // By the made-up clock, as its candles are: else the short ones would not be offered.
        v["written"] = json!(clock().to_rfc3339());
        v["made_up"] = json!("the sandbox's made-up Schwab, not a real probe");
        schwab::market::write_probe(root, &date, &v).map_err(anyhow::Error::msg)?;
        eprintln!("sandbox: a made-up Schwab is signed in (nothing reaches Schwab)");
        Ok(())
    }
}

/// Alpaca paper and live on the crate's own fake: orders fill at made-up prices, and nothing
/// reaches Alpaca. The trading switches start off, as after an install.
mod made_up_alpaca {
    use std::path::Path;
    use std::sync::Arc;
    use std::time::Duration;

    use alpaca::fake::Fake;
    use engine::calendar::{Phase, session_phase};
    use serde_json::{Value, json};
    use web::exits::Source;

    /// Now, or while the market is closed the last minute it was open.
    fn last_open(clock: &engine::Clock) -> chrono::DateTime<chrono::Utc> {
        let mut t = clock();
        while session_phase(t) == Phase::Closed {
            t -= chrono::Duration::minutes(1);
        }
        t
    }

    pub fn seconds(clock: &engine::Clock) -> f64 {
        clock().timestamp_millis() as f64 / 1000.0
    }

    /// Fills what the price has reached: a market order at once in regular hours, a limit once
    /// the other side is at it.
    fn fill_due(fake: &Fake, clock: &engine::Clock) {
        for o in fake.open_now() {
            let text = |k: &str| o[k].as_str().unwrap_or("").to_string();
            let num = |k: &str| text(k).parse::<f64>().ok();
            let (id, sym, buys) = (text("id"), text("symbol"), text("side") == "buy");
            if o["status"] == "pending_cancel" {
                let _ = fake.move_to(&id, "canceled");
                continue;
            }
            let open = engine::calendar::is_open(clock());
            let late = o["extended_hours"] == true && session_phase(clock()) != Phase::Closed;
            if sym.contains('/') || !(open || late) {
                continue;
            }
            let mid = super::price(&sym, seconds(clock));
            let now = if buys { mid + 0.01 } else { mid - 0.01 };
            let limit = num("limit_price");
            if limit.is_some_and(|l| if buys { l < now } else { l > now }) {
                continue;
            }
            let qty = match num("qty") {
                Some(q) => q - num("filled_qty").unwrap_or(0.0),
                None => num("notional").unwrap_or(0.0) / now,
            };
            let _ = fake.fill(&id, qty, (now * 10_000.0).round() / 10_000.0);
        }
    }

    pub fn start<P: engine::OrderPort + 'static, M: alerts::Messenger + Clone + 'static>(
        root: &Path,
        app: &web::App<P, M>,
        clock: &engine::Clock,
    ) -> anyhow::Result<()> {
        std::fs::write(
            root.join(".env"),
            "ALPACA_KEY_ID=PKMADEUPALPACAKEY001\nALPACA_SECRET_KEY=MADEUPalpacaMADEUP0001abcdefghijklmnopqr\n\
             ALPACA_LIVE_KEY_ID=AKMADEUPLIVEKEYID01\nALPACA_LIVE_SECRET_KEY=MADEUPliveMADEUP00001abcdefghijklmnopqrs\n",
        )?;
        let (paper, live) = (Arc::new(Fake::paper()), Arc::new(Fake::paper()));
        live.set_number("MADEUP0001");
        for (fake, sym, qty) in [(&paper, "ABCD", 100.0), (&live, "ABCD", 40.0)] {
            fake.hold(
                sym,
                qty,
                (super::price(sym, seconds(clock)) * 0.98 * 100.0).round() / 100.0,
            );
        }
        let (p, l) = (paper.clone(), live.clone());
        app.alpaca
            .use_client(Arc::new(move |k| alpaca::Client::with(k, p.clone())));
        app.alpaca.use_live_client(Arc::new(move |k| {
            alpaca::Client::with_mode(alpaca::Mode::Live, k, l.clone())
        }));
        app.alpaca
            .use_coin_quotes(Arc::new(|_: &Path, _: alpaca::Mode, _: &str| {
                Err("no coin quotes in the sandbox".into())
            }));
        let c = clock.clone();
        app.alpaca_market
            .use_snapshots(Arc::new(move |syms: &[String], feed: &str| {
                super::note_call("quotes", &format!("{feed} {}", syms.join(",")));
                let at = c().to_rfc3339();
                let rows: serde_json::Map<String, Value> = syms
                    .iter()
                    .map(|s| {
                        let mid = super::price(s, seconds(&c));
                        let to = |x: f64| (x * 100.0).round() / 100.0;
                        let day = json!({"o": to(mid * 0.99), "h": to(mid * 1.01), "l": to(mid * 0.98), "c": to(mid), "v": 1_000_000});
                        (
                            s.clone(),
                            json!({
                                "latestTrade": {"p": to(mid), "s": 100, "t": at},
                                "latestQuote": {"bp": to(mid - 0.01), "ap": to(mid + 0.01), "bs": 5, "as": 5, "t": at},
                                "dailyBar": day, "prevDailyBar": day,
                            }),
                        )
                    })
                    .collect();
                Ok(Value::Object(rows).to_string().into_bytes())
            }));
        let (c, held) = (clock.clone(), paper.clone());
        std::thread::spawn(move || {
            let mut noted = [0, 0];
            loop {
                for (fake, n) in [&paper, &live].into_iter().zip(&mut noted) {
                    fill_due(fake, &c);
                    let sent = fake.sent.lock().expect("fake");
                    for s in &sent[*n..] {
                        super::note_call(
                            "Alpaca",
                            &format!("{} {}", s.method, super::path_of(&s.url)),
                        );
                    }
                    *n = sent.len();
                }
                std::thread::sleep(Duration::from_millis(300));
            }
        });
        exit_prices(app, clock);
        held.hold("QMVR", 40.0, 4.92);
        web::alpaca_ticket::start(app);
        eprintln!(
            "sandbox: a made-up Alpaca, paper and live (nothing reaches Alpaca); its stops are watched"
        );
        Ok(())
    }

    /// The stops' own prices, a source each as the real ones have them: every exchange by day,
    /// the overnight feed by night. Set before their watcher starts, so it never asks another.
    pub fn exit_prices<P: engine::OrderPort + 'static, M: alerts::Messenger + Clone + 'static>(
        app: &web::App<P, M>,
        clock: &engine::Clock,
    ) {
        let c = clock.clone();
        app.use_exit_quotes(Arc::new(move |src, syms: &[String]| {
            let at = last_open(&c);
            let night = session_phase(at) == Phase::Night;
            if src
                != (if night {
                    Source::Overnight
                } else {
                    Source::Sip
                })
            {
                return Err("not in the sandbox".into());
            }
            super::note_call("prices", &syms.join(","));
            let at = at.to_rfc3339();
            let row = |s: &String| {
                let mid = super::price(s, seconds(&c));
                let to = |x: f64| (x * 100.0).round() / 100.0;
                let close = super::price(&format!("{s}:close"), 0.0);
                let v = json!({
                    "latestTrade": {"p": to(mid), "s": 100, "t": at},
                    "latestQuote": {"bp": to(mid - 0.01), "ap": to(mid + 0.01), "t": at},
                    "dailyBar": {"t": at, "c": to(mid)},
                    "prevDailyBar": {"t": at, "c": to(close)},
                });
                (s.clone(), v)
            };
            Ok(syms.iter().map(row).collect())
        }));
    }
}

mod made_up_webull {
    use std::path::Path;
    use std::sync::Arc;
    use std::time::Duration;

    use engine::calendar::{Phase, is_open, session_phase};
    use serde_json::Value;
    use webull::fake::{CASH_ACCOUNT, Cancels, Fake, MARGIN_ACCOUNT};

    use super::made_up_alpaca::{exit_prices, seconds};

    /// The hours an order was sent for: Webull's reads do not say them.
    fn session(fake: &Fake, cid: &str) -> String {
        let sent = fake.sent.lock().expect("fake");
        let bodies = sent.iter().rev().filter_map(|s| s.body.as_deref());
        bodies
            .filter(|b| b.contains(cid))
            .filter_map(|b| serde_json::from_str::<Value>(b).ok())
            .find_map(|b| {
                let s = &b["new_orders"][0]["support_trading_session"];
                s.as_str().map(str::to_string)
            })
            .unwrap_or_default()
    }

    /// Fills what the price has reached, in the hours the order is for.
    fn fill_due(fake: &Fake, clock: &engine::Clock) {
        let now = clock();
        for o in fake.open_now() {
            let text = |k: &str| o[k].as_str().unwrap_or("").to_string();
            let num = |k: &str| text(k).parse::<f64>().unwrap_or(0.0);
            let (cid, buys) = (text("client_order_id"), text("side") == "BUY");
            if fake.cancel_asked(&cid) {
                continue;
            }
            let works = match session(fake, &cid).as_str() {
                "ALL" => !matches!(session_phase(now), Phase::Closed | Phase::Night),
                "NIGHT" => session_phase(now) == Phase::Night,
                _ => is_open(now),
            };
            let mid = super::price(&text("symbol"), seconds(clock));
            let at = if buys { mid + 0.01 } else { mid - 0.01 };
            let limit = num("limit_price");
            let reached = if buys { limit >= at } else { limit <= at };
            if works && (text("order_type") == "MARKET" || reached) {
                let left = num("quantity") - num("filled_quantity");
                let _ = fake.fill(&cid, left, (at * 10_000.0).round() / 10_000.0);
            }
        }
    }

    /// How long an access lasts once approved, in minutes: `SANDBOX_ACCESS_FOR=5` shows one that
    /// ends.
    fn access_for() -> i64 {
        let set = std::env::var("SANDBOX_ACCESS_FOR").ok();
        set.and_then(|m| m.parse().ok()).unwrap_or(15 * 24 * 60)
    }

    pub fn start<P: engine::OrderPort + 'static, M: alerts::Messenger + Clone + 'static>(
        root: &Path,
        app: &web::App<P, M>,
        clock: &engine::Clock,
    ) -> anyhow::Result<()> {
        std::fs::write(
            root.join(".env"),
            "WEBULL_APP_KEY=MADEUPAPPKEY00000001\nWEBULL_APP_SECRET=MADEUPwebullMADEUP0001abcdefghijklmnopqr\n\
             WEBULL_LIVE_APP_KEY=MADEUPLIVEKEY0000001\nWEBULL_LIVE_APP_SECRET=MADEUPliveMADEUP00001abcdefghijklmnopqrs\n",
        )?;
        let (paper, live) = (Arc::new(Fake::sandbox()), Arc::new(Fake::sandbox()));
        let paid = (super::price("ABCD", seconds(clock)) * 0.98 * 100.0).round() / 100.0;
        for fake in [&paper, &live] {
            let c = clock.clone();
            fake.use_clock(Arc::new(move || c().timestamp_millis()));
            fake.cancels(Cancels::AfterReads(1));
            fake.hold(CASH_ACCOUNT, "ABCD", 100.0, paid);
            fake.hold(MARGIN_ACCOUNT, "ABCD", 40.0, paid);
            // Listed under the stock's own symbol, and none of its shares.
            fake.hold_option(MARGIN_ACCOUNT, "ABCD", 2.0, 3.0);
        }
        let (p, l) = (paper.clone(), live.clone());
        app.webull
            .use_client(Arc::new(move |k| webull::Client::with(k, p.clone())));
        app.webull.use_live_client(Arc::new(move |k| {
            webull::Client::with_mode(webull::Mode::Live, k, l.clone())
        }));
        let (c, held) = (clock.clone(), paper.clone());
        std::thread::spawn(move || {
            let mut noted = [0, 0];
            loop {
                for (fake, n) in [&paper, &live].into_iter().zip(&mut noted) {
                    fill_due(fake, &c);
                    let sent = fake.sent.lock().expect("fake");
                    for s in &sent[*n..] {
                        super::note_call(
                            "Webull",
                            &format!("{} {}", s.method, super::path_of(&s.url)),
                        );
                    }
                    *n = sent.len();
                }
                std::thread::sleep(Duration::from_millis(300));
                if live.token_waits() {
                    std::thread::sleep(Duration::from_secs(3));
                    let ends = c() + chrono::Duration::minutes(access_for());
                    live.token_is("NORMAL", ends.timestamp_millis());
                    eprintln!("sandbox: the made-up Webull app approved the access");
                }
            }
        });
        exit_prices(app, clock);
        held.hold(CASH_ACCOUNT, "QMVR", 40.0, 4.92);
        web::webull_ticket::start(app);
        eprintln!(
            "sandbox: a made-up Webull, paper and live (nothing reaches Webull); its stops are watched"
        );
        Ok(())
    }
}

/// Made-up stocks for AskJ's list: QMVR with a sell wall, 40 shares of it held on paper (a stop on
/// them is set by hand), PLMF with news, GRTW, and BRKW halted with a book that stands still. The
/// books and trades come as Schwab's stream sends them, while Schwab is signed in.
mod made_up_inplay {
    use std::path::Path;
    use std::time::Duration;

    use chrono::Utc;
    use serde_json::{Value, json};

    pub struct Stock {
        sym: &'static str,
        pub name: &'static str,
        pub price: f64,
        close: f64,
    }

    const STOCKS: [Stock; 4] = [
        Stock {
            sym: "QMVR",
            name: "Quillmere Robotics",
            price: 5.05,
            close: 3.72,
        },
        Stock {
            sym: "PLMF",
            name: "Palmfield Foods",
            price: 11.25,
            close: 9.41,
        },
        Stock {
            sym: "GRTW",
            name: "Grantwater Systems",
            price: 7.2,
            close: 5.8,
        },
        Stock {
            sym: "BRKW",
            name: "Brackwell Mining",
            price: 3.4,
            close: 2.95,
        },
    ];
    /// QMVR's sell wall: its price and shares.
    const WALL: (i64, i64) = (510, 24_000);

    pub fn of(sym: &str) -> Option<&'static Stock> {
        STOCKS.iter().find(|s| s.sym == sym)
    }

    pub fn close(sym: &str) -> Option<f64> {
        of(sym).map(|s| s.close)
    }

    /// AskJ's words on the first headline it is given.
    pub fn words(asked: &str) -> String {
        let headline = asked
            .split_once("\">")
            .and_then(|(_, rest)| rest.split_once("</headline>"))
            .map_or("nothing", |(h, _)| h);
        format!("The news says: {headline}. Nothing in it says how large the effect is.")
    }

    fn cents(x: f64) -> i64 {
        (x * 100.0).round() as i64
    }

    /// Thirty prices a cent apart on each side, with sizes that change.
    fn book(sym: &str, bid: i64, at_ms: i64) -> Value {
        let size = |c: i64| 100 * (2 + (c * 7 + at_ms / 1000 / (3 + c % 4)).rem_euclid(9));
        let level = |c: i64| {
            let shares = if (sym, c) == ("QMVR", WALL.0) {
                WALL.1
            } else {
                size(c)
            };
            json!({"0": c as f64 / 100.0, "1": shares, "2": 1 + shares / 400})
        };
        let bids: Vec<Value> = (0..30).map(|i| level(bid - i)).collect();
        let asks: Vec<Value> = (1..=30).map(|i| level(bid + i)).collect();
        json!({"data": [{"service": "NASDAQ_BOOK", "timestamp": at_ms, "command": "SUBS",
                         "content": [{"key": sym, "1": at_ms, "2": bids, "3": asks}]}]})
    }

    /// A trade of 100 to 900 shares, more of them at the ask than at the bid.
    fn trade(s: &Stock, bid: i64, at_ms: i64, volume: &mut i64) -> Value {
        let turn = at_ms / 400;
        let shares = 100 * (1 + (turn * 5).rem_euclid(9));
        *volume += shares;
        let last = if turn % 5 < 3 { bid + 1 } else { bid };
        let to = |c: i64| c as f64 / 100.0;
        json!({"data": [{"service": "LEVELONE_EQUITIES", "timestamp": at_ms, "command": "SUBS",
            "content": [{"key": s.sym, "1": to(bid), "2": to(bid + 1), "3": to(last),
                         "8": *volume, "9": shares, "12": s.close, "34": at_ms, "35": at_ms,
                         "42": (to(last) / s.close - 1.0) * 100.0}]}]})
    }

    fn news<P: engine::OrderPort + 'static, M: alerts::Messenger + Clone + 'static>(
        app: &web::App<P, M>,
        source: &str,
        sym: &str,
        headline: &str,
        at: chrono::DateTime<Utc>,
    ) {
        let item = store::NewNews {
            key: &format!("{source}:{headline}"),
            published_at: &store::stamp(at),
            source,
            headline,
            link: None,
            symbols: &[sym.to_string()],
            topics: &[],
        };
        if let Err(e) = app.host.engine.store.add_news(&[item], at) {
            eprintln!("sandbox: the news was not kept: {e:#}");
        }
    }

    pub fn start<P: engine::OrderPort + 'static, M: alerts::Messenger + Clone + 'static>(
        root: &Path,
        app: &web::App<P, M>,
        clock: &engine::Clock,
    ) -> anyhow::Result<()> {
        let ago = |minutes: i64| clock() - chrono::Duration::minutes(minutes);
        for (source, sym, headline, minutes) in [
            (
                "GLOBENEWSWIRE",
                "PLMF",
                "Palmfield Foods signs a supply contract with a grocery chain",
                95,
            ),
            (
                "ALPACA",
                "PLMF",
                "Palmfield Foods shares are trading higher",
                60,
            ),
            (
                "GLOBENEWSWIRE",
                "QMVR",
                "Quillmere Robotics names a new finance chief",
                200,
            ),
        ] {
            news(app, source, sym, headline, ago(minutes));
        }
        let (root, app, clock) = (root.to_path_buf(), app.clone(), clock.clone());
        std::thread::spawn(move || {
            let mut volume = [1_840_000, 960_000, 410_000, 150_000];
            let stopped = clock().timestamp_millis();
            loop {
                let now = clock();
                let at = now.timestamp_millis();
                let signed_in = schwab::market::signed_in(&root, Utc::now());
                let fed = STOCKS.iter().zip(&mut volume).filter(|_| signed_in);
                for (s, volume) in fed {
                    let still = s.sym == "BRKW";
                    let at = if still { stopped } else { at };
                    let bid = cents(super::price(s.sym, at as f64 / 1000.0) - 0.005);
                    app.schwab_stream_feed(&book(s.sym, bid, at));
                    if !still {
                        app.schwab_stream_feed(&trade(s, bid, at, volume));
                    }
                }
                std::thread::sleep(Duration::from_millis(400));
            }
        });
        Ok(())
    }
}
