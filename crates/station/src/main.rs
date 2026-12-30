use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use alerts::{Messenger, Telegram, Update};
use anyhow::{Context, Result, bail};
use chrono::{DateTime, Datelike, NaiveDate, NaiveTime, Utc};
use engine::calendar;
use host::Host;
use host::schedule::{Job, due};
use station_core::{Mode, Settings};

mod live;
mod mem;
mod moomoo_trade_key;
mod probe;
mod schwab_keys;
mod vendor_key;

#[derive(Clone)]
struct Notifier(Arc<std::sync::RwLock<Option<Arc<Telegram>>>>);

impl Notifier {
    fn from_env(env: &station_core::Env) -> Self {
        Self(Arc::new(std::sync::RwLock::new(
            Telegram::from_env(env).map(Arc::new),
        )))
    }

    fn reload(&self, env: &station_core::Env) {
        *self.0.write().expect("notifier") = Telegram::from_env(env).map(Arc::new);
    }

    fn get(&self) -> Option<Arc<Telegram>> {
        self.0.read().expect("notifier").clone()
    }
}

impl Messenger for Notifier {
    fn send(&self, text: &str) -> Result<(), String> {
        match self.get() {
            Some(t) => t.send(text),
            None => Err("Telegram is not set up".into()),
        }
    }
    fn updates(&self, offset: i64) -> Result<Vec<Update>, String> {
        match self.get() {
            Some(t) => t.updates(offset),
            None => Ok(vec![]),
        }
    }
    fn chat_id(&self) -> i64 {
        self.get().map(|t| t.chat_id()).unwrap_or(0)
    }
}

fn root() -> PathBuf {
    let exe = std::env::current_exe().ok();
    let built = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    match resolve_root(std::env::var_os("STATION_ROOT"), exe.as_deref(), &built) {
        Some(r) => r,
        None => {
            eprintln!(
                "refusing: set STATION_ROOT, or run installed/station (this binary is not in an installed/ folder); nothing was opened"
            );
            std::process::exit(2);
        }
    }
}

fn resolve_root(
    env: Option<std::ffi::OsString>,
    exe: Option<&std::path::Path>,
    built: &std::path::Path,
) -> Option<PathBuf> {
    if let Some(r) = env {
        return Some(PathBuf::from(r));
    }
    let exe = exe?;
    let dir = exe.parent()?;
    if dir.file_name().is_some_and(|n| n == "installed") {
        return dir.parent().map(|p| p.to_path_buf());
    }
    let built = built.canonicalize().ok()?;
    let exe = exe.canonicalize().ok()?;
    exe.starts_with(&built).then_some(built)
}

fn day_arg(args: &[String]) -> Result<NaiveDate> {
    match args.get(2) {
        Some(d) => d.parse().with_context(|| format!("not a date: {d}")),
        None => Ok(calendar::ny(Utc::now()).0),
    }
}

type LiveHost = Host<engine::StartedPort, Notifier>;

async fn start(client: engine::Client) -> Result<(LiveHost, Notifier)> {
    let root = root();
    let notifier = Notifier::from_env(&station_core::Env::load(&root)?);
    let engine = engine::start(&root, notifier.clone(), client)?;
    let (settings, fallback) = engine::load_settings(&root, &engine.store)?;
    if let Some(why) = fallback {
        eprintln!("{why}");
        let _ = notifier.send(&why);
    }
    notifier.reload(&settings.env);
    if engine.mode() != Mode::Paper {
        bail!(
            "the strategy host runs on paper only for now; the live switch says {}",
            engine.mode()
        );
    }
    let strategies = host::bot1_strategies_to_start(&settings)?;
    let h = Host::new(
        settings,
        Arc::new(engine),
        strategies,
        notifier.clone(),
        Arc::new(Utc::now),
    )?;
    Ok((h, notifier))
}

async fn run_job(h: &LiveHost, job: Job) -> Result<(String, bool)> {
    Ok(match job {
        Job::PreOpen(d) => {
            let text = h.pre_open(d).await?.0;
            (text, h.pre_open_done(d)?)
        }
        Job::MorningCheck(d) => (h.morning_check(d).await?, true),
        Job::Evening(d) => (h.evening(d).await?, true),
    })
}

const WATCH_FROM: (u32, u32) = (8, 10);
const WATCH_TO: (u32, u32) = (12, 0);

const RESET_AFTER: chrono::Duration = chrono::Duration::minutes(5);
const EXIT_AFTER: chrono::Duration = chrono::Duration::minutes(3);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Watch {
    Fine,
    Waiting,
    Reset,
    Exit,
}

#[derive(Debug, Clone)]
struct Watchdog {
    last_ok: DateTime<Utc>,
    reset_at: Option<DateTime<Utc>>,
}

impl Watchdog {
    fn new(now: DateTime<Utc>) -> Self {
        Self {
            last_ok: now,
            reset_at: None,
        }
    }

    fn step(&mut self, now: DateTime<Utc>, ok: bool, window_start: Option<DateTime<Utc>>) -> Watch {
        if ok {
            self.last_ok = now;
            self.reset_at = None;
            return Watch::Fine;
        }
        let Some(ws) = window_start else {
            return Watch::Waiting;
        };
        let down_since = self.last_ok.max(ws);
        match self.reset_at {
            None if now - down_since >= RESET_AFTER => {
                self.reset_at = Some(now);
                Watch::Reset
            }
            Some(r) if now - r >= EXIT_AFTER => Watch::Exit,
            _ => Watch::Waiting,
        }
    }
}

fn window_start(now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let (d, t) = calendar::ny(now);
    let hm = |(h, m): (u32, u32)| NaiveTime::from_hms_opt(h, m, 0).expect("time");
    (calendar::is_trading_day(d) && t >= hm(WATCH_FROM) && t < hm(WATCH_TO))
        .then(|| calendar::ny_time(d, WATCH_FROM.0, WATCH_FROM.1))
}

async fn watch_once(
    h: &LiveHost,
    dog: &mut Watchdog,
    now: DateTime<Utc>,
    window: Option<DateTime<Utc>>,
) -> bool {
    // IBKR switched off by hand: no Gateway is expected, so no restarts.
    if station_core::ibkr_off(&root()) {
        return true;
    }
    let ping = match tokio::time::timeout(Duration::from_secs(45), h.engine.link_ok()).await {
        Ok(p) => p,
        Err(_) => Err("no answer to the account check in 45 s".to_string()),
    };
    match dog.step(now, ping.is_ok(), window) {
        Watch::Fine | Watch::Waiting => true,
        Watch::Reset => {
            let text = format!(
                "JZ Terminal watchdog: no working Gateway connection since {} ({}); building a fresh connection.",
                dog.last_ok.format("%H:%M:%S UTC"),
                ping.err().unwrap_or_default()
            );
            eprintln!("{text}");
            let _ = h.report("watchdog", &text);
            h.engine.reset_link();
            true
        }
        Watch::Exit => {
            let text = format!(
                "JZ Terminal watchdog: still no Gateway connection {} minutes after a fresh one ({}); exiting so systemd starts the program again.",
                EXIT_AFTER.num_minutes(),
                ping.err().unwrap_or_default()
            );
            eprintln!("{text}");
            let _ = h.report("watchdog", &text);
            false
        }
    }
}

const HTTPS_ADDRESS: &str = "https://terminal.example.ts.net";

type ScreenApp = web::App<engine::StartedPort, Notifier>;

const PORT_TRIED_FOR: Duration = Duration::from_secs(20);

async fn start_screen(h: &Arc<LiveHost>) -> Result<ScreenApp> {
    let address =
        std::env::var("STATION_HTTPS_ADDRESS").unwrap_or_else(|_| HTTPS_ADDRESS.to_string());
    // Before anything else of the screen: a port that is taken most likely has a second copy of
    // this program on it.
    let addr = std::net::SocketAddr::from(([0, 0, 0, 0], web::PORT));
    let port = web::hold_port(addr, PORT_TRIED_FOR)
        .await
        .with_context(|| format!("port {} could not be taken", web::PORT))?;
    let me = h.engine.claim("me")?;
    let app = web::app(h.clone(), me, &address)?;
    app.live.set_control(Arc::new(engine::live_gateway::Docker {
        root: root(),
        bin: "docker".into(),
    }));
    let served = app.clone();
    tokio::spawn(async move {
        eprintln!("screen: serving on port {} ({address})", web::PORT);
        if let Err(e) = web::serve(served, port).await {
            eprintln!("screen: stopped: {e:#}; the service keeps running its jobs");
        }
    });
    Ok(app)
}

const NOT_STARTED: &str = "not_started";

/// Longer than systemd's tries one after another: they are told as one.
const NOT_STARTED_AGAIN: chrono::Duration = chrono::Duration::minutes(15);

fn told_within(
    store: &store::Store,
    kind: &str,
    r#ref: Option<&str>,
    time: chrono::Duration,
    now: DateTime<Utc>,
) -> bool {
    let told = store.notes(kind, r#ref).unwrap_or_default();
    told.last()
        .and_then(|n| DateTime::parse_from_rfc3339(&n.created_at).ok())
        .is_some_and(|t| now.signed_duration_since(t) < time)
}

fn tell_not_started(
    store: &store::Store,
    mode: Mode,
    now: DateTime<Utc>,
    why: &str,
    messenger: &impl Messenger,
) {
    if told_within(store, NOT_STARTED, None, NOT_STARTED_AGAIN, now) {
        return;
    }
    let text = format!(
        "THE TERMINAL DID NOT START: {why}. Unless another copy of it is running, there is no screen and no stop or target kept on this server is watched. It is tried up to 5 times, half a minute apart; then it stays down until you start it: systemctl --user reset-failed trading-station, then systemctl --user start trading-station."
    );
    let (kind, text) = match messenger.send(&text) {
        Ok(()) => (NOT_STARTED, text),
        Err(e) => ("alert_not_sent", format!("{text} [not sent: {e}]")),
    };
    let _ = store.insert_note("system", mode, kind, "", &text);
}

/// By phone and on the Activity page: once a week from the December before a year the calendar has
/// no days for, and once a day in that year. `told` is when this run last did: the store may not
/// keep the note.
fn tell_year_missing(
    store: &store::Store,
    mode: Mode,
    now: DateTime<Utc>,
    messenger: &impl Messenger,
    told: &mut Option<DateTime<Utc>>,
) {
    let (day, t) = calendar::ny(now);
    let Some(year) = calendar::year_missing(day).filter(|_| t >= calendar::open_time()) else {
        return;
    };
    let about = format!("calendar {year}");
    let again = chrono::Duration::days(if day.year() == year { 1 } else { 7 });
    if told.is_some_and(|t| now - t < again)
        || told_within(store, "alert", Some(&about), again, now)
    {
        return;
    }
    *told = Some(now);
    let text = format!(
        "THE TRADING CALENDAR HAS NO DAYS FOR {year}. Every day of {year} counts as closed until the exchange's holidays for it are added to the program: no stop or target kept on this server is watched then, and no bot trades."
    );
    eprintln!("{text}");
    let _ = messenger.send(&text);
    let _ = store.insert_note("system", mode, "alert", &about, &text);
}

const DISK_WARN: u64 = 5 * 1024 * 1024 * 1024;
const DISK_LOW: u64 = 1024 * 1024 * 1024;

#[derive(Default)]
struct DiskWatch {
    warned: Option<(DateTime<Utc>, bool)>,
}

impl DiskWatch {
    fn look(&mut self, now: DateTime<Utc>, free: Option<u64>) -> Option<String> {
        let free = free?;
        let gb = free as f64 / (1024.0 * 1024.0 * 1024.0);
        if free >= DISK_WARN {
            let was = self.warned.take();
            return was.map(|_| format!("Disk: {gb:.1} GB free again."));
        }
        let low = free < DISK_LOW;
        let again = match self.warned {
            None => true,
            Some((_, was_low)) if low && !was_low => true,
            Some((t, true)) => now - t >= chrono::Duration::hours(1),
            Some((t, false)) => now - t >= chrono::Duration::hours(24),
        };
        if !again {
            return None;
        }
        self.warned = Some((now, low));
        Some(if low {
            format!(
                "DISK NEARLY FULL: {gb:.2} GB free on the server. Below {} MB no new entry is sent; with none, nothing is sent or cancelled (the store cannot save the answer). Free space now (build files under target/ can go: cargo clean).",
                engine::MIN_FREE_FOR_ENTRY / (1024 * 1024)
            )
        } else {
            format!(
                "Disk: only {gb:.1} GB free on the server (warning under {} GB).",
                DISK_WARN / (1024 * 1024 * 1024)
            )
        })
    }
}

async fn service(h: Arc<LiveHost>, notifier: Notifier, app: ScreenApp) -> Result<()> {
    let mut last_try: std::collections::BTreeMap<String, chrono::DateTime<Utc>> =
        Default::default();
    let mut dog = Watchdog::new(Utc::now());
    let commit = std::fs::read_to_string(root().join("installed/COMMIT"))
        .map(|c| c.trim().to_string())
        .unwrap_or_else(|_| "unknown (not run from installed/)".into());
    tokio::time::sleep(Duration::from_secs(5)).await;
    eprintln!(
        "trading-station service started: installed commit {commit}; Gateway: {}",
        match h.engine.link_ok().await {
            Ok(a) => format!("connected ({})", station_core::live::mask(&a)),
            Err(e) => format!("not answering yet ({e})"),
        }
    );
    tokio::spawn(mem::log_every_ten_minutes());
    let mut disk = DiskWatch::default();
    let mut year_told = None;
    let mut last_error: std::collections::BTreeMap<String, String> = Default::default();
    let rt = root();
    let login = live::service_login();
    let mut first = true;
    loop {
        let now = Utc::now();
        if !watch_once(&h, &mut dog, now, window_start(now)).await {
            std::process::exit(1);
        }
        if let Some(text) = disk.look(now, engine::free_bytes(&root()).ok()) {
            eprintln!("{text}");
            let _ = notifier.send(&text);
        }
        let mode = h.engine.mode();
        tell_year_missing(&h.engine.store, mode, now, &notifier, &mut year_told);
        match h.engine.check_store_seal().await {
            Ok(Some(text)) => eprintln!("{text}"),
            Ok(None) => {}
            Err(e) => eprintln!("the store's seal could not be checked: {e:#}"),
        }
        if let Some(text) = h.engine.check_live_marks() {
            eprintln!("{text}");
        }
        live::minute(
            &mut first,
            &mut (&mut last_try, &mut last_error),
            async |s| run_due(&h, now, s.0, s.1, &notifier).await,
            async |f| live::tick(&app, &h, &notifier, now, &rt, f, &login).await,
            async |s| {
                if let Some((lh, _)) = app.live.host() {
                    run_due(&lh, now, s.0, s.1, &notifier).await;
                }
            },
        )
        .await;
        tokio::time::sleep(Duration::from_secs(60)).await;
    }
}

async fn run_due(
    h: &LiveHost,
    now: DateTime<Utc>,
    last_try: &mut std::collections::BTreeMap<String, chrono::DateTime<Utc>>,
    last_error: &mut std::collections::BTreeMap<String, String>,
    notifier: &Notifier,
) {
    // IBKR switched off by hand: the IBKR bot jobs neither run nor retry.
    if station_core::ibkr_off(&root()) {
        return;
    }
    if host::schedule::open_check_due(now)
        && let Err(e) = h.engine.recheck_switch_sales().await
    {
        eprintln!("the switch's sale could not be checked before the open: {e:#}");
    }
    for job in due(now) {
        let key = format!(
            "{}{}",
            if h.engine.mode() == Mode::Live {
                "live:"
            } else {
                ""
            },
            job.key()
        );
        // The store may refuse a read when the disk is full: that is a
        // job not known to be done, tried again later, never an exit.
        match h.engine.store.host_state("host", h.engine.mode(), &key) {
            Ok(Some(_)) => continue,
            Ok(None) => {}
            Err(e) => {
                eprintln!("{key}: the store could not be read ({e:#}); tried again in a minute");
                continue;
            }
        }
        let every = match job {
            Job::PreOpen(_) => chrono::Duration::minutes(2),
            _ => chrono::Duration::minutes(5),
        };
        if last_try
            .get(&key)
            .is_some_and(|t| now.signed_duration_since(*t) < every)
        {
            continue;
        }
        last_try.insert(key.clone(), now);
        match Settings::load(&root()) {
            Ok(s) => notifier.reload(&s.env),
            Err(e) => eprintln!("settings not read again: {e:#}"),
        }
        let name = key.replace(':', "-");
        match run_job(h, job).await {
            Ok((text, done)) => {
                let mut done = done;
                if done
                    && let Err(e) = h.engine.store.set_host_state(
                        "host",
                        h.engine.mode(),
                        &key,
                        &Utc::now().to_rfc3339(),
                    )
                {
                    eprintln!("{key}: its done mark could not be saved ({e:#}); it runs again");
                    done = false;
                }
                let sent = match h.report(&name, &text) {
                    Ok(s) => s,
                    Err(e) => {
                        eprintln!(
                            "{key}: its report could not be written ({e:#}); sent to Telegram only"
                        );
                        notifier.send(&text).is_ok()
                    }
                };
                eprintln!(
                    "{key}: {}{}",
                    if done {
                        "done"
                    } else {
                        "not done, tried again in five minutes"
                    },
                    if sent { ", sent to Telegram" } else { "" }
                );
            }
            Err(e) => {
                let text = format!(
                    "{key} failed: {e:#}. Tried again in five minutes while its window is open."
                );
                eprintln!("{text}");
                if last_error.get(&key) == Some(&text) {
                    let _ = h.write_report(&format!("{name}-error"), &text);
                } else {
                    if h.report(&format!("{name}-error"), &text).is_err() {
                        let _ = notifier.send(&text);
                    }
                    last_error.insert(key.clone(), text);
                }
            }
        }
    }
}

async fn watch(h: LiveHost) -> Result<()> {
    let mut dog = Watchdog::new(Utc::now());
    let started = Utc::now();
    loop {
        let now = Utc::now();
        let ping = h.engine.link_ok().await;
        println!(
            "{} {}",
            now.format("%H:%M:%S UTC"),
            match &ping {
                Ok(a) => format!("link ok ({})", station_core::live::mask(a)),
                Err(e) => format!("link down ({e})"),
            }
        );
        if !watch_once(&h, &mut dog, now, Some(started)).await {
            bail!("the watchdog would exit here");
        }
        tokio::time::sleep(Duration::from_secs(60)).await;
    }
}

async fn fetch_history(h: &LiveHost, path: &str, years: u32) -> Result<()> {
    let settings = Settings::load(&root())?;
    let locked = settings.research.windows.locked_test.start;
    let mut all = std::collections::BTreeMap::new();
    let mut tickers: Vec<String> = h.strategies().iter().flat_map(|s| s.tickers()).collect();
    tickers.sort();
    tickers.dedup();
    for t in tickers {
        let bars = h
            .engine
            .adjusted_daily_bars(
                &t,
                broker::BarSpan::Years(years),
                "history through the gate test's last day (bars from the locked window on are dropped on arrival)",
            )
            .await?;
        let kept: Vec<station_core::Bar> = bars.into_iter().filter(|b| b.date < locked).collect();
        println!(
            "{t}: {} bars kept, {} to {}",
            kept.len(),
            kept.first().map(|b| b.date.to_string()).unwrap_or_default(),
            kept.last().map(|b| b.date.to_string()).unwrap_or_default()
        );
        all.insert(t, kept);
    }
    std::fs::write(path, serde_json::to_string(&all)?)?;
    println!("wrote {path}");
    Ok(())
}

fn reset_screen_password() -> Result<()> {
    use std::io::{BufRead, IsTerminal, Write};
    if !std::io::stdin().is_terminal() {
        bail!("type the new password at the server's own terminal; it is not read from a pipe");
    }
    let tty = |on: bool| {
        let ok = std::process::Command::new("stty")
            .arg(if on { "echo" } else { "-echo" })
            .stdin(
                std::fs::File::open("/dev/tty")
                    .map(std::process::Stdio::from)
                    .unwrap_or(std::process::Stdio::null()),
            )
            .status()
            .is_ok_and(|s| s.success());
        if !ok && !on {
            println!("(the typing could not be hidden: the password shows as you type it)");
        }
    };
    let ask = |prompt: &str| -> Result<String> {
        print!("{prompt}");
        std::io::stdout().flush()?;
        tty(false);
        let mut line = String::new();
        let r = std::io::stdin().lock().read_line(&mut line);
        tty(true);
        println!();
        r?;
        Ok(line.trim_end_matches(['\n', '\r']).to_string())
    };
    let a = ask("New screen password (12 characters or more): ")?;
    if let Some(p) = web::auth::password_problem(&a) {
        bail!("{p}; nothing changed");
    }
    let b = ask("The same again: ")?;
    if a != b {
        bail!("the two did not match; nothing changed");
    }
    let db = root().join("data/station.db");
    if !db.exists() {
        bail!(
            "no store at {}: run this in the project folder (where data/station.db is); nothing changed",
            db.display()
        );
    }
    let store = store::Store::open(&db)?;
    let hash = web::auth::hash_password(&a)?;
    let who = std::env::var("USER").unwrap_or_else(|_| "unknown".into());
    store.replace_screen_hash(
        &hash,
        "reset at the server's own terminal (station reset-screen-password)",
        &format!("server terminal (user {who})"),
    )?;
    engine::seal::reseal(
        &root(),
        &store,
        "the reset command at the server's terminal",
    )?;
    let text = format!(
        "The screen password was reset at the server's own terminal (station reset-screen-password, user {who}). If it was not you, reset it again and check who has a shell on the server."
    );
    let notifier = Notifier::from_env(&station_core::Env::load(&root())?);
    if let Err(e) = notifier.send(&text) {
        eprintln!("the Telegram message could not be sent: {e:#}");
    }
    let line = serde_json::json!({
        "at": Utc::now().to_rfc3339(),
        "path": "station reset-screen-password",
        "from": "server terminal",
        "outcome": text,
    });
    let log = root().join("logs/paper/screen_log.jsonl");
    if let Some(dir) = log.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log)
    {
        use std::io::Write as _;
        let _ = writeln!(f, "{line}");
    }
    println!(
        "The screen password is changed. Every browser logged in before is logged out; log in with the new one."
    );
    Ok(())
}

fn forget_signin_keys() -> Result<()> {
    use std::io::{BufRead, IsTerminal, Write};
    if !std::io::stdin().is_terminal() {
        bail!("run this at the server's own terminal; it is not read from a pipe");
    }
    let db = root().join("data/station.db");
    if !db.exists() {
        bail!(
            "no store at {}: run this in the project folder (where data/station.db is); nothing changed",
            db.display()
        );
    }
    let store = store::Store::open(&db)?;
    let n = store.signin_keys()?.len();
    print!(
        "{n} sign-in key{} kept. Type FORGET to remove every one and log every browser out: ",
        if n == 1 { " is" } else { "s are" }
    );
    std::io::stdout().flush()?;
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line)?;
    if line.trim() != "FORGET" {
        bail!("not FORGET; nothing changed");
    }
    let who = std::env::var("USER").unwrap_or_else(|_| "unknown".into());
    let gone = web::keys::forget_all(&store, &format!("server terminal (user {who})"))?;
    let text = format!(
        "Every sign-in key ({gone}) was removed and every browser logged out at the server's own terminal (station forget-signin-keys, user {who})."
    );
    let line = serde_json::json!({
        "at": Utc::now().to_rfc3339(),
        "path": "station forget-signin-keys",
        "from": "server terminal",
        "outcome": text,
    });
    let log = root().join("logs/paper/screen_log.jsonl");
    if let Some(dir) = log.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log)
    {
        let _ = writeln!(f, "{line}");
    }
    println!("{text} Log in with the screen password; add keys again on Setup.");
    Ok(())
}

async fn paper_reset_books(apply: bool) -> Result<()> {
    let root = root();
    let db = root.join("data/station.db");
    if !db.exists() {
        bail!(
            "no store at {}: run this in the project folder",
            db.display()
        );
    }
    let settings = Settings::load(&root)?;
    let (broker, _) = engine::paper_read_link(&settings.env);
    let port = Arc::new(host::reset::ReadOnly(broker));
    let store = Arc::new(store::Store::open(&db)?);
    let money = settings.system.paper_money.clone();
    let pre = host::reset::look(Mode::Paper, &port, &store, &money, Utc::now()).await?;
    let (lines, ok) = if apply && pre.refusal.is_some() {
        if pre.read {
            host::reset::log(&root, &pre.lines);
        }
        (pre.lines, false)
    } else if apply {
        let notifier = Notifier::from_env(&settings.env);
        let engine = engine::Engine::new(
            &settings,
            &settings.live_switch(),
            store,
            port.clone(),
            notifier.clone(),
            Arc::new(Utc::now),
        )?;
        let l = host::reset::apply(&engine, &port, &money, &notifier, Utc::now(), &root).await?;
        (l.lines, l.refusal.is_none())
    } else {
        pre.dry_run()
    };
    for line in &lines {
        println!("{line}");
    }
    if !ok {
        std::process::exit(1);
    }
    Ok(())
}

fn main() -> Result<()> {
    mem::few_heaps();
    run()
}

#[tokio::main]
async fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let cmd = args.get(1).map(String::as_str).unwrap_or("");
    let one_off = engine::Client::OneOff;
    match cmd {
        "run" => {
            let r = root();
            let _ = web::mcp_server::ensure_token(&r);
            let (h, n) = start(engine::Client::Service).await?;
            let h = Arc::new(h);
            let app = match start_screen(&h).await {
                Ok(app) => app,
                Err(e) => {
                    let why = format!("{e:#}");
                    eprintln!(
                        "screen: not started: {why}; ending, so that systemd starts it again"
                    );
                    let store = &h.engine.store;
                    tell_not_started(store, h.engine.mode(), Utc::now(), &why, &n);
                    std::process::exit(1);
                }
            };
            service(h, n, app).await
        }
        "mcp" => web::mcp_server::run_stdio_bridge(&root()),
        "watch" => watch(start(one_off).await?.0).await,
        "reset-screen-password" => reset_screen_password(),
        "forget-signin-keys" => forget_signin_keys(),
        "vendor-key" => {
            use std::io::IsTerminal as _;
            use std::os::unix::fs::MetadataExt as _;
            let stdin = std::io::stdin();
            let root = root();
            let who = std::env::var("USER").unwrap_or_else(|_| "unknown".into());
            let r = vendor_key::Run {
                root: &root,
                args: &args[2..],
                terminal: stdin.is_terminal(),
                uid: std::fs::metadata("/proc/self")
                    .map(|m| m.uid())
                    .unwrap_or(u32::MAX),
                who: &who,
            };
            if !vendor_key::run(
                &r,
                stdin.lock(),
                &mut std::io::stdout(),
                &mut std::io::stderr(),
            ) {
                std::process::exit(1);
            }
            Ok(())
        }
        "moomoo-trade-key" => {
            use std::io::IsTerminal as _;
            use std::os::unix::fs::MetadataExt as _;
            let stdin = std::io::stdin();
            let root = root();
            let who = std::env::var("USER").unwrap_or_else(|_| "unknown".into());
            let (base, data_key) = moomoo_trade_key::folders(&root);
            let r = moomoo_trade_key::Run {
                root: &root,
                args: &args[2..],
                terminal: stdin.is_terminal(),
                uid: std::fs::metadata("/proc/self")
                    .map(|m| m.uid())
                    .unwrap_or(u32::MAX),
                who: &who,
                base,
                data_key,
                today: calendar::ny(Utc::now()).0.to_string(),
            };
            if !moomoo_trade_key::run(
                &r,
                stdin.lock(),
                &mut std::io::stdout(),
                &mut std::io::stderr(),
            ) {
                std::process::exit(1);
            }
            Ok(())
        }
        "schwab-keys" => {
            use std::io::IsTerminal as _;
            let stdin = std::io::stdin();
            let terminal = stdin.is_terminal();
            let saved = schwab_keys::run(
                &root(),
                &args[2..],
                stdin.lock(),
                terminal,
                &mut std::io::stdout(),
                &mut std::io::stderr(),
            );
            if !saved {
                std::process::exit(1);
            }
            Ok(())
        }
        "kalshi-demo-check" => {
            let db = root().join("data/station.db");
            if !db.exists() {
                bail!(
                    "no store at {}: run this in the project folder",
                    db.display()
                );
            }
            let asked = kalshi::demo_check::asked(&args[2.min(args.len())..]);
            let store = store::Store::open(&db)?;
            let (day, _) = calendar::ny(Utc::now());
            let start = calendar::ny_time(day, 0, 0);
            let p = if asked.perps {
                kalshi::demo_check::perps(&root(), &store)
            } else {
                kalshi::demo_check::run(
                    &root(),
                    &store,
                    asked.fill,
                    asked.ticker.as_deref(),
                    start,
                    &day.to_string(),
                )
            };
            for l in &p.lines {
                println!("{l}");
            }
            if !p.ok {
                std::process::exit(1);
            }
            Ok(())
        }
        "kalshi-test" => {
            let db = root().join("data/station.db");
            if !db.exists() {
                bail!(
                    "no store at {}: run this in the project folder",
                    db.display()
                );
            }
            let store = store::Store::open(&db)?;
            let t = kalshi::test_and_keep(&root(), &store);
            println!("{}", t.detail);
            if !t.ok {
                std::process::exit(1);
            }
            Ok(())
        }
        "schema" => {
            if args.get(2).map(String::as_str) == Some("--versions") {
                for (v, _) in store::MIGRATIONS {
                    println!("{v}");
                }
            } else {
                println!(
                    "{}",
                    store::MIGRATIONS.iter().map(|m| m.0).max().unwrap_or(0)
                );
            }
            Ok(())
        }
        "outside-session-orders" => {
            let db = root().join("data/station.db");
            let mut lines = vec![];
            let mut stale = vec![];
            if db.exists() {
                let since = store::stamp(
                    chrono::Utc::now() - chrono::Duration::days(store::OUTSIDE_LIVE_DAYS),
                );
                lines.extend(store::outside_session_working(&db)?);
                lines.extend(store::alpaca::outside_session_working(&db, &since)?);
                lines.extend(store::webull::outside_session_working(&db, &since)?);
                stale.extend(store::alpaca::outside_session_stale(&db, &since)?);
                stale.extend(store::webull::outside_session_stale(&db, &since)?);
            }
            println!("{}", lines.len());
            for l in &lines {
                println!("{l}");
            }
            for l in &stale {
                println!("stale: {l}");
            }
            Ok(())
        }
        "open-store" => {
            let Some(r) = std::env::var_os("STATION_ROOT") else {
                bail!("open-store needs STATION_ROOT; nothing was opened");
            };
            let s = store::Store::open(&PathBuf::from(r).join("data/station.db"))?;
            println!("{}", s.schema_version()?);
            Ok(())
        }
        "live-check" => {
            let lines = station_core::live_login::preflight(&root());
            for (ok, w) in &lines {
                println!("{} {w}", if *ok { "ok " } else { "NOT" });
            }
            println!("Not provable without your live login:");
            for w in station_core::live_login::UNPROVEN {
                println!("  - {w}");
            }
            if lines.iter().any(|l| !l.0) {
                bail!("the live start would not go as written");
            }
            Ok(())
        }
        "claude-check" => {
            let db = root().join("data/station.db");
            if !db.exists() {
                bail!(
                    "no store at {}: run this in the project folder",
                    db.display()
                );
            }
            let store = store::Store::open(&db)?;
            let day = calendar::ny(Utc::now()).0.to_string();
            let mut say = |line: String| println!("{line}");
            match args.iter().position(|a| a == "--bots") {
                None => (web::chat::check_gears(&store, &root(), &day).into_iter()).for_each(say),
                Some(i) => {
                    let file = args.get(i + 1).context("--bots FILE")?;
                    let said: Vec<String> = serde_json::from_str(&std::fs::read_to_string(file)?)?;
                    let model = web::chat::settings_model(&store, &root()).context(
                        "Claude is not set up: ANTHROPIC_API_KEY and CLAUDE_MODEL in .env",
                    )?;
                    let now = Utc::now();
                    web::chat::check_bots(&store, model.as_ref(), &day, now, &said, &mut say)
                }
            }
            Ok(())
        }
        "evening" => {
            let (h, _) = start(one_off).await?;
            let d = day_arg(&args)?;
            let text = h.evening(d).await?;
            h.engine.store.set_host_state(
                "host",
                h.engine.mode(),
                &Job::Evening(d).key(),
                &Utc::now().to_rfc3339(),
            )?;
            h.report(&Job::Evening(d).key().replace(':', "-"), &text)?;
            println!("{text}");
            Ok(())
        }
        "pre-open" => {
            let (h, _) = start(one_off).await?;
            let d = day_arg(&args)?;
            let (text, _) = h.pre_open(d).await?;
            h.report(&Job::PreOpen(d).key().replace(':', "-"), &text)?;
            println!("{text}");
            Ok(())
        }
        "morning-check" => {
            let (h, _) = start(one_off).await?;
            let d = day_arg(&args)?;
            let text = h.morning_check(d).await?;
            h.report(&Job::MorningCheck(d).key().replace(':', "-"), &text)?;
            println!("{text}");
            Ok(())
        }
        "plan" => {
            let (h, _) = start(one_off).await?;
            let d = day_arg(&args)?;
            let session = calendar::next_trading_day(d).context("no next trading day")?;
            h.engine.connect_check().await?;
            for s in h.strategies() {
                let Some((_, _, json)) =
                    h.engine
                        .store
                        .targets_for(s.name(), h.engine.mode(), &session.to_string())?
                else {
                    println!("{}: no saved signals for the {session} open", s.name());
                    continue;
                };
                let saved: host::Saved = serde_json::from_str(&json)?;
                let (intents, _) = h.intents(s, &saved, session)?;
                println!("{} (version {}):", s.name(), s.version());
                if intents.is_empty() {
                    println!("  nothing to send");
                }
                for i in intents {
                    println!("  {}", engine::describe(&i, h.engine.mode()));
                }
            }
            Ok(())
        }
        "bars" => {
            let (h, _) = start(one_off).await?;
            for n in h.pull_bars("bar check").await? {
                println!("{n}");
            }
            for s in h.strategies() {
                for t in s.tickers() {
                    let b = h.engine.store.bars(&t)?;
                    println!(
                        "{}: {t}: {} bars, {} to {}",
                        s.name(),
                        b.len(),
                        b.first().map(|x| x.date.to_string()).unwrap_or_default(),
                        b.last().map(|x| x.date.to_string()).unwrap_or_default()
                    );
                }
            }
            Ok(())
        }
        "bars-probe" => {
            let sym = args.get(2).context("bars-probe SYMBOL")?;
            probe::main(&root(), sym).await
        }
        "paper-reset-books" => {
            let apply = match &args[2.min(args.len())..] {
                [] => false,
                [a] if a == "--apply" => true,
                _ => bail!("usage: station paper-reset-books [--apply]; nothing was read"),
            };
            paper_reset_books(apply).await
        }
        "schwab-probe" => {
            let date = engine::calendar::ny(Utc::now()).0.to_string();
            println!(
                "Asking Schwab, one request every {} s (read only, no account data)…",
                schwab::market::PROBE_PAUSE.as_secs()
            );
            let helper = web::schwab_tools::Helper::default();
            helper.probe(&root(), Utc::now());
            let nudge = || helper.nudge(&root(), Utc::now());
            let v = schwab::market::probe(
                &root(),
                &schwab::Client::new(),
                &date,
                &Utc::now,
                &std::thread::sleep,
                &mut |l| println!("{l}"),
                helper
                    .running(Utc::now())
                    .then_some(&nudge as &dyn Fn() -> bool),
            );
            let path =
                schwab::market::write_probe(&root(), &date, &v).map_err(anyhow::Error::msg)?;
            println!("Written: {}", path.display());
            Ok(())
        }
        "fetch-history" => {
            let path = args.get(2).context("fetch-history FILE [YEARS]")?;
            let years = match args.get(3) {
                Some(y) => y.parse().context("YEARS")?,
                None => 7,
            };
            let (h, _) = start(one_off).await?;
            fetch_history(&h, path, years).await
        }
        _ => bail!(
            "usage: station run | mcp | evening [DAY] | pre-open [DAY] | morning-check [DAY] | plan [DAY] | bars | bars-probe SYMBOL | paper-reset-books [--apply] | schwab-probe | fetch-history FILE [YEARS] | watch | claude-check [--bots FILE] | live-check | kalshi-test | kalshi-demo-check [--fill | --stop | --no | --watch | --reduce | --reduce-no] [TICKER] | kalshi-demo-check --perps | outside-session-orders | reset-screen-password | forget-signin-keys | vendor-key bigdata|browserbase|finnhub|wirealpha|marketnews|alpaca [--replace] | moomoo-trade-key new|id paper|live [--replace]"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_binary_built_elsewhere_finds_no_project_by_itself() {
        let tmp = std::env::temp_dir().join(format!("ts-root-{}", std::process::id()));
        let project = tmp.join("project");
        std::fs::create_dir_all(project.join("installed")).unwrap();
        std::fs::create_dir_all(project.join("target/remote/abc")).unwrap();
        let installed = project.join("installed/station");
        let pulled = project.join("target/remote/abc/station");
        let box_tree = std::path::Path::new("/home/ubuntu/ts-build/trading-station");
        assert_eq!(
            resolve_root(Some("/x".into()), Some(&pulled), box_tree),
            Some(PathBuf::from("/x"))
        );
        assert_eq!(
            resolve_root(None, Some(&installed), box_tree),
            Some(project.clone())
        );
        assert_eq!(resolve_root(None, Some(&pulled), box_tree), None);
        std::fs::write(&pulled, b"").unwrap();
        assert_eq!(
            resolve_root(None, Some(&pulled), &project),
            Some(project.canonicalize().unwrap())
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn a_start_that_fails_again_and_again_is_told_once() {
        let dir = tempfile::tempdir().unwrap();
        let store = store::Store::open(&dir.path().join("station.db")).unwrap();
        let phone = alerts::FakeMessenger::default();
        let off = alerts::FakeMessenger {
            offline: true,
            ..Default::default()
        };
        let now = Utc::now();
        let why = "port 8770 is taken";
        let tell = |now| tell_not_started(&store, Mode::Paper, now, why, &phone);
        tell_not_started(&store, Mode::Paper, now, why, &off);
        assert_eq!(store.notes("alert_not_sent", None).unwrap().len(), 1);
        for _ in 0..4 {
            tell(now);
        }
        assert_eq!(phone.sent().len(), 1, "{:?}", phone.sent());
        assert!(phone.sent()[0].contains("no stop or target kept on this server is watched"));
        tell(now + chrono::Duration::hours(3));
        assert_eq!(phone.sent().len(), 2, "another time it failed");
    }

    #[test]
    fn a_year_the_calendar_lacks_is_told_from_december_on() {
        let dir = tempfile::tempdir().unwrap();
        let store = store::Store::open(&dir.path().join("station.db")).unwrap();
        let phone = alerts::FakeMessenger::default();
        let at = |y, m, d, h| calendar::ny_time(NaiveDate::from_ymd_opt(y, m, d).unwrap(), h, 0);
        let sent = |now| {
            tell_year_missing(&store, Mode::Paper, now, &phone, &mut None);
            phone.sent().len()
        };
        let june = |y| NaiveDate::from_ymd_opt(y, 6, 1).unwrap();
        let last = (2026..2100).find(|y| calendar::year_missing(june(y + 1)).is_some());
        let last = last.unwrap();
        assert_eq!(sent(at(last, 11, 30, 12)), 0);
        assert_eq!(sent(at(last, 12, 1, 3)), 0, "not at night");
        assert_eq!(sent(at(last, 12, 1, 12)), 1);
        assert!(phone.sent()[0].contains(&format!("NO DAYS FOR {}", last + 1)));
        assert_eq!(
            store.notes("alert", None).unwrap().len(),
            1,
            "on the Activity page"
        );
    }

    #[test]
    fn a_start_that_failed_says_it_gives_up_and_what_starts_it_then() {
        let dir = tempfile::tempdir().unwrap();
        let store = store::Store::open(&dir.path().join("station.db")).unwrap();
        let phone = alerts::FakeMessenger::default();
        tell_not_started(
            &store,
            Mode::Paper,
            Utc::now(),
            "port 8770 is taken",
            &phone,
        );
        let text = &phone.sent()[0];
        for part in [
            "tried up to 5 times",
            "then it stays down",
            "systemctl --user reset-failed trading-station",
            "systemctl --user start trading-station",
        ] {
            assert!(text.contains(part), "no {part}: {text}");
        }
    }

    #[test]
    fn a_missing_calendar_year_is_told_once_though_its_note_is_not_kept() {
        let dir = tempfile::tempdir().unwrap();
        let store = store::Store::open(&dir.path().join("station.db")).unwrap();
        let phone = alerts::FakeMessenger::default();
        let june = |y| NaiveDate::from_ymd_opt(y, 6, 1).unwrap();
        let last = (2026..2100).find(|y| calendar::year_missing(june(y + 1)).is_some());
        let day = NaiveDate::from_ymd_opt(last.unwrap(), 12, 1).unwrap();
        store.refuse_writes_for_tests(true).unwrap();
        let mut told = None;
        for minute in 0..5 {
            let now = calendar::ny_time(day, 12, minute);
            tell_year_missing(&store, Mode::Paper, now, &phone, &mut told);
        }
        assert_eq!(phone.sent().len(), 1, "{:?}", phone.sent());
    }

    #[tokio::test]
    async fn the_screen_s_port_is_waited_for() {
        let first = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = first.local_addr().unwrap();
        let taken = web::hold_port(addr, Duration::from_millis(700)).await;
        assert_eq!(taken.unwrap_err().kind(), std::io::ErrorKind::AddrInUse);
        let ends = async {
            tokio::time::sleep(Duration::from_millis(700)).await;
            drop(first);
        };
        let (held, ()) = tokio::join!(web::hold_port(addr, Duration::from_secs(10)), ends);
        assert_eq!(held.unwrap().local_addr().unwrap(), addr);
    }

    fn at(h: u32, m: u32) -> DateTime<Utc> {
        calendar::ny_time(NaiveDate::from_ymd_opt(2026, 11, 30).unwrap(), h, m)
    }

    #[test]
    fn the_watchdog_resets_after_five_minutes_down_and_exits_three_after() {
        let ws = window_start(at(8, 30));
        assert_eq!(ws, Some(at(8, 10)));
        let mut d = Watchdog::new(at(7, 0) - chrono::Duration::days(3));
        assert_eq!(
            d.step(at(8, 10), false, window_start(at(8, 10))),
            Watch::Waiting
        );
        assert_eq!(
            d.step(at(8, 14), false, window_start(at(8, 14))),
            Watch::Waiting
        );
        assert_eq!(
            d.step(at(8, 15), false, window_start(at(8, 15))),
            Watch::Reset
        );
        assert_eq!(
            d.step(at(8, 17), false, window_start(at(8, 17))),
            Watch::Waiting
        );
        assert_eq!(
            d.step(at(8, 18), false, window_start(at(8, 18))),
            Watch::Exit
        );
        let mut d = Watchdog::new(at(8, 0));
        assert_eq!(
            d.step(at(8, 15), false, window_start(at(8, 15))),
            Watch::Reset
        );
        assert_eq!(
            d.step(at(8, 16), true, window_start(at(8, 16))),
            Watch::Fine
        );
        assert_eq!(
            d.step(at(8, 20), false, window_start(at(8, 20))),
            Watch::Waiting
        );
        assert_eq!(
            d.step(at(8, 21), false, window_start(at(8, 21))),
            Watch::Reset
        );
    }

    #[test]
    fn low_disk_is_said_once_a_day_louder_once_an_hour_and_when_it_is_back() {
        let gb = 1024 * 1024 * 1024u64;
        let t0 = at(10, 0);
        let mut d = DiskWatch::default();
        assert_eq!(d.look(t0, Some(20 * gb)), None);
        assert!(d.look(t0, Some(4 * gb)).unwrap().contains("only 4.0 GB"));
        assert_eq!(d.look(t0 + chrono::Duration::hours(2), Some(4 * gb)), None);
        assert!(
            d.look(t0 + chrono::Duration::hours(2), Some(gb / 2))
                .unwrap()
                .contains("NEARLY FULL")
        );
        assert_eq!(
            d.look(t0 + chrono::Duration::minutes(150), Some(gb / 2)),
            None
        );
        assert!(
            d.look(t0 + chrono::Duration::hours(3), Some(gb / 2))
                .is_some()
        );
        assert!(
            d.look(t0 + chrono::Duration::hours(4), Some(30 * gb))
                .unwrap()
                .contains("free again")
        );
        assert_eq!(d.look(t0 + chrono::Duration::hours(5), Some(30 * gb)), None);
        assert_eq!(d.look(t0, None), None);
    }

    #[test]
    fn the_watchdog_does_nothing_outside_a_trading_morning() {
        let mut d = Watchdog::new(at(0, 0));
        assert_eq!(window_start(at(13, 0)), None);
        assert_eq!(window_start(at(8, 5)), None);
        let sat = calendar::ny_time(NaiveDate::from_ymd_opt(2026, 11, 28).unwrap(), 9, 0);
        assert_eq!(window_start(sat), None);
        assert_eq!(d.step(at(13, 0), false, None), Watch::Waiting);
        assert_eq!(d.step(at(23, 0), false, None), Watch::Waiting);
        assert!(d.reset_at.is_none());
    }

    #[test]
    fn a_fresh_start_waits_the_full_time_before_its_own_reset() {
        let start = at(8, 18) + chrono::Duration::seconds(30);
        let mut d = Watchdog::new(start);
        assert_eq!(
            d.step(at(8, 23), false, window_start(at(8, 23))),
            Watch::Waiting
        );
        assert_eq!(
            d.step(at(8, 24), false, window_start(at(8, 24))),
            Watch::Reset
        );
        assert_eq!(
            d.step(at(8, 27), false, window_start(at(8, 27))),
            Watch::Exit
        );
        assert!(RESET_AFTER + EXIT_AFTER >= chrono::Duration::minutes(8));
    }

    #[test]
    fn the_install_after_check_takes_live_as_the_program_does() {
        use engine::modes;
        use station_core::Autonomy;
        let tools = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools");
        let dir = std::env::temp_dir().join(format!("ts-install-live-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("station.db");
        let st = store::Store::open(&db).unwrap();
        let at = "2026-11-28T12:00:00.000Z";
        let sig = modes::sign(&dir, "bot1", Mode::Live, Autonomy::Auto, at).unwrap();
        st.set_mode_row(
            "bot1",
            Mode::Live,
            "auto",
            &sig,
            at,
            "t",
            "mode.bot1",
            "",
            "",
        )
        .unwrap();
        modes::mark(&dir, "bot1", &sig).unwrap();
        let sw = modes::sign_switch(&dir, "bot1_ai", Mode::Live, at).unwrap();
        st.set_mode_switch("bot1_ai", Mode::Live, &sw, at, "t", "", "t")
            .unwrap();
        modes::mark(&dir, &modes::switch_key("bot1_ai"), &sw).unwrap();
        let me = modes::sign(&dir, "me", Mode::Live, Autonomy::Auto, at).unwrap();
        st.set_mode_row("me", Mode::Live, "auto", &me, at, "t", "mode.me", "", "")
            .unwrap();
        let snap = |name: &str| {
            let out = std::process::Command::new("python3")
                .arg("-I")
                .arg(tools.join("install_snapshot.py"))
                .arg(&db)
                .arg(&dir)
                .output()
                .expect("python3");
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            std::fs::write(dir.join(name), &out.stdout).unwrap();
            serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()
        };
        let program = || {
            let (rows, _) = modes::read(&dir, &st).unwrap();
            let taken: Vec<serde_json::Value> = ["bot1", "me"]
                .iter()
                .map(|s| {
                    serde_json::json!([
                        s,
                        modes::mode_of(&rows, s).as_str(),
                        modes::live_autonomy_of(&rows, s).as_str()
                    ])
                })
                .collect();
            let (sw, _) = modes::read_switches(&dir, &st).unwrap();
            let switches: Vec<serde_json::Value> = sw
                .iter()
                .map(|(s, w)| serde_json::json!([s, w.to.as_str()]))
                .collect();
            (taken, switches)
        };
        let same_as_program = |v: &serde_json::Value| {
            let (taken, switches) = program();
            assert_eq!(v["live_marks"]["taken"], serde_json::json!(taken), "{v}");
            assert_eq!(
                v["live_marks"]["switches"],
                serde_json::json!(switches),
                "{v}"
            );
        };
        let before = snap("b.json");
        same_as_program(&before);
        assert_eq!(before["live_marks"]["taken"][0][1], "live");
        assert_eq!(before["live_marks"]["taken"][1][1], "paper");
        let text = before["live_marks"].to_string();
        assert!(!text.contains(&sig) && !text.contains(&sw), "{text}");
        let check = |from: &str, name: &str| -> (i32, String) {
            let out = std::process::Command::new("python3")
                .arg("-I")
                .arg(tools.join("install_check.py"))
                .arg(dir.join(from))
                .arg(dir.join(name))
                .output()
                .expect("python3");
            (
                out.status.code().unwrap_or(-1),
                String::from_utf8_lossy(&out.stdout).trim().to_string(),
            )
        };
        std::fs::remove_file(modes::copy_path(&dir)).unwrap();
        std::fs::write(
            modes::mark_path(&dir),
            format!("bot1 {sig}\nswitch:bot1_ai {sw}\n"),
        )
        .unwrap();
        let old = snap("old.json");
        same_as_program(&old);
        assert_eq!(old["live_marks"]["taken"], before["live_marks"]["taken"]);
        assert!(modes::upgrade_marks(&dir).unwrap());
        let up = snap("up.json");
        same_as_program(&up);
        let (code, said) = check("old.json", "up.json");
        assert_eq!(code, 0, "{said}");
        assert!(said.contains("written again"), "{said}");
        std::fs::remove_file(modes::copy_path(&dir)).unwrap();
        std::fs::write(modes::mark_path(&dir), "garbage\n").unwrap();
        let bad = snap("bad.json");
        same_as_program(&bad);
        let (code, said) = check("b.json", "bad.json");
        assert_eq!(code, 3, "{said}");
        assert!(said.contains("takes as live"), "{said}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_install_after_check_reads_run_marks_not_the_clock() {
        use serde_json::json;
        let tools = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools");
        let dir = std::env::temp_dir().join(format!("ts-install-check-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("logs/paper/host")).unwrap();
        let db = dir.join("station.db");
        {
            let st = store::Store::open(&db).unwrap();
            st.seed_books(Mode::Paper, &[("bot1".to_string(), 5000.0)].into())
                .unwrap();
            st.save_targets(
                "bot1",
                Mode::Paper,
                "2026-11-27",
                "2026-11-30",
                "346add8c0c87020a",
                "{}",
            )
            .unwrap();
            st.set_host_state("bot1", Mode::Paper, "start_close", "2026-11-27")
                .unwrap();
            st.set_host_state("host", Mode::Paper, "evening:2026-11-27", "x")
                .unwrap();
            st.seed_limit_settings(
                &[("limits.bot1".into(), "{\"per_order\":7500}".into())],
                "test",
            )
            .unwrap();
            st.insert_order(&store::NewOrder {
                strategy: "bot1".into(),
                mode: Mode::Paper,
                version: "346add8c0c87020a".into(),
                order_ref: "bot1-20261127-GLDM-BUY".into(),
                parent_ref: None,
                session_day: "2026-11-27".into(),
                symbol: "GLDM".into(),
                side: station_core::Side::Buy,
                shares: 69.0,
                order_type: "MOO".into(),
                limit_price: None,
                stop_price: None,
                est_price: 72.16,
            })
            .unwrap();
            st.record_fill(&store::Fill {
                mode: Mode::Paper,
                order_ref: "bot1-20261127-GLDM-BUY".into(),
                exec_id: "x1".into(),
                symbol: "GLDM".into(),
                side: station_core::Side::Buy,
                shares: 69.0,
                price: 72.2,
                commission: 1.0,
                filled_at: "2026-11-27T14:30:00Z".into(),
            })
            .unwrap();
            st.set_mode_row(
                "bot1",
                Mode::Live,
                "alerts",
                "sig",
                "2026-11-28T12:00:00Z",
                "t",
                "mode.bot1",
                "paper",
                "live",
            )
            .unwrap();
            st.first_live_account("U7654321").unwrap();
            st.set_mode_switch(
                "bot1_ai",
                Mode::Live,
                "sig2",
                "2026-11-28T13:00:00Z",
                "t",
                "holds 69 GLDM in paper",
                "t",
            )
            .unwrap();
            st.set_live_baseline(&[("QQQM".to_string(), 10.0)].into(), "t")
                .unwrap();
            st.add_instruction(
                "bot1",
                Mode::Paper,
                "skip_entries",
                "",
                "2026-11-30",
                "2026-12-04",
                "t",
                "",
                "t",
            )
            .unwrap();
            st.add_allowance(
                "bot1",
                Mode::Paper,
                "XLY",
                "2026-12-01T21:00:00Z",
                chrono::Utc::now(),
                ("allowance", "", "XLY", "t"),
            )
            .unwrap();
        }
        let snap = |name: &str| {
            let out = std::process::Command::new("python3")
                .arg("-I")
                .arg(tools.join("install_snapshot.py"))
                .arg(&db)
                .arg(&dir)
                .output()
                .expect("python3");
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            std::fs::write(dir.join(name), &out.stdout).unwrap();
            serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()
        };
        let before = snap("b.json");
        for t in [
            "targets",
            "books",
            "host_state",
            "limit_settings",
            "orders",
            "fills",
            "positions",
            "errors",
            "strategy_modes",
            "live_account",
            "live_baseline",
            "halts",
            "bot_instructions",
            "allowances",
            "mode_switches",
        ] {
            assert!(before[t].is_array(), "{t}: {before}");
        }
        for t in [
            "mode_switches",
            "strategy_modes",
            "live_account",
            "live_baseline",
            "bot_instructions",
            "allowances",
        ] {
            assert_eq!(before[t].as_array().unwrap().len(), 1, "{t}: {before}");
        }
        assert!(!before.to_string().contains("U7654321"), "{before}");
        assert_eq!(before["books"][0][2], json!(5000.0), "{before}");
        for t in ["orders", "fills", "positions"] {
            assert_eq!(before[t].as_array().unwrap().len(), 1, "{t}: {before}");
        }
        assert_eq!(before["targets"].as_array().unwrap().len(), 1);
        let check = |after: &serde_json::Value| -> (i32, String) {
            std::fs::write(dir.join("a.json"), after.to_string()).unwrap();
            let out = std::process::Command::new("python3")
                .arg("-I")
                .arg(tools.join("install_check.py"))
                .arg(dir.join("b.json"))
                .arg(dir.join("a.json"))
                .output()
                .expect("python3");
            (
                out.status.code().unwrap_or(-1),
                String::from_utf8_lossy(&out.stdout).trim().to_string(),
            )
        };
        assert_eq!(check(&before), (0, "same".to_string()));
        assert_eq!(check(&snap("a2.json")), (0, "same".to_string()));
        let mut a = before.clone();
        a["books"][0][3] = json!(4000.0);
        let (code, said) = check(&a);
        assert_eq!(code, 4, "{said}");
        assert!(said.starts_with("wait:"), "{said}");
        a["host_state"].as_array_mut().unwrap().push(json!([
            "host",
            "paper",
            "morning_check:2026-11-30",
            "y",
            "t"
        ]));
        a["targets"].as_array_mut().unwrap().push(json!([
            "bot1",
            "paper",
            "2026-11-30",
            "2026-12-01",
            "346add8c0c87020a",
            "{}",
            "t"
        ]));
        let (code, said) = check(&a);
        assert_eq!(code, 0, "{said}");
        assert!(
            said.starts_with("note:") && said.contains("morning_check:2026-11-30"),
            "{said}"
        );
        let mut m = a.clone();
        m["books"][0][2] = json!(1.0);
        assert_eq!(check(&m).0, 3, "money");
        let mut m = a.clone();
        m["limit_settings"][0][1] = json!("{\"per_order\":1}");
        assert_eq!(check(&m).0, 3, "limits");
        let mut m = a.clone();
        m["books"].as_array_mut().unwrap().clear();
        assert_eq!(check(&m).0, 3, "a book gone");
        let mut m = a.clone();
        m["fills"][0][7] = json!(99.0);
        assert_eq!(check(&m).0, 3, "a fill's price changed");
        let mut m = a.clone();
        m["fills"].as_array_mut().unwrap().clear();
        assert_eq!(check(&m).0, 3, "a fill gone");
        let mut m = a.clone();
        m["orders"][0][8] = json!(70.0);
        assert_eq!(check(&m).0, 3, "an order's shares changed");
        let mut m = a.clone();
        let last = m["orders"][0].as_array().unwrap().len() - 1;
        m["orders"][0][last] = json!("cancelled");
        assert_eq!(check(&m).0, 0, "an order's status moved by a run");
        let mut p = before.clone();
        p["positions"][0][3] = json!(0.0);
        assert_eq!(check(&p).0, 4, "a position moved with no run sign");
        let mut n = before.clone();
        n["books"]
            .as_array_mut()
            .unwrap()
            .push(json!(["lab", "paper", 1000.0, 1000.0, "t2"]));
        n["limit_settings"].as_array_mut().unwrap().push(json!([
            "limits.lab",
            "{}",
            "system.yaml",
            "t2"
        ]));
        let (code, said) = check(&n);
        assert_eq!(code, 0, "{said}");
        assert!(
            said.contains("book lab paper") && said.contains("limits row limits.lab"),
            "{said}"
        );
        let mut f = before.clone();
        f["books"][0][3] = json!(4100.0);
        f["host_state"].as_array_mut().unwrap().push(json!([
            "host",
            "paper",
            "bars_problem",
            "{\"since\": \"x\"}",
            "t"
        ]));
        let (code, said) = check(&f);
        assert_eq!(code, 0, "{said}");
        assert!(said.contains("could not finish"), "{said}");
        let mut e = before.clone();
        e["books"][0][3] = json!(4200.0);
        e["errors"] = json!([["logs/paper/host/evening-2026-11-30-error.txt", 1]]);
        let (code, said) = check(&e);
        assert_eq!(code, 0, "{said}");
        assert!(said.contains("started at the restart and failed"), "{said}");
        let mut t = a.clone();
        t["targets"][0][5] = json!("{\"changed\": true}");
        assert_eq!(check(&t).0, 3);
        let mut m = a.clone();
        let i = m["host_state"]
            .as_array()
            .unwrap()
            .iter()
            .position(|r| r[2] == "evening:2026-11-27")
            .unwrap();
        m["host_state"][i][3] = json!("z");
        assert_eq!(check(&m).0, 3);
        let mut m = a.clone();
        let i = m["host_state"]
            .as_array()
            .unwrap()
            .iter()
            .position(|r| r[2] == "start_close")
            .unwrap();
        m["host_state"].as_array_mut().unwrap().remove(i);
        assert_eq!(check(&m).0, 3);
        for (t, col, v) in [
            ("strategy_modes", 1, json!("paper")),
            ("strategy_modes", 2, json!("auto")),
            ("bot_instructions", 6, json!("2026-12-31")),
            ("live_account", 1, json!("0000000000000000")),
            ("live_baseline", 1, json!(0.0)),
        ] {
            let mut m = a.clone();
            m[t][0][col] = v;
            let (code, said) = check(&m);
            assert_eq!(code, 3, "{t}: {said}");
            assert!(said.contains(t), "{said}");
        }
        for t in ["strategy_modes", "bot_instructions", "allowances"] {
            let mut m = a.clone();
            m[t].as_array_mut().unwrap().clear();
            assert_eq!(check(&m).0, 3, "{t} gone");
        }
        let mut m = a.clone();
        m["mode_switches"][0][1] = json!("paper");
        assert_eq!(check(&m).0, 3, "a waiting switch changed");
        let mut m = a.clone();
        m["mode_switches"].as_array_mut().unwrap().clear();
        assert_eq!(check(&m).0, 3, "a waiting switch gone, no mode row");
        m["strategy_modes"].as_array_mut().unwrap().push(json!([
            "bot1_ai",
            "live",
            "alerts",
            "sig3",
            "the switch",
            "t3"
        ]));
        let (code, said) = check(&m);
        assert_eq!(code, 0, "{said}");
        assert!(said.contains("mode_switches"), "{said}");
        let mut m0 = before.clone();
        m0["mode_switches"] = m["mode_switches"].clone();
        m0["strategy_modes"] = m["strategy_modes"].clone();
        assert_eq!(check(&m0).0, 4, "a switch taking effect with no run sign");
        let mut m1 = m.clone();
        let i = m1["strategy_modes"]
            .as_array()
            .unwrap()
            .iter()
            .position(|r| r[0] == "bot1_ai")
            .unwrap();
        m1["strategy_modes"][i][2] = json!("auto");
        assert_eq!(check(&m1).0, 3, "a switch's new row on auto");
        let mut r = a.clone();
        r["strategy_modes"]
            .as_array_mut()
            .unwrap()
            .push(json!(["claude", "live", "alerts", "sig4", "t", "t4"]));
        assert_eq!(check(&r).0, 3, "a mode row added");
        let check_from = |b: &serde_json::Value, a: &serde_json::Value| -> i32 {
            std::fs::write(dir.join("b2.json"), b.to_string()).unwrap();
            std::fs::write(dir.join("a2b.json"), a.to_string()).unwrap();
            std::process::Command::new("python3")
                .arg("-I")
                .arg(tools.join("install_check.py"))
                .arg(dir.join("b2.json"))
                .arg(dir.join("a2b.json"))
                .output()
                .expect("python3")
                .status
                .code()
                .unwrap_or(-1)
        };
        let mut nb = before.clone();
        nb["live_account"] = json!([]);
        assert_eq!(check_from(&nb, &a), 0, "first live account with a run");
        assert_eq!(check_from(&nb, &before), 4, "with no run sign");
        let mut h = a.clone();
        h["halts"].as_array_mut().unwrap().push(json!([
            1,
            "bot1",
            "paper",
            "books_mismatch",
            "x",
            "t",
            null,
            null
        ]));
        let (code, said) = check(&h);
        assert_eq!(code, 0, "{said}");
        assert!(said.contains("halts"), "{said}");
        let mut h0 = before.clone();
        h0["halts"] = h["halts"].clone();
        assert_eq!(check(&h0).0, 4, "a halt with no run sign");
        let mut u = a.clone();
        u["allowances"][0][5] = json!("bot1-2026-11-30-XLY-BUY");
        u["allowances"][0][6] = json!("t");
        assert_eq!(check(&u).0, 0);
        let mut u0 = before.clone();
        u0["allowances"] = u["allowances"].clone();
        assert_eq!(check(&u0).0, 4, "an allowance used with no run sign");
        let mut x = a.clone();
        x["allowances"][0][3] = json!("XLC");
        assert_eq!(check(&x).0, 3, "an allowance changed");
        let old = dir.join("old.db");
        {
            let st = store::Store::open(&old).unwrap();
            st.seed_books(Mode::Paper, &[("bot1".to_string(), 5000.0)].into())
                .unwrap();
        }
        let out = std::process::Command::new("python3")
            .arg("-I")
            .arg("-c")
            .arg("import sqlite3,sys; c=sqlite3.connect(sys.argv[1]); c.executescript('DROP TABLE mode_switches; DELETE FROM schema_migrations WHERE version = 20;'); c.commit()")
            .arg(&old)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let snap_of = |db: &std::path::Path, name: &str| {
            let out = std::process::Command::new("python3")
                .arg("-I")
                .arg(tools.join("install_snapshot.py"))
                .arg(db)
                .arg(&dir)
                .output()
                .expect("python3");
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            std::fs::write(dir.join(name), &out.stdout).unwrap();
        };
        snap_of(&old, "b.json");
        drop(store::Store::open(&old).unwrap());
        snap_of(&old, "a19.json");
        std::fs::copy(dir.join("a19.json"), dir.join("a.json")).unwrap();
        let out = std::process::Command::new("python3")
            .arg("-I")
            .arg(tools.join("install_check.py"))
            .arg(dir.join("b.json"))
            .arg(dir.join("a.json"))
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            "same",
            "schema 19 before, 20 after"
        );
        std::fs::write(dir.join("a.json"), "not json").unwrap();
        let out = std::process::Command::new("python3")
            .arg("-I")
            .arg(tools.join("install_check.py"))
            .arg(dir.join("b.json"))
            .arg(dir.join("a.json"))
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(3));
        for f in ["install_check.py", "install_snapshot.py"] {
            let text = std::fs::read_to_string(tools.join(f)).unwrap();
            assert!(
                !text.contains("datetime") && !text.contains("import time"),
                "{f}"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
