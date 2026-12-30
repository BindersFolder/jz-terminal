pub mod reset;
pub mod schedule;

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::Arc;

use alerts::Messenger;
use anyhow::{Context, Result, bail};
use broker::OrderKind;
use chrono::{DateTime, NaiveDate, Utc};
use engine::calendar;
use engine::{BookKey, Engine, Intent, OrderPort, Outcome, order_ref};
use serde::{Deserialize, Serialize};
use station_core::{Autonomy, Bar, Mode, Settings, Side};
use strategies::account::{AccountSpec, Holdings, Lot, Signals};
use strategies::ai_layer::Call;
use strategies::hosted::{Bot1, HostedStrategy};
use strategies::rules::RuleSpec;

pub const PULL_DAYS: u32 = 365;

pub type Bars = (Vec<NaiveDate>, BTreeMap<String, Vec<Bar>>);

pub type PriceFor = Arc<dyn Fn(&str, NaiveDate) -> Option<f64> + Send + Sync>;

type Summed = (f64, f64, Option<f64>, bool, Option<f64>);

pub const FED_CALLS: &str = "data/fed_calls/calls.jsonl";

pub fn bot1_spec(settings: &Settings) -> Result<AccountSpec> {
    let b = settings
        .system
        .bot1
        .as_ref()
        .context("config/system.yaml has no bot1 section")?;
    Ok(AccountSpec {
        engine: b.core.engine.clone(),
        safe: b.core.safe.clone(),
        line_days: b.core.line_days,
        sleeves: b
            .sleeves
            .iter()
            .filter(|s| s.enabled)
            .map(|s| {
                (
                    s.name.clone(),
                    RuleSpec::new(&s.family, &s.ticker, s.params.clone()),
                )
            })
            .collect(),
        funding: b.funding.context("bot1 has no funding")?,
        slot: b.slot.context("bot1 has no slot")?,
        margin_rate: b.margin_rate.context("bot1 has no margin_rate")?,
        size_rule: b.size_rule.context("bot1 has no size_rule")?,
        trade_as: b.trade_as.clone(),
        starting_money: b.starting_money.context("bot1 has no starting_money")?,
        costs: b.cost.as_ref().context("bot1 has no cost")?.model(),
        filter: None,
    })
}

pub fn fed_calls(root: &std::path::Path) -> Result<Vec<Call>> {
    let path = root.join(FED_CALLS);
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Ok(vec![]);
    };
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).with_context(|| format!("{}: {l}", path.display())))
        .collect()
}

pub const TESTED: &str = "config/tested.yaml";

pub fn tested_versions(root: &std::path::Path) -> Result<BTreeMap<String, String>> {
    let path = root.join(TESTED);
    let text =
        std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    let v: BTreeMap<String, String> =
        serde_yaml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
    Ok(v)
}

pub fn bot1_strategies(settings: &Settings) -> Result<Vec<Box<dyn HostedStrategy>>> {
    bot1_with(settings, fed_calls(&settings.root)?)
}

/// For a start: with a calls file that does not read the bots are there without its calls, and
/// `check_rules` refuses them and says why, bot1_ai until a start that reads it.
pub fn bot1_strategies_to_start(settings: &Settings) -> Result<Vec<Box<dyn HostedStrategy>>> {
    bot1_with(settings, fed_calls(&settings.root).unwrap_or_default())
}

fn bot1_with(settings: &Settings, calls: Vec<Call>) -> Result<Vec<Box<dyn HostedStrategy>>> {
    let spec = bot1_spec(settings)?;
    let mut out: Vec<Box<dyn HostedStrategy>> = vec![Box::new(Bot1::plain(spec.clone())?)];
    let cash = settings
        .system
        .bot1
        .as_ref()
        .and_then(|b| b.cash.clone())
        .unwrap_or_else(|| "BIL".into());
    out.push(Box::new(Bot1::bot1_ai(spec, &cash, calls)?));
    Ok(out)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Saved {
    pub signals: Signals,
    pub closes: BTreeMap<String, f64>,
}

#[derive(Debug, Clone)]
pub struct Sent {
    pub strategy: String,
    pub intent: Intent,
    pub outcome: String,
}

pub type Applied = (Vec<Intent>, Vec<Intent>, Vec<String>);

#[derive(Clone)]
pub enum Sizing {
    /// The signal day's close: the open is not known before 9:15 am. Live and
    /// paper trading use this.
    LastClose,
    Given(PriceFor),
}

struct Hosted {
    s: Box<dyn HostedStrategy>,
    key: BookKey,
}

pub const EVENING_READ: &str = "evening_read:";

pub const BARS_PROBLEM: &str = "bars_problem";

pub struct Host<P: OrderPort, M: Messenger + Clone> {
    pub engine: Arc<Engine<P, M>>,
    root: PathBuf,
    mode: Mode,
    settings: std::sync::RwLock<Settings>,
    bots: Vec<Hosted>,
    messenger: M,
    clock: engine::Clock,
    pub sizing: Sizing,
    refused: std::sync::Mutex<BTreeMap<String, String>>,
    /// The calls are read at a start alone: with none read, bot1_ai would trade without them.
    calls_unread: Option<String>,
}

fn fmt_shares(x: f64) -> String {
    format!("{x:.4}")
}

impl<P: OrderPort, M: Messenger + Clone> Host<P, M> {
    pub fn new(
        settings: Settings,
        engine: Arc<Engine<P, M>>,
        strategies: Vec<Box<dyn HostedStrategy>>,
        messenger: M,
        clock: engine::Clock,
    ) -> Result<Self> {
        let mut bots = vec![];
        for s in strategies {
            let key = engine.claim(s.name())?;
            bots.push(Hosted { s, key });
        }
        let calls_unread = fed_calls(&settings.root).err().map(|e| format!("{e:#}"));
        let host = Self {
            root: settings.root.clone(),
            mode: engine.mode(),
            settings: std::sync::RwLock::new(settings),
            engine,
            bots,
            messenger,
            clock,
            sizing: Sizing::LastClose,
            refused: Default::default(),
            calls_unread,
        };
        host.check_rules()?;
        Ok(host)
    }

    pub fn refresh(&self) -> Result<Vec<String>> {
        let mut out = vec![];
        let day = self.now().date_naive().to_string();
        let tell = |why: String, out: &mut Vec<String>| {
            let fresh = self
                .store()
                .notes("settings_fallback", Some(&format!("{day}-{why}")))
                .map(|v| v.is_empty())
                .unwrap_or(true);
            if fresh {
                let _ = self.store().insert_note(
                    "system",
                    self.mode,
                    "settings_fallback",
                    &format!("{day}-{why}"),
                    &why,
                );
                let _ = self.messenger.send(&why);
            }
            out.push(why);
        };
        match engine::load_settings(&self.root, self.store()) {
            Ok((fresh, fallback)) => {
                if let Some(why) = fallback {
                    tell(why, &mut out);
                }
                if let Err(e) = self.engine.reload(&fresh.system) {
                    tell(
                        format!(
                            "the limits in the store could not be read ({e:#}); the last ones read stay in effect"
                        ),
                        &mut out,
                    );
                }
                out.extend(self.engine.file_differences(&fresh.system));
                *self.settings.write().expect("settings") = fresh;
            }
            Err(e) => tell(
                format!(
                    "the settings files could not be read ({e:#}); the settings last read stay in use until they are fixed"
                ),
                &mut out,
            ),
        }
        out.extend(self.check_rules()?);
        Ok(out)
    }

    pub fn refused(&self) -> BTreeMap<String, String> {
        self.refused.lock().expect("refused").clone()
    }

    pub fn away(&self) -> std::collections::BTreeSet<String> {
        let rows = self.engine.mode_rows().unwrap_or_default();
        self.bots
            .iter()
            .map(|b| b.s.name().to_string())
            .filter(|n| engine::modes::mode_of(&rows, n) != self.mode)
            .collect()
    }

    pub fn winding_down(&self) -> std::collections::BTreeSet<String> {
        let working = self
            .store()
            .orders_with_status(self.mode, &["working", "unknown"])
            .unwrap_or_default();
        self.away()
            .into_iter()
            .filter(|n| {
                !self
                    .store()
                    .positions(n, self.mode)
                    .unwrap_or_default()
                    .is_empty()
                    || working.iter().any(|o| &o.strategy == n)
            })
            .collect()
    }

    pub fn switching_away(&self) -> BTreeMap<String, engine::modes::Waiting> {
        self.engine
            .waiting_switches()
            .unwrap_or_default()
            .into_iter()
            .filter(|(n, w)| {
                engine::other(w.to) == self.mode && self.bots.iter().any(|b| b.s.name() == n)
            })
            .collect()
    }

    async fn switch_sale_intents(
        &self,
        b: &Hosted,
        closes: &BTreeMap<String, f64>,
    ) -> Result<Vec<Intent>> {
        let name = b.s.name();
        let mut out = vec![];
        for p in self.store().positions(name, self.mode)? {
            let tied = self
                .store()
                .working_sell_shares(name, self.mode, &p.symbol)?;
            let shares = (p.shares - tied).floor();
            if shares < 1.0 {
                continue;
            }
            let est = match closes.get(&p.symbol) {
                Some(c) => Some(*c),
                None => match self.engine.quote(&p.symbol).await {
                    Ok(q) => q.last.or(q.close),
                    Err(_) => None,
                },
            }
            .filter(|x| x.is_finite() && *x > 0.0)
            .unwrap_or(p.avg_price);
            out.push(Intent {
                strategy: name.to_string(),
                version: b.s.version().to_string(),
                symbol: p.symbol,
                side: Side::Sell,
                shares: shares as u32,
                kind: OrderKind::MarketOnOpen,
                est_price: est,
                stop: None,
                sleeve: false,
                slot: None,
            });
        }
        Ok(out)
    }

    fn away_entirely(&self) -> std::collections::BTreeSet<String> {
        let w = self.winding_down();
        self.away().into_iter().filter(|n| !w.contains(n)).collect()
    }

    pub fn runs(&self, name: &str) -> bool {
        !self.away().contains(name)
    }

    pub fn check_rules(&self) -> Result<Vec<String>> {
        let settings = self.settings.read().expect("settings").clone();
        let pins = tested_versions(&self.root)
            .map_err(|e| format!("config/tested.yaml cannot be read: {e:#}"));
        let now: Result<BTreeMap<String, String>, String> = bot1_strategies(&settings)
            .map(|v| {
                v.iter()
                    .map(|s| (s.name().to_string(), s.version().to_string()))
                    .collect()
            })
            .map_err(|e| format!("its rules do not load: {e:#}"));
        let mut refused = BTreeMap::new();
        for b in &self.bots {
            let name = b.s.name();
            let running = b.s.version();
            let pin = pins.as_ref().map(|p| p.get(name));
            let why = match (pin, &now) {
                (Err(e), _) => Some(e.clone()),
                (Ok(None), _) => Some(format!(
                    "{name} has no tested version id in config/tested.yaml"
                )),
                (Ok(Some(pin)), _) if running != pin => {
                    Some(format!("{name} runs rules {running}, not its tested {pin}"))
                }
                (Ok(Some(_)), Err(e)) => Some(e.clone()),
                (Ok(Some(pin)), Ok(now)) => match now.get(name) {
                    Some(cfg) if cfg == pin => None,
                    Some(cfg) => Some(format!(
                        "the {name} rules in config/system.yaml hash to {cfg}, not its tested {pin}"
                    )),
                    None => Some(format!("{name} is not in config/system.yaml")),
                },
            };
            let unread = self.calls_unread.as_ref().filter(|_| name == "bot1_ai");
            let why = why.or(unread.map(|e| {
                format!("its calls could not be read at the last start ({e}): restart the program")
            }));
            if let Some(w) = why {
                refused.insert(name.to_string(), w);
            }
        }
        let before =
            std::mem::replace(&mut *self.refused.lock().expect("refused"), refused.clone());
        let mut out = vec![];
        for (name, why) in &refused {
            let text =
                format!("{name} is not trading: {why}. Nothing is sent for it until they agree.");
            if before.get(name) != Some(why) {
                let _ = self.messenger.send(&text);
                let _ = self
                    .store()
                    .insert_note(name, self.mode, "rules_refused", "", &text);
            }
            out.push(text);
        }
        Ok(out)
    }

    pub fn now(&self) -> DateTime<Utc> {
        (self.clock)()
    }

    pub fn root(&self) -> &std::path::Path {
        &self.root
    }

    /// The folder the settings name for Moomoo's key, if they name one.
    pub fn moomoo_key_dir(&self) -> Option<PathBuf> {
        self.settings
            .read()
            .expect("settings")
            .system
            .moomoo
            .as_ref()
            .and_then(|m| m.key_dir.clone())
    }

    /// The folder the settings name for Moomoo's trade keys, if they name one.
    pub fn moomoo_trade_key_dir(&self) -> Option<PathBuf> {
        self.settings
            .read()
            .expect("settings")
            .system
            .moomoo_trade
            .as_ref()
            .and_then(|m| m.key_dir.clone())
    }

    /// The folder the settings name for recorded futures prices, if they name one.
    pub fn price_history_dir(&self) -> Option<PathBuf> {
        self.settings
            .read()
            .expect("settings")
            .system
            .price_history
            .as_ref()
            .and_then(|p| p.dir.clone())
    }

    pub fn strategies(&self) -> Vec<&dyn HostedStrategy> {
        self.bots.iter().map(|b| b.s.as_ref()).collect()
    }

    pub fn first_instruction_session_in(
        &self,
        strategy: &str,
        mode: Mode,
    ) -> Result<(NaiveDate, bool)> {
        let (today, t) = calendar::ny(self.now());
        let next = calendar::next_trading_day(today).context("no trading calendar ahead")?;
        if !calendar::is_trading_day(today) || t >= calendar::open_time() {
            return Ok((next, false));
        }
        let sent = self
            .state_in(mode, strategy, &format!("sent:{today}"))?
            .is_some();
        if sent || t >= schedule::pre_open_window().0 {
            return Ok((next, true));
        }
        Ok((today, false))
    }

    fn store(&self) -> &store::Store {
        &self.engine.store
    }

    fn state(&self, strategy: &str, key: &str) -> Result<Option<String>> {
        self.state_in(self.mode, strategy, key)
    }

    fn set_state(&self, strategy: &str, key: &str, value: &str) -> Result<()> {
        self.set_state_in(self.mode, strategy, key, value)
    }

    fn state_in(&self, mode: Mode, strategy: &str, key: &str) -> Result<Option<String>> {
        self.store().host_state(strategy, mode, key)
    }

    fn set_state_in(&self, mode: Mode, strategy: &str, key: &str, value: &str) -> Result<()> {
        self.store().set_host_state(strategy, mode, key, value)
    }

    fn log_dir(&self) -> PathBuf {
        self.root
            .join("logs")
            .join(self.mode.to_string())
            .join("host")
    }

    pub fn write_report(&self, name: &str, text: &str) -> Result<()> {
        let dir = self.log_dir();
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join(format!("{name}.txt")), text)?;
        Ok(())
    }

    pub fn notify(&self, text: &str) {
        if let Err(e) = self.messenger.send(text) {
            self.note_not_sent(text, &e);
        }
    }

    /// One send, its error returned; the caller decides on a retry.
    pub fn send_message(&self, text: &str) -> Result<(), String> {
        self.messenger.send(text)
    }

    pub fn note_not_sent(&self, text: &str, e: &str) {
        let _ = self.store().insert_note(
            "system",
            self.mode,
            "alert_not_sent",
            "",
            &format!("{text} [not sent: {e}]"),
        );
    }

    pub fn report(&self, name: &str, text: &str) -> Result<bool> {
        let dir = self.log_dir();
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join(format!("{name}.txt")), text)?;
        Ok(self.messenger.send(text).is_ok())
    }

    fn tickers(&self) -> Vec<String> {
        let mut t: Vec<String> = self.bots.iter().flat_map(|b| b.s.tickers()).collect();
        t.sort();
        t.dedup();
        t
    }

    fn setup_line(&self) -> String {
        let settings = self.settings.read().expect("settings").clone();
        let tg = alerts::telegram_missing(&settings.env);
        format!(
            "Telegram: {}. IBKR_PAPER_ACCOUNT: {}.",
            if tg.is_empty() {
                "set up".to_string()
            } else {
                format!("not set up ({} not set)", tg.join(", "))
            },
            if settings.env.is_set("IBKR_PAPER_ACCOUNT") {
                "set"
            } else {
                "not set"
            }
        )
    }

    pub async fn pull_bars(&self, purpose: &str) -> Result<Vec<String>> {
        let mut notes = vec![];
        let mut failed = vec![];
        for t in self.tickers() {
            let bars = match self
                .engine
                .adjusted_daily_bars(&t, broker::BarSpan::Days(PULL_DAYS), purpose)
                .await
            {
                Ok(b) if b.is_empty() => {
                    failed.push(format!("{t}: the broker returned no daily bars"));
                    continue;
                }
                Ok(b) => b,
                Err(e) => {
                    failed.push(format!("{t}: {e:#}"));
                    continue;
                }
            };
            let changed = self.store().replace_bars(&t, &bars)?;
            if changed > 0 {
                notes.push(format!(
                    "{t}: {changed} earlier bar(s) changed in the new adjusted read (a dividend rescales the bars before it)"
                ));
            }
        }
        let was = self.state("host", BARS_PROBLEM)?;
        if failed.is_empty() {
            if let Some(w) = was {
                self.store()
                    .clear_host_state("host", self.mode, BARS_PROBLEM)?;
                let since = serde_json::from_str::<serde_json::Value>(&w)
                    .ok()
                    .and_then(|v| v["since"].as_str().map(str::to_string))
                    .unwrap_or_default();
                let text = format!(
                    "Daily bars read again for every ticker (they could not be read since {since}). The run goes on."
                );
                let _ = self.messenger.send(&text);
                notes.push(text);
            }
            return Ok(notes);
        }
        let detail = failed.join("; ");
        let since = was
            .as_deref()
            .and_then(|w| serde_json::from_str::<serde_json::Value>(w).ok())
            .and_then(|v| v["since"].as_str().map(str::to_string))
            .unwrap_or_else(|| self.now().to_rfc3339());
        self.set_state(
            "host",
            BARS_PROBLEM,
            &serde_json::json!({"since": since, "detail": detail, "purpose": purpose, "at": self.now().to_rfc3339()})
                .to_string(),
        )?;
        if was.is_none() {
            let _ = self.messenger.send(&format!(
                "DAILY BARS CANNOT BE READ ({purpose}): {detail}. Nothing is decided on old bars. The run is tried again every few minutes while its window is open, then at the 8:35 am pre-open (catch-up) until 9:12. Until bars read: no new signals, no entries and no exits the rules would want at the next open; stops already at the broker stay live; orders already saved for an open still go."
            ));
        }
        bail!("daily bars could not be read for every ticker: {detail}");
    }

    pub fn market(&self, s: &dyn HostedStrategy, through: NaiveDate) -> Result<Bars> {
        let mut all: BTreeMap<String, Vec<Bar>> = BTreeMap::new();
        for t in s.tickers() {
            let b: Vec<Bar> = self
                .store()
                .bars(&t)?
                .into_iter()
                .filter(|b| b.date <= through)
                .collect();
            match b.last() {
                Some(l) if l.date == through => {}
                Some(l) => bail!(
                    "{t}'s last bar is {}, not {through}: bars are stale",
                    l.date
                ),
                None => bail!("no bars for {t}"),
            }
            all.insert(t, b);
        }
        let (dates, bars) = market_from(all)?;
        if let Some(start) = self.state(s.name(), "start_close")? {
            let start: NaiveDate = start.parse()?;
            let mut want = vec![];
            let mut d = start;
            while d <= through {
                if calendar::is_trading_day(d) {
                    want.push(d);
                }
                d = d.succ_opt().context("date")?;
            }
            let have: Vec<NaiveDate> = dates.iter().copied().filter(|d| *d >= start).collect();
            if have != want {
                bail!(
                    "{}'s bars from {start} are not the trading days: have {} days, the calendar has {}",
                    s.name(),
                    have.len(),
                    want.len()
                );
            }
        }
        Ok((dates, bars))
    }

    pub fn holdings(&self, s: &dyn HostedStrategy) -> Result<Holdings> {
        self.holdings_in(s, self.mode)
    }

    pub fn holdings_in(&self, s: &dyn HostedStrategy, mode: Mode) -> Result<Holdings> {
        let name = s.name();
        let book = self
            .store()
            .book(name, mode)?
            .with_context(|| format!("{name} has no {} book", mode))?;
        let mut h = Holdings::new(book.cash, s.sleeves());
        let held = s.held();
        for p in self.store().positions(name, mode)? {
            if p.shares <= 0.0 {
                bail!(
                    "{name} holds {} {}: the rules hold no short positions",
                    p.shares,
                    p.symbol
                );
            }
            let Some((_, sleeve)) = held.iter().find(|(t, _)| *t == p.symbol) else {
                bail!(
                    "{name} holds {} {}, which its rules never hold",
                    p.shares,
                    p.symbol
                );
            };
            match sleeve {
                None => {
                    if let Some((t, _)) = &h.core {
                        bail!("{name}'s core holds both {t} and {}", p.symbol);
                    }
                    h.core = Some((p.symbol.clone(), p.shares));
                }
                Some(k) => {
                    let fills = self.store().fills_in(name, mode, &p.symbol)?;
                    let entry_date = fills
                        .iter()
                        .rev()
                        .find(|f| f.1 == Side::Buy)
                        .and_then(|f| f.4.parse().ok())
                        .unwrap_or_else(|| self.now().date_naive());
                    let stop = self
                        .store()
                        .working_stops(name, mode, &p.symbol)?
                        .into_iter()
                        .find_map(|o| o.stop_price);
                    h.lots[*k] = Some(Lot {
                        shares: p.shares,
                        entry_price: p.avg_price,
                        entry_cost: 0.0,
                        entry_date,
                        stop_price: stop,
                        slot_dollars: p.shares * p.avg_price,
                        half: false,
                    });
                }
            }
        }
        if let Some(b) = self.state_in(mode, name, "blocked")? {
            let saved: Vec<bool> = serde_json::from_str(&b)?;
            for (k, v) in saved.into_iter().enumerate().take(h.blocked.len()) {
                h.blocked[k] = v;
            }
        }
        for (t, sleeve) in &held {
            let Some(k) = sleeve else { continue };
            let key = format!("entry:{t}");
            if self.state_in(mode, name, &key)?.is_none() {
                continue;
            }
            let working = self
                .store()
                .working_order(name, mode, t, Side::Buy)?
                .is_some();
            if working {
                continue;
            }
            if h.lots[*k].is_none() {
                h.blocked[*k] = true;
                self.set_state_in(mode, name, "blocked", &serde_json::to_string(&h.blocked)?)?;
            }
            self.store().clear_host_state(name, mode, &key)?;
        }
        for (t, sleeve) in &held {
            let Some(k) = sleeve else { continue };
            let key = format!("out:{t}");
            let Some(session) = self.state_in(mode, name, &key)? else {
                continue;
            };
            if h.lots[*k].is_none() {
                h.blocked[*k] = true;
                self.set_state_in(mode, name, "blocked", &serde_json::to_string(&h.blocked)?)?;
                self.store().clear_host_state(name, mode, &key)?;
                continue;
            }
            let today = calendar::ny(self.now()).0.to_string();
            let working = self
                .store()
                .working_order(name, mode, t, Side::Sell)?
                .is_some();
            if !working && session.as_str() < today.as_str() {
                self.store().clear_host_state(name, mode, &key)?;
            }
        }
        for (t, sleeve) in &held {
            let Some(k) = sleeve else { continue };
            let stops = self
                .store()
                .fills_in(name, mode, t)?
                .iter()
                .filter(|f| f.0 == "STP")
                .count();
            let key = format!("stop_fills:{t}");
            let seen: usize = self
                .state(name, &key)?
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            if stops > seen {
                h.blocked[*k] = true;
                self.set_state_in(mode, name, "blocked", &serde_json::to_string(&h.blocked)?)?;
                self.set_state_in(mode, name, &key, &stops.to_string())?;
            }
        }
        Ok(h)
    }

    fn start_day(&self, s: &dyn HostedStrategy, day: NaiveDate) -> Result<NaiveDate> {
        match self.state(s.name(), "start_close")? {
            Some(d) => Ok(d.parse()?),
            None => {
                self.set_state(s.name(), "start_close", &day.to_string())?;
                Ok(day)
            }
        }
    }

    pub fn decide(&self, s: &dyn HostedStrategy, day: NaiveDate) -> Result<Saved> {
        let session = calendar::next_trading_day(day).context("no next trading day")?;
        if let Some((sd, _, json)) =
            self.store()
                .targets_for(s.name(), self.mode, &session.to_string())?
            && sd == day.to_string()
        {
            return Ok(serde_json::from_str(&json)?);
        }
        let (dates, bars) = self.market(s, day)?;
        let start = self.start_day(s, day)?;
        let Some(i) = dates.iter().position(|d| *d == start) else {
            bail!("{}'s first close {start} is not in its bars", s.name());
        };
        let mut h = self.holdings(s)?;
        let signals = s.signals(&dates, &bars, i, &mut h)?;
        let last = dates.len() - 1;
        let closes = s
            .tickers()
            .iter()
            .map(|t| (t.clone(), bars[t][last].close))
            .collect();
        let saved = Saved { signals, closes };
        self.store().save_targets(
            s.name(),
            self.mode,
            &day.to_string(),
            &session.to_string(),
            s.version(),
            &serde_json::to_string(&saved)?,
        )?;
        Ok(saved)
    }

    pub fn charge_interest(&self, day: NaiveDate) -> Result<Vec<(String, f64)>> {
        let next = calendar::next_trading_day(day).context("no next trading day")?;
        let nights = (next - day).num_days().max(1) as u32;
        self.engine.charge_margin_nights(day, nights)
    }

    pub fn check_books(&self) -> Result<Vec<String>> {
        let mut problems = vec![];
        let away = self.away_entirely();
        for b in &self.bots {
            let name = b.s.name();
            if away.contains(name) {
                continue;
            }
            let mut mine = vec![];
            for h in self.store().halts(Some(name), self.mode)? {
                mine.push(format!("{name} is halted since {}: {}", h.since, h.detail));
            }
            for o in self.store().orders_with_status(self.mode, &["filled"])? {
                if o.strategy != name {
                    continue;
                }
                let got: f64 = self
                    .store()
                    .fills(self.mode, &o.order_ref)?
                    .iter()
                    .map(|f| f.shares)
                    .sum();
                if (got - o.shares).abs() > 1e-9 {
                    mine.push(format!(
                        "{}: the order filled {} shares but {} are booked",
                        o.order_ref, o.shares, got
                    ));
                }
            }
            if !mine.is_empty()
                && self.engine.settings_now().autonomy_for(name, self.mode) == Autonomy::Auto
                && self.store().halts(Some(name), self.mode)?.is_empty()
            {
                let text = mine.join("; ");
                self.store()
                    .set_halt(name, self.mode, "books_mismatch", &text)?;
                let _ = self.messenger.send(&format!(
                    "{name} halted: its book does not match the broker. {text}"
                ));
            }
            problems.extend(mine);
        }
        Ok(problems)
    }

    pub async fn evening(&self, day: NaiveDate) -> Result<String> {
        let (today, t) = calendar::ny(self.now());
        if !calendar::is_trading_day(day) {
            bail!("{day} is not a trading day");
        }
        if today < day || (today == day && t < calendar::close_time(day)) {
            bail!(
                "the {day} close has not happened yet: an evening run would decide on a partial bar"
            );
        }
        let refusals = self.refresh()?;
        if let Err(e) = self.engine.check_store_seal().await {
            eprintln!("the store's seal could not be checked: {e:#}");
        }
        let mut out = format!(
            "Evening run after the {day} close ({}). {}\n",
            self.mode,
            self.setup_line()
        );
        for r in &refusals {
            let _ = writeln!(out, "{r}");
        }
        let mut refused = self.refused();
        for a in self.away_entirely() {
            refused.insert(a, "set to the other mode".into());
        }
        for a in self.winding_down() {
            let _ = writeln!(
                out,
                "{a}: its mode row is not taken here, yet its {} book still holds shares: only its exits run here (on alerts they are told). Set its mode again on Strategies.",
                self.mode
            );
        }
        let (booked, updated) = self.engine.connect_check().await?;
        if self.mode == Mode::Live {
            self.set_state(
                "host",
                &format!("{EVENING_READ}{day}"),
                &self.now().to_rfc3339(),
            )?;
        }
        for (a, w) in self.switching_away() {
            let _ = writeln!(
                out,
                "{a}: switching to {} once its {} book holds nothing: it sells everything at the next open ({}).",
                w.to, self.mode, w.why
            );
        }
        let _ = writeln!(
            out,
            "Broker read back: {booked} fills booked, {updated} orders updated."
        );
        for n in self.pull_bars("strategy signals").await? {
            let _ = writeln!(out, "{n}");
        }
        let mut saved = vec![];
        for b in &self.bots {
            if refused.contains_key(b.s.name()) {
                saved.push(None);
                continue;
            }
            saved.push(Some(self.decide(b.s.as_ref(), day)?));
        }
        for (s, a) in self.charge_interest(day)? {
            let _ = writeln!(out, "Margin interest charged to {s}: ${a:.2}.");
        }
        for book in self.store().books(self.mode)? {
            let name = book.strategy.as_str();
            let over = self.engine.overdraft(name)?;
            if over <= 1e-9 {
                continue;
            }
            if self.bots.iter().any(|b| b.s.name() == name) {
                let _ = writeln!(
                    out,
                    "Overdraft: {name} is ${over:.2} below what its sleeves borrowed, from a core fill above the close it was sized at. It pays margin interest like any loan.",
                );
            } else {
                let _ = writeln!(
                    out,
                    "Overdraft: the {name} book's cash is ${over:.2} below zero, from a fill above the price it was checked at. It pays margin interest like any loan until it is paid back.",
                );
            }
        }
        let switching = self.switching_away();
        for (b, sv) in self.bots.iter().zip(&saved) {
            if switching.contains_key(b.s.name()) {
                continue;
            }
            if let Some(sv) = sv {
                let _ = writeln!(out, "{}", self.describe_plan(b.s.as_ref(), sv, day)?);
            }
        }
        for p in self.check_books()? {
            let _ = writeln!(out, "Books: {p}");
        }
        Ok(out)
    }

    pub fn intents(
        &self,
        s: &dyn HostedStrategy,
        saved: &Saved,
        session: NaiveDate,
    ) -> Result<(Vec<Intent>, Holdings)> {
        self.intents_in(s, saved, session, self.mode)
    }

    pub fn intents_in(
        &self,
        s: &dyn HostedStrategy,
        saved: &Saved,
        session: NaiveDate,
        mode: Mode,
    ) -> Result<(Vec<Intent>, Holdings)> {
        let (rule, after) = self.rule_intents_in(s, saved, session, mode)?;
        let h = self.holdings_in(s, mode)?;
        let price = |t: &str| saved.closes.get(t).copied().unwrap_or(f64::NAN);
        let active = self.active_instructions_in(s.name(), session, mode)?;
        let (kept, _, _) = self.apply_these(s, rule, &h, &price, &active);
        Ok((kept, after))
    }

    pub fn apply_instructions(
        &self,
        s: &dyn HostedStrategy,
        session: NaiveDate,
        rule: Vec<Intent>,
        h: &Holdings,
        price: &dyn Fn(&str) -> f64,
    ) -> Result<(Vec<Intent>, Vec<Intent>, Vec<String>)> {
        let active = self.active_instructions(s.name(), session)?;
        Ok(self.apply_these(s, rule, h, price, &active))
    }

    fn active_instructions(
        &self,
        name: &str,
        session: NaiveDate,
    ) -> Result<Vec<store::Instruction>> {
        self.active_instructions_in(name, session, self.mode)
    }

    fn active_instructions_in(
        &self,
        name: &str,
        session: NaiveDate,
        mode: Mode,
    ) -> Result<Vec<store::Instruction>> {
        let day = session.to_string();
        Ok(self
            .store()
            .instructions(Some(name), mode, &day)?
            .into_iter()
            .filter(|i| i.first_session.as_str() <= day.as_str())
            .collect())
    }

    pub fn preview_instruction(
        &self,
        s: &dyn HostedStrategy,
        extra: &store::Instruction,
    ) -> Result<Option<Applied>> {
        self.preview_instruction_in(s, extra, self.mode)
    }

    pub fn preview_instruction_in(
        &self,
        s: &dyn HostedStrategy,
        extra: &store::Instruction,
        mode: Mode,
    ) -> Result<Option<Applied>> {
        let session: NaiveDate = extra.first_session.parse()?;
        let Some((_, _, json)) = self
            .store()
            .targets_for(s.name(), mode, &session.to_string())?
        else {
            return Ok(None);
        };
        let saved: Saved = serde_json::from_str(&json)?;
        let (rule, _) = self.rule_intents_in(s, &saved, session, mode)?;
        let h = self.holdings_in(s, mode)?;
        let price = |t: &str| saved.closes.get(t).copied().unwrap_or(f64::NAN);
        let mut active = self.active_instructions_in(s.name(), session, mode)?;
        let (now, _, _) = self.apply_these(s, rule.clone(), &h, &price, &active);
        active.push(extra.clone());
        let (with, _, words) = self.apply_these(s, rule, &h, &price, &active);
        Ok(Some((now, with, words)))
    }

    fn apply_these(
        &self,
        s: &dyn HostedStrategy,
        rule: Vec<Intent>,
        h: &Holdings,
        price: &dyn Fn(&str) -> f64,
        active: &[store::Instruction],
    ) -> (Vec<Intent>, Vec<Intent>, Vec<String>) {
        let mut kept = rule;
        let mut dropped = vec![];
        let mut words = vec![];
        for i in active {
            let until = format!("until the {} open", i.last_session);
            match i.kind.as_str() {
                "skip_entries" => {
                    let (out, keep): (Vec<Intent>, Vec<Intent>) =
                        kept.into_iter().partition(|x| x.side == Side::Buy);
                    kept = keep;
                    if !out.is_empty() {
                        words.push(format!("instruction {}: no new entries {until}", i.id));
                    }
                    dropped.extend(out);
                }
                "hold_core" => {
                    let Some((core, _)) = h.core.as_ref() else {
                        continue;
                    };
                    let (out, keep): (Vec<Intent>, Vec<Intent>) = kept.into_iter().partition(|x| {
                        (x.side == Side::Sell && &x.symbol == core)
                            || (x.side == Side::Buy && !x.sleeve)
                    });
                    kept = keep;
                    if !out.is_empty() {
                        words.push(format!(
                            "instruction {}: holds the core's {core} {until}",
                            i.id
                        ));
                    }
                    dropped.extend(out);
                }
                "exit_sleeve" => {
                    let (out, keep): (Vec<Intent>, Vec<Intent>) = kept
                        .into_iter()
                        .partition(|x| x.side == Side::Buy && x.symbol == i.symbol);
                    kept = keep;
                    if !out.is_empty() {
                        words.push(format!(
                            "instruction {}: keeps the {} sleeve out {until}",
                            i.id, i.symbol
                        ));
                    }
                    dropped.extend(out);
                    let held = s.held();
                    let Some(k) = held
                        .iter()
                        .find(|(t, k)| t == &i.symbol && k.is_some())
                        .and_then(|x| x.1)
                    else {
                        continue;
                    };
                    let Some(lot) = h.lots.get(k).and_then(|l| l.as_ref()) else {
                        continue;
                    };
                    if kept
                        .iter()
                        .any(|x| x.side == Side::Sell && x.symbol == i.symbol)
                    {
                        continue;
                    }
                    let shares = lot.shares.round() as u32;
                    if shares == 0 {
                        continue;
                    }
                    kept.push(Intent {
                        strategy: s.name().to_string(),
                        version: s.version().to_string(),
                        symbol: i.symbol.clone(),
                        side: Side::Sell,
                        shares,
                        kind: OrderKind::MarketOnOpen,
                        est_price: price(&i.symbol),
                        stop: None,
                        sleeve: false,
                        slot: None,
                    });
                    words.push(format!(
                        "instruction {}: sells the {} sleeve at the open",
                        i.id, i.symbol
                    ));
                }
                _ => {}
            }
        }
        kept.sort_by_key(|i| (i.side == Side::Buy, i.symbol.clone()));
        (kept, dropped, words)
    }

    pub fn rule_intents(
        &self,
        s: &dyn HostedStrategy,
        saved: &Saved,
        session: NaiveDate,
    ) -> Result<(Vec<Intent>, Holdings)> {
        self.rule_intents_in(s, saved, session, self.mode)
    }

    fn rule_intents_in(
        &self,
        s: &dyn HostedStrategy,
        saved: &Saved,
        session: NaiveDate,
        mode: Mode,
    ) -> Result<(Vec<Intent>, Holdings)> {
        let h = self.holdings_in(s, mode)?;
        let price = |t: &str| match &self.sizing {
            Sizing::LastClose => saved.closes.get(t).copied().unwrap_or(f64::NAN),
            Sizing::Given(f) => f(t, session).unwrap_or(f64::NAN),
        };
        let plan = s.plan(&saved.signals, &h, session, &price)?;
        let mut by: BTreeMap<(String, bool), Summed> = BTreeMap::new();
        for t in &plan.step.trades {
            let side = if t.shares > 0.0 {
                Side::Buy
            } else {
                Side::Sell
            };
            let e = by
                .entry((t.ticker.clone(), side == Side::Buy))
                .or_insert((0.0, t.price, None, false, None));
            e.0 += t.shares.abs();
            if let (Some(k), Side::Buy) = (t.sleeve, side) {
                e.3 = true;
                e.2 = plan.after.lots[k].as_ref().and_then(|l| l.stop_price);
                e.4 = plan.after.lots[k].as_ref().map(|l| l.slot_dollars);
            }
        }
        let mut intents: Vec<Intent> = by
            .into_iter()
            .filter(|(_, (sh, ..))| *sh >= 1.0)
            .map(
                |((symbol, is_buy), (shares, price, stop, sleeve, slot))| Intent {
                    strategy: s.name().to_string(),
                    version: s.version().to_string(),
                    symbol,
                    side: if is_buy { Side::Buy } else { Side::Sell },
                    shares: shares.round() as u32,
                    kind: OrderKind::MarketOnOpen,
                    est_price: price,
                    stop: stop.map(|p| (p * 100.0).round() / 100.0),
                    sleeve,
                    slot,
                },
            )
            .collect();
        intents.sort_by_key(|i| (i.side == Side::Buy, i.symbol.clone()));
        Ok((intents, plan.after))
    }

    pub fn describe_plan(
        &self,
        s: &dyn HostedStrategy,
        saved: &Saved,
        day: NaiveDate,
    ) -> Result<String> {
        self.describe_plan_in(s, saved, day, self.mode)
    }

    pub fn describe_plan_in(
        &self,
        s: &dyn HostedStrategy,
        saved: &Saved,
        day: NaiveDate,
        mode: Mode,
    ) -> Result<String> {
        let session = calendar::next_trading_day(day).context("no next trading day")?;
        let (intents, _) = self.intents_in(s, saved, session, mode)?;
        let mut t = format!(
            "{} (version {}): at the {day} close the core wants {}; sleeves {}. ",
            s.name(),
            s.version(),
            saved.signals.core.as_deref().unwrap_or("nothing"),
            s.sleeve_names()
                .iter()
                .zip(&saved.signals.want)
                .map(|(n, w)| format!("{n} {}", if *w { "in" } else { "out" }))
                .collect::<Vec<_>>()
                .join(", "),
        );
        if intents.is_empty() {
            let _ = write!(
                t,
                "Nothing to send at the {session} open: the book already holds its targets."
            );
        } else {
            let _ = write!(t, "For the {session} open, from its book now:");
            for i in &intents {
                let _ = write!(
                    t,
                    " {} {} {} shares, about ${:.2} at the {day} close ${:.2}{};",
                    i.side,
                    i.symbol,
                    fmt_shares(i.shares as f64),
                    i.value(),
                    i.est_price,
                    i.stop
                        .map(|p| format!(", stop ${p:.2}"))
                        .unwrap_or_default()
                );
            }
        }
        Ok(t)
    }

    pub async fn pre_open(&self, session: NaiveDate) -> Result<(String, Vec<Sent>)> {
        let now = self.now();
        if calendar::session_day(now) != Some(session) || calendar::is_open(now) {
            bail!("orders for the {session} open go only before that open");
        }
        let refusals = self.refresh()?;
        if let Err(e) = self.engine.check_store_seal().await {
            eprintln!("the store's seal could not be checked: {e:#}");
        }
        let _ = self.engine.fix_option_day_value(self.now());
        let mut refused = self.refused();
        for a in self.away_entirely() {
            refused.insert(a, "set to the other mode".into());
        }
        let winding = self.winding_down();
        let switching = self.switching_away();
        let mut out = format!("Pre-open run for the {session} open ({}).\n", self.mode);
        for r in &refusals {
            let _ = writeln!(out, "{r}");
        }
        let mut sent = vec![];
        let (booked, updated) = self.engine.connect_check().await?;
        let _ = writeln!(
            out,
            "Broker read back: {booked} fills booked, {updated} orders updated."
        );
        let signal_day = previous_trading_day(session).context("no trading day before")?;
        let done_key = format!("sent:{session}");
        let mut caught_up = false;
        let mut bars_failed: Option<String> = None;
        for b in &self.bots {
            let s = b.s.as_ref();
            if refused.contains_key(s.name())
                || switching.contains_key(s.name())
                || self.state(s.name(), &done_key)?.is_some()
                || self
                    .store()
                    .targets_for(s.name(), self.mode, &session.to_string())?
                    .is_some()
            {
                continue;
            }
            if bars_failed.is_some() {
                continue;
            }
            if !caught_up {
                if let Err(e) = self.pull_bars("strategy signals (catch-up)").await {
                    let _ = writeln!(
                        out,
                        "{}: no saved signals from the {signal_day} close, and the bars cannot be read now ({e:#}); tried again on the next try. Bots with saved signals still send.",
                        s.name()
                    );
                    bars_failed = Some(format!("{e:#}"));
                    continue;
                }
                caught_up = true;
            }
            let _ = writeln!(
                out,
                "{}: no saved signals from the {signal_day} close; worked out now (catch-up).",
                s.name()
            );
            self.decide(s, signal_day)?;
        }
        if caught_up {
            self.charge_interest(signal_day)?;
        }
        for b in &self.bots {
            let s = b.s.as_ref();
            if let Some(why) = refused.get(s.name()) {
                if switching.contains_key(s.name()) {
                    let why = format!("the sale is not sent: {why}");
                    let _ = self.store().set_mode_switch_why(s.name(), &why);
                    let _ = writeln!(out, "{}: switching: {why}", s.name());
                }
                continue;
            }
            if self.state(s.name(), &done_key)?.is_some() {
                let _ = writeln!(
                    out,
                    "{}: orders for {session} already handed over; nothing new.",
                    s.name()
                );
                continue;
            }
            if let Some(w) = switching.get(s.name()) {
                let closes = self
                    .store()
                    .targets_for(s.name(), self.mode, &session.to_string())?
                    .and_then(|(_, _, j)| serde_json::from_str::<Saved>(&j).ok())
                    .map(|v| v.closes)
                    .unwrap_or_default();
                let sales = self.switch_sale_intents(b, &closes).await?;
                if sales.is_empty() {
                    let _ = writeln!(
                        out,
                        "{}: switching to {}; nothing left to sell here ({}).",
                        s.name(),
                        w.to,
                        w.why
                    );
                }
                let mut again = false;
                for i in sales {
                    let r = order_ref(s.name(), session, &i.symbol, i.side);
                    let outcome = if let Some(o) = self.store().order_by_ref(self.mode, &r)? {
                        format!("already sent before ({})", o.status)
                    } else {
                        match self.engine.submit_switch_sale(&b.key, &i).await {
                            Ok(Outcome::Sent { status, .. }) => format!("sent ({status})"),
                            Ok(Outcome::Skipped {
                                reason,
                                detail,
                                passing,
                                ..
                            }) => {
                                again |= passing;
                                format!("not sent: {} ({detail})", reason.as_str())
                            }
                            Ok(Outcome::Unknown { detail, .. }) => {
                                format!("sent, answer unknown ({detail})")
                            }
                            Err(e) => {
                                again = true;
                                format!("not sent: {e:#}")
                            }
                        }
                    };
                    if !outcome.starts_with("sent") {
                        let _ = self.store().set_mode_switch_why(
                            s.name(),
                            &format!("the sale of {} {}: {outcome}", i.shares, i.symbol),
                        );
                    }
                    let _ = writeln!(
                        out,
                        "{}: switching to {}: SELL {} {} market on open (about ${:.2}): {outcome}",
                        s.name(),
                        w.to,
                        fmt_shares(i.shares as f64),
                        i.symbol,
                        i.value()
                    );
                    sent.push(Sent {
                        strategy: s.name().to_string(),
                        intent: i,
                        outcome,
                    });
                }
                if !again {
                    self.set_state(s.name(), &done_key, &self.now().to_rfc3339())?;
                }
                continue;
            }
            let Some((_, _, json)) =
                self.store()
                    .targets_for(s.name(), self.mode, &session.to_string())?
            else {
                let _ = writeln!(
                    out,
                    "{}: no signals for the {session} open yet; nothing sent for it on this try.",
                    s.name()
                );
                continue;
            };
            let saved: Saved = serde_json::from_str(&json)?;
            let retry_mark = format!("retry:{session}");
            for (t, sleeve) in s.held() {
                let key = format!("entry:{t}");
                if sleeve.is_some() && self.state(s.name(), &key)?.as_deref() == Some(&retry_mark) {
                    self.store().clear_host_state(s.name(), self.mode, &key)?;
                }
            }
            let (rule, after) = self.rule_intents(s, &saved, session)?;
            let h_now = self.holdings(s)?;
            let price_of = |t: &str| saved.closes.get(t).copied().unwrap_or(f64::NAN);
            let (intents, held_back, said) =
                self.apply_instructions(s, session, rule, &h_now, &price_of)?;
            let (intents, held_back) = if winding.contains(s.name()) {
                let (sells, buys): (Vec<Intent>, Vec<Intent>) =
                    intents.into_iter().partition(|i| i.side == Side::Sell);
                for i in &buys {
                    let _ = writeln!(
                        out,
                        "{}: BUY {} {} not sent: it is set to the other mode; only its exits run in this {} book.",
                        s.name(),
                        fmt_shares(i.shares as f64),
                        i.symbol,
                        self.mode
                    );
                    if i.sleeve {
                        self.set_state(
                            s.name(),
                            &format!("entry:{}", i.symbol),
                            &session.to_string(),
                        )?;
                    }
                }
                (sells, held_back)
            } else {
                (intents, held_back)
            };
            for w in &said {
                let _ = writeln!(out, "{}: {w}", s.name());
            }
            for i in self
                .store()
                .instructions(Some(s.name()), self.mode, &session.to_string())?
                .iter()
                .filter(|i| {
                    i.kind == "exit_sleeve"
                        && i.first_session.as_str() <= session.to_string().as_str()
                })
            {
                if intents
                    .iter()
                    .any(|x| x.side == Side::Sell && x.symbol == i.symbol)
                {
                    self.set_state(s.name(), &format!("out:{}", i.symbol), &session.to_string())?;
                }
            }
            for i in held_back.iter().filter(|i| i.sleeve && i.side == Side::Buy) {
                self.set_state(
                    s.name(),
                    &format!("entry:{}", i.symbol),
                    &session.to_string(),
                )?;
            }
            self.engine.set_marks(&saved.closes);
            let mut again = false;
            for i in intents {
                let r = order_ref(s.name(), session, &i.symbol, i.side);
                let mut passing = false;
                let outcome = if let Some(o) = self.store().order_by_ref(self.mode, &r)? {
                    format!("already sent before ({})", o.status)
                } else {
                    match self.engine.submit(&b.key, &i).await? {
                        Outcome::Sent { status, .. } if status == "rejected" => {
                            "rejected by the broker: that ends this order's day (its reference is used); the next evening decides again".to_string()
                        }
                        Outcome::Sent { status, .. } => format!("sent ({status})"),
                        Outcome::Skipped {
                            reason,
                            detail,
                            passing: true,
                            ..
                        } => {
                            passing = true;
                            again = true;
                            format!(
                                "not sent yet: {} ({detail}); no answer, so it is tried again in five minutes while the pre-open window is open",
                                reason.as_str()
                            )
                        }
                        Outcome::Skipped { reason, detail, .. } => {
                            format!("not sent: {} ({detail})", reason.as_str())
                        }
                        Outcome::Unknown { detail, .. } => {
                            format!("sent, answer unknown ({detail})")
                        }
                    }
                };
                if i.sleeve && i.side == Side::Buy {
                    let mark = if passing {
                        retry_mark.clone()
                    } else {
                        session.to_string()
                    };
                    self.set_state(s.name(), &format!("entry:{}", i.symbol), &mark)?;
                }
                let _ = writeln!(
                    out,
                    "{}: {} {} {} shares (about ${:.2}): {outcome}",
                    s.name(),
                    i.side,
                    i.symbol,
                    fmt_shares(i.shares as f64),
                    i.value()
                );
                sent.push(Sent {
                    strategy: s.name().to_string(),
                    intent: i,
                    outcome,
                });
            }
            self.set_state(s.name(), "blocked", &serde_json::to_string(&after.blocked)?)?;
            if again {
                let _ = writeln!(
                    out,
                    "{}: not done for {session}: an order had no answer and goes again on the next try.",
                    s.name()
                );
            } else {
                self.set_state(s.name(), &done_key, &self.now().to_rfc3339())?;
            }
        }
        Ok((out, sent))
    }

    pub fn pre_open_done(&self, session: NaiveDate) -> Result<bool> {
        let key = format!("sent:{session}");
        let away = self.away_entirely();
        for b in &self.bots {
            if away.contains(b.s.name()) {
                continue;
            }
            if self.state(b.s.name(), &key)?.is_none() {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub async fn morning_check(&self, session: NaiveDate) -> Result<String> {
        let refusals = self.refresh()?;
        if let Err(e) = self.engine.check_store_seal().await {
            eprintln!("the store's seal could not be checked: {e:#}");
        }
        let mut out = format!(
            "Morning check, {session} ({}). {}\n",
            self.mode,
            self.setup_line()
        );
        for r in &refusals {
            let _ = writeln!(out, "{r}");
        }
        match self.engine.connect_check().await {
            Ok((b, u)) => {
                let _ = writeln!(
                    out,
                    "Gateway: up. Read back {b} fills, {u} order updates; stops re-priced off the real fills."
                );
            }
            Err(e) => {
                let _ = writeln!(
                    out,
                    "Gateway: NOT answering ({e:#}). Nothing else can be checked."
                );
                return Ok(out);
            }
        }
        let day = session.to_string();
        for b in &self.bots {
            let name = b.s.name();
            let orders: Vec<_> = self
                .store()
                .orders_for_day(self.mode, &day)?
                .into_iter()
                .filter(|o| o.strategy == name)
                .collect();
            let skips: Vec<_> = self
                .store()
                .skips(name, self.mode)?
                .into_iter()
                .filter(|(r, _, _)| r.contains(&session.format("%Y%m%d").to_string()))
                .collect();
            if orders.is_empty() && skips.is_empty() {
                let _ = writeln!(out, "{name}: no orders today.");
            }
            for (r, reason, detail) in &skips {
                let _ = writeln!(out, "{name}: {r} was not sent: {reason} ({detail}).");
            }
            for o in orders
                .iter()
                .filter(|o| o.parent_ref.is_none() || o.order_type != "STP")
            {
                if o.order_type == "STP" {
                    continue;
                }
                let fills = self.store().fills(self.mode, &o.order_ref)?;
                let preview = "the broker's preview passed";
                if fills.is_empty() {
                    let _ = writeln!(
                        out,
                        "{name}: {} {} {} {}: {preview}; status {}, no fill booked yet.",
                        o.order_ref, o.side, o.shares, o.symbol, o.status
                    );
                    continue;
                }
                let shares: f64 = fills.iter().map(|f| f.shares).sum();
                let avg = fills.iter().map(|f| f.shares * f.price).sum::<f64>() / shares;
                let commission: f64 = fills.iter().map(|f| f.commission).sum();
                let side_ok = fills.iter().all(|f| f.side == o.side);
                let ref_ok = fills.iter().all(|f| f.order_ref == o.order_ref);
                let _ = writeln!(
                    out,
                    "{name}: {} {preview}; filled {} of {} {} at ${avg:.4}, commission ${commission:.2}; side {}, reference {}, commission {}.",
                    o.order_ref,
                    fmt_shares(shares),
                    fmt_shares(o.shares),
                    o.symbol,
                    if side_ok { "right" } else { "WRONG" },
                    if ref_ok { "right" } else { "WRONG" },
                    if commission > 0.0 {
                        "booked"
                    } else {
                        "MISSING"
                    },
                );
                if let Some(st) = self
                    .store()
                    .orders_with_status(self.mode, store::STATUSES)?
                    .into_iter()
                    .find(|x| x.parent_ref.as_deref() == Some(o.order_ref.as_str()))
                {
                    let want = st
                        .stop_frac
                        .map(|f| (avg * (1.0 - f) * 100.0).round() / 100.0);
                    let ok = match (want, st.stop_price) {
                        (Some(w), Some(p)) => (w - p).abs() < 0.005,
                        _ => false,
                    };
                    let _ = writeln!(
                        out,
                        "{name}: its stop {} is {} at ${:.2}: {}.",
                        st.order_ref,
                        st.status,
                        st.stop_price.unwrap_or(f64::NAN),
                        if ok {
                            "re-priced off the real fill".to_string()
                        } else {
                            format!(
                                "NOT at the real fill's level (${:.2})",
                                want.unwrap_or(f64::NAN)
                            )
                        }
                    );
                }
            }
        }
        let problems = self.engine.last_reconcile();
        let halts = self.store().halts(None, self.mode)?;
        if problems.is_empty() && halts.is_empty() {
            let _ = writeln!(out, "Books: they match the account, no halt.");
        } else {
            for p in problems {
                let _ = writeln!(out, "Books: {p}");
            }
            for h in halts {
                let _ = writeln!(out, "Halt: {} since {}: {}", h.strategy, h.since, h.detail);
            }
        }
        for p in self.check_books()? {
            let _ = writeln!(out, "Books: {p}");
        }
        Ok(out)
    }
}

pub fn market_from(all: BTreeMap<String, Vec<Bar>>) -> Result<Bars> {
    let mut days: Option<std::collections::BTreeSet<NaiveDate>> = None;
    for b in all.values() {
        let d: std::collections::BTreeSet<NaiveDate> = b.iter().map(|x| x.date).collect();
        days = Some(match days {
            None => d,
            Some(x) => x.intersection(&d).copied().collect(),
        });
    }
    let dates: Vec<NaiveDate> = days.unwrap_or_default().into_iter().collect();
    let bars = all
        .into_iter()
        .map(|(t, b)| {
            let v: Vec<Bar> = b
                .into_iter()
                .filter(|x| dates.binary_search(&x.date).is_ok())
                .collect();
            (t, v)
        })
        .collect();
    Ok((dates, bars))
}

pub fn previous_trading_day(day: NaiveDate) -> Option<NaiveDate> {
    let mut d = day.pred_opt()?;
    for _ in 0..15 {
        if calendar::is_trading_day(d) {
            return Some(d);
        }
        d = d.pred_opt()?;
    }
    None
}
