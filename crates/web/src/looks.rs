use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::Duration;

use chrono::{DateTime, NaiveDate, Utc};
use serde_json::{Value, json};

use super::{App, Inner, symbol_ok};
use alerts::Messenger;
use engine::{OrderPort, calendar};

pub const MOVE_PCT: f64 = 3.0;
const MARK: &str = "bigdata_look:";
const CLOSES_MARK: &str = "bigdata_look_closes:";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    Watch,
    Scan,
    Halt,
    Move,
}

impl Why {
    fn code(self) -> &'static str {
        match self {
            Why::Watch => "watch",
            Why::Scan => "scan",
            Why::Halt => "halt",
            Why::Move => "move",
        }
    }
}

pub const LOOK_MAX: Duration = Duration::from_secs(120);
const TRIES: u64 = 2;
const TELL_AFTER: Duration = Duration::from_secs(60);

#[derive(Default)]
pub struct Looks {
    queue: Mutex<VecDeque<(NaiveDate, String)>>,
    wake: tokio::sync::Notify,
    claim: Mutex<()>,
    #[allow(clippy::type_complexity)]
    told: Mutex<(Vec<(String, bool)>, Option<std::time::Instant>)>,
    held_told: Mutex<Option<NaiveDate>>,
    broken: Mutex<Option<String>>,
}

#[derive(Debug, Default, Clone)]
pub struct LookDone {
    pub searched: bool,
    pub items: usize,
    pub credits: f64,
    pub sources: Vec<String>,
    pub held: Option<String>,
    pub failed: Option<String>,
}

fn ny_clock(t: DateTime<Utc>) -> String {
    calendar::ny(t).1.format("%-I:%M %p").to_string()
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    pub fn bigdata_on(&self) -> bool {
        self.bigdata_state() == "on"
    }

    pub fn bigdata_state(&self) -> &'static str {
        let key = station_core::Env::load(&self.root)
            .ok()
            .and_then(|e| crate::vendors::Bigdata::from_env(&e))
            .is_some();
        if !key {
            return "no key";
        }
        let on = self
            .store()
            .news_switches()
            .unwrap_or_default()
            .get(crate::newsfeed::BIGDATA_SOURCE)
            .is_some_and(|x| x.0);
        if on { "on" } else { "off" }
    }

    pub fn held_symbols(&self) -> Vec<String> {
        self.store()
            .query_json(
                "SELECT DISTINCT symbol FROM positions WHERE ABS(shares) > 1e-9 ORDER BY symbol",
                &[],
            )
            .unwrap_or_default()
            .iter()
            .filter_map(|r| r["symbol"].as_str().map(str::to_string))
            .collect()
    }

    pub fn held_or_watched(&self) -> Vec<String> {
        let mut out = self.held_symbols();
        for l in self.store().watchlists().unwrap_or_default() {
            for i in l.items {
                if !out.contains(&i.symbol) {
                    out.push(i.symbol);
                }
            }
        }
        out
    }

    fn look_key(&self, symbol: &str) -> String {
        format!("{MARK}{}:{symbol}", calendar::ny(self.host.now()).0)
    }

    pub fn bigdata_broken(&self) -> Option<String> {
        self.looks
            .broken
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    pub(crate) fn usage_broke(&self, e: &str) {
        let mut b = self.looks.broken.lock().unwrap_or_else(|p| p.into_inner());
        if b.is_some() {
            return;
        }
        let why = format!(
            "Bigdata's usage could not be written to the store ({e}): the looks and the news rounds ask nothing more until the service restarts"
        );
        *b = Some(why.clone());
        drop(b);
        self.host.notify(&format!("Bigdata stopped: {why}."));
    }

    fn look_mark(&self, key: &str) -> Option<Value> {
        self.store()
            .mark(key)
            .ok()
            .flatten()
            .and_then(|v| serde_json::from_str(&v).ok())
    }

    pub fn want_look(&self, symbol: &str, why: Why, words: &str) {
        let symbol = symbol.trim().to_ascii_uppercase();
        if !symbol_ok(&symbol) || !self.bigdata_on() {
            return;
        }
        let day = calendar::ny(self.host.now()).0;
        let key = self.look_key(&symbol);
        let reason =
            json!({"why": why.code(), "words": words, "at": store::stamp(self.host.now())});
        let _one = self.looks.claim.lock().unwrap_or_else(|p| p.into_inner());
        let queue = |m: &Value| {
            if self.store().set_mark(&key, Some(&m.to_string())).is_ok() {
                self.looks
                    .queue
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .push_back((day, symbol.clone()));
                self.looks.wake.notify_one();
            }
        };
        match self.look_mark(&key) {
            Some(mut m) => {
                let had = m["reasons"]
                    .as_array()
                    .is_some_and(|a| a.iter().any(|r| r["why"] == why.code()));
                if !had && let Some(a) = m["reasons"].as_array_mut() {
                    a.push(reason);
                }
                let again = matches!(m["state"].as_str(), Some("failed" | "held back" | "off"))
                    && m["spent"] != true
                    && m["tries"].as_u64().unwrap_or(1) < TRIES;
                if again {
                    m["state"] = json!("waiting");
                    queue(&m);
                } else if !had {
                    let _ = self.store().set_mark(&key, Some(&m.to_string()));
                }
            }
            None => queue(&json!({"state": "waiting", "tries": 0, "reasons": [reason]})),
        }
    }

    pub fn saw_quote(&self, symbol: &str, last: Option<f64>, close: Option<f64>, how: &str) {
        if !calendar::is_open(self.host.now()) {
            return;
        }
        let (Some(l), Some(c)) = (last, close) else {
            return;
        };
        self.saw_move(symbol, l, c, how);
    }

    fn saw_move(&self, symbol: &str, last: f64, prev: f64, how: &str) {
        if !(last.is_finite() && prev.is_finite() && last > 0.0 && prev > 0.0) {
            return;
        }
        let pct = (last - prev) / prev * 100.0;
        if pct.abs() < MOVE_PCT || !self.held_symbols().iter().any(|s| s == symbol) {
            return;
        }
        self.want_look(
            symbol,
            Why::Move,
            &format!("{symbol} moved {pct:+.1}% today ({how})"),
        );
    }

    pub fn judge_closes(&self) {
        let day = calendar::ny(self.host.now()).0;
        let mark = format!("{CLOSES_MARK}{day}");
        if self.store().mark(&mark).ok().flatten().is_some() {
            return;
        }
        let done = format!(
            "{}evening:{day}",
            if self.mode == station_core::Mode::Live {
                "live:"
            } else {
                ""
            }
        );
        if self
            .store()
            .host_state("host", self.mode, &done)
            .ok()
            .flatten()
            .is_none()
        {
            return;
        }
        let _ = self
            .store()
            .set_mark(&mark, Some(&store::stamp(self.host.now())));
        for s in self.held_symbols() {
            let bars = self.store().bars(&s).unwrap_or_default();
            if let [.., a, b] = bars.as_slice()
                && b.date == day
            {
                self.saw_move(&s, b.close, a.close, "the evening run's closes");
            }
        }
    }

    pub fn looks_for_hits(&self, scan: &Value) {
        let mine = self.held_or_watched();
        let mut hits: Vec<(usize, String, String)> = vec![];
        for h in scan["hits"].as_array().into_iter().flatten() {
            let Some(s) = h["symbol"].as_str() else {
                continue;
            };
            let Some(rank) = mine.iter().position(|m| m == s) else {
                continue;
            };
            let what = h["pattern"]
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| format!("volume {}x", h["rel_volume"]));
            let bar = h["bar"]["date"].as_str().unwrap_or("");
            hits.push((
                rank,
                s.to_string(),
                format!("{s}: scan hit, {what} on the {bar} bar"),
            ));
        }
        hits.sort_by_key(|h| h.0);
        for (_, s, words) in hits {
            self.want_look(&s, Why::Scan, &words);
        }
    }

    pub fn looks_for_halts(&self, items: &[news::Headline]) {
        let today = calendar::ny(self.host.now()).0;
        let held = self.held_symbols();
        for h in items {
            if calendar::ny(h.published_at).0 != today {
                continue;
            }
            for s in h.symbols.iter().filter(|s| held.contains(s)) {
                self.want_look(
                    s,
                    Why::Halt,
                    &format!(
                        "{s}: trading halt read at {} (Nasdaq halts)",
                        ny_clock(h.published_at)
                    ),
                );
            }
        }
    }

    pub fn look_once(
        &self,
        symbol: &str,
        search: impl FnOnce(Value) -> Result<Value, String>,
    ) -> LookDone {
        self.look_once_then(symbol, || Ok(()), search)
    }

    pub(crate) fn look_once_then(
        &self,
        symbol: &str,
        before: impl FnOnce() -> Result<(), String>,
        search: impl FnOnce(Value) -> Result<Value, String>,
    ) -> LookDone {
        use crate::newsfeed::{BIGDATA_LOOK_CREDITS, BIGDATA_LOOK_USUAL, BigdataAsk, LOOK_UNIT};
        static ONE: Mutex<()> = Mutex::new(());
        let _one = ONE.lock().unwrap_or_else(|p| p.into_inner());
        let mut out = LookDone::default();
        if let Some(why) = self.bigdata_broken() {
            out.held = Some(why);
            return out;
        }
        let spent = match self.bigdata_looks_spent_checked() {
            Ok(s) => s,
            Err(e) => {
                out.held = Some(format!(
                    "today's credits for looks cannot be read from the store ({e}), so nothing is asked"
                ));
                return out;
            }
        };
        if spent >= BIGDATA_LOOK_CREDITS {
            out.held = Some(format!(
                "today's {BIGDATA_LOOK_CREDITS:.0} credits for looks are spent ({spent:.0})"
            ));
            return out;
        }
        if let Err(e) = before() {
            out.failed = Some(e);
            return out;
        }
        let (words, _) = crate::newsfeed::bigdata_asks(&[symbol.to_string()]).remove(0);
        let ask = BigdataAsk {
            words,
            symbols: vec![symbol.to_string()],
            market: false,
        };
        out.searched = true;
        let answer = match search(crate::newsfeed::bigdata_look_body(
            &ask.words,
            self.host.now(),
        )) {
            Ok(v) => v,
            Err(e) => {
                if crate::vendors::may_have_billed(&e) {
                    self.count_lost_search();
                    out.credits = BIGDATA_LOOK_USUAL;
                }
                out.failed = Some(e);
                return out;
            }
        };
        for r in answer["results"].as_array().into_iter().flatten() {
            let name = news::clean_text(r["source"]["name"].as_str().unwrap_or(""));
            if !name.is_empty() && !out.sources.contains(&name) {
                out.sources.push(name);
            }
        }
        match self.store_bigdata(&ask, &answer, LOOK_UNIT) {
            Ok((r, _, credits)) => {
                out.items = r.items.len();
                out.credits = credits;
            }
            Err(e) => {
                self.usage_broke(&e.to_string());
                out.credits = BIGDATA_LOOK_USUAL;
                out.failed = Some(format!("read, but could not be stored: {e}"));
            }
        }
        out
    }

    pub(crate) fn count_lost_search(&self) {
        self.count_lost_search_on(calendar::ny(self.host.now()).0);
    }

    fn count_lost_search_on(&self, day: NaiveDate) {
        use crate::newsfeed::{BIGDATA_LOOK_USUAL, LOOK_UNIT};
        let day = day.to_string();
        let w = self.fault("usage write").and_then(|_| {
            self.store()
                .add_vendor_usage(&day, "bigdata", BIGDATA_LOOK_USUAL, LOOK_UNIT, 0)
        });
        if let Err(e) = w {
            self.usage_broke(&e.to_string());
        }
    }

    pub fn take_look(&self) -> Option<(NaiveDate, String)> {
        self.looks
            .queue
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .pop_front()
    }

    fn looks_empty(&self) -> bool {
        self.looks
            .queue
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .is_empty()
    }

    pub fn next_look(&self, search: impl FnOnce(Value) -> Result<Value, String>) -> Option<String> {
        let (day, symbol) = self.take_look()?;
        self.make_look(day, &symbol, search);
        self.tell_looks(self.looks_empty());
        Some(symbol)
    }

    pub fn make_look(
        &self,
        day: NaiveDate,
        symbol: &str,
        search: impl FnOnce(Value) -> Result<Value, String>,
    ) {
        let key = format!("{MARK}{day}:{symbol}");
        let Some(mut m) = self.look_mark(&key) else {
            return;
        };
        if !matches!(m["state"].as_str(), Some("waiting" | "queued")) {
            return;
        }
        if day != calendar::ny(self.host.now()).0 {
            return self.end_look(
                day,
                symbol,
                "it was still waiting at midnight: ended, not asked",
            );
        }
        m["tries"] = json!(m["tries"].as_u64().unwrap_or(0) + 1);
        if !self.bigdata_on() {
            m["state"] = json!("off");
            let _ = self.store().set_mark(&key, Some(&m.to_string()));
            return;
        }
        let _ = self.store().set_mark(&key, Some(&m.to_string()));
        let searching = || {
            let _one = self.looks.claim.lock().unwrap_or_else(|p| p.into_inner());
            let mut m = self.look_mark(&key).ok_or("the look's record is gone")?;
            if !matches!(m["state"].as_str(), Some("waiting" | "queued")) {
                return Err("the look was already ended; nothing asked".to_string());
            }
            m["state"] = json!("searching");
            self.store()
                .set_mark(&key, Some(&m.to_string()))
                .map_err(|e| format!("the look's record could not be written ({e}); nothing asked"))
        };
        let done = self.look_once_then(symbol, searching, search);
        self.finish_look(day, symbol, done, None);
    }

    pub fn look_lost(&self, day: NaiveDate, symbol: &str, why: &str) {
        let key = format!("{MARK}{day}:{symbol}");
        let state = self
            .look_mark(&key)
            .and_then(|m| m["state"].as_str().map(str::to_string));
        match state.as_deref() {
            Some("searching") => {
                self.count_lost_search_on(day);
                let done = LookDone {
                    searched: true,
                    credits: crate::newsfeed::BIGDATA_LOOK_USUAL,
                    failed: Some(format!(
                        "not known: Bigdata may have answered ({why}); counted at a look's usual cost"
                    )),
                    ..Default::default()
                };
                self.finish_look(day, symbol, done, Some("not known"));
            }
            Some("waiting" | "queued") => {
                let done = LookDone {
                    failed: Some(format!("{why}; nothing asked")),
                    ..Default::default()
                };
                self.finish_look(day, symbol, done, Some("searching"));
            }
            _ => {}
        }
    }

    fn end_look(&self, day: NaiveDate, symbol: &str, why: &str) {
        let key = format!("{MARK}{day}:{symbol}");
        let _one = self.looks.claim.lock().unwrap_or_else(|p| p.into_inner());
        let Some(mut m) = self.look_mark(&key) else {
            return;
        };
        m["state"] = json!("ended");
        let _ = self.store().set_mark(&key, Some(&m.to_string()));
        self.told(format!("{symbol} ({day}): {why}"), false);
    }

    fn finish_look(&self, day: NaiveDate, symbol: &str, done: LookDone, force: Option<&str>) {
        let key = format!("{MARK}{day}:{symbol}");
        let now = self.host.now();
        let one = self.looks.claim.lock().unwrap_or_else(|p| p.into_inner());
        let Some(mut m) = self.look_mark(&key) else {
            return;
        };
        let at = m["state"].as_str().unwrap_or("");
        let open = match force {
            Some("not known") => at == "searching",
            Some(_) => matches!(at, "waiting" | "queued"),
            None => matches!(at, "searching" | "waiting" | "queued"),
        };
        if !open {
            return;
        }
        if force == Some("searching") {
            m["tries"] = json!(m["tries"].as_u64().unwrap_or(0) + 1);
        }
        let reasons: Vec<Value> = m["reasons"].as_array().cloned().unwrap_or_default();
        let first = reasons
            .first()
            .and_then(|r| r["words"].as_str())
            .unwrap_or("")
            .to_string();
        let all: Vec<String> = reasons
            .iter()
            .map(|r| {
                let at = r["at"]
                    .as_str()
                    .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
                    .map(|t| format!(" ({})", ny_clock(t.with_timezone(&Utc))))
                    .unwrap_or_default();
                format!("{}{at}", r["words"].as_str().unwrap_or(""))
            })
            .collect();
        let n = done.items;
        let plural = if n == 1 { "" } else { "s" };
        let result = match (&done.held, &done.failed) {
            (Some(why), _) => format!("look held back: {why}"),
            (None, Some(e)) if force == Some("not known") => e.clone(),
            (None, Some(e)) => format!("the search failed: {e}"),
            _ => format!("{n} headline{plural}"),
        };
        let title = format!("{first}: {result}");
        let sources = if done.sources.is_empty() {
            "none named".to_string()
        } else {
            done.sources
                .iter()
                .take(6)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        };
        let cost = if done.searched {
            format!("{:.1} credits", done.credits)
        } else {
            "nothing asked".into()
        };
        let why = format!(
            "Bigdata look made by the program at {}: {}. Sources: {sources}. Cost: {cost}.",
            ny_clock(now),
            all.join("; ")
        );
        let source = if reasons.iter().any(|r| r["why"] == "watch") {
            "watch"
        } else {
            "scan"
        };
        let evidence = json!({"look": {
            "day": day.to_string(), "at": store::stamp(now), "reasons": reasons,
            "headlines": n, "sources": done.sources, "credits": done.credits,
            "searched": done.searched, "held_back": done.held, "failed": done.failed,
            "try": m["tries"],
        }, "src": format!("table screen_marks, row key={key}; table vendor_usage, unit \"credits, look\"; table news_items, source BIGDATA, symbol {symbol}")});
        let idea = self
            .store()
            .add_idea(
                source,
                "look",
                symbol,
                &title,
                &why,
                &evidence.to_string(),
                None,
            )
            .ok();
        let spent = done.credits > 0.0 || done.searched && done.failed.is_none();
        m["state"] = json!(match (force, &done.held, &done.failed) {
            (Some("not known"), _, _) => "not known",
            (_, Some(_), _) => "held back",
            (_, None, Some(_)) => "failed",
            _ => "done",
        });
        m["spent"] = json!(spent);
        m["idea"] = json!(idea);
        m["told"] = json!(reasons.len());
        let _ = self.store().set_mark(&key, Some(&m.to_string()));
        drop(one);
        if done.held.is_some() {
            let mut t = self
                .looks
                .held_told
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            if *t == Some(day) {
                return;
            }
            *t = Some(day);
            return self.told(
                format!("{symbol}: {result}; looks held back later today are not told again"),
                idea.is_some(),
            );
        }
        self.told(
            format!(
                "{symbol}: {} · {result} · {cost}{}",
                all.join("; "),
                if done.searched && n > 0 {
                    format!(" · {sources}")
                } else {
                    String::new()
                }
            ),
            idea.is_some(),
        );
    }

    fn told(&self, line: String, idea: bool) {
        let mut t = self.looks.told.lock().unwrap_or_else(|p| p.into_inner());
        t.0.push((line, idea));
        t.1.get_or_insert_with(std::time::Instant::now);
    }

    pub fn tell_looks(&self, now: bool) {
        let lines = {
            let mut t = self.looks.told.lock().unwrap_or_else(|p| p.into_inner());
            let due = t.1.is_some_and(|at| now || at.elapsed() >= TELL_AFTER);
            if !due || t.0.is_empty() {
                return;
            }
            t.1 = None;
            std::mem::take(&mut t.0)
        };
        let ideas = if lines.iter().any(|l| l.1) {
            " In Ideas."
        } else {
            ""
        };
        let text = match lines.as_slice() {
            [(one, _)] => format!("Bigdata look, {one}.{ideas}"),
            many => format!(
                "Bigdata looks, {}: {}.{ideas}",
                many.len(),
                many.iter()
                    .map(|l| l.0.as_str())
                    .collect::<Vec<_>>()
                    .join(" | ")
            ),
        };
        self.host.notify(&text);
    }

    pub fn later_reasons(&self, idea: &serde_json::Map<String, Value>) -> Vec<String> {
        if idea.get("kind").and_then(|k| k.as_str()) != Some("look") {
            return vec![];
        }
        let ev: Value = idea
            .get("evidence")
            .and_then(|e| e.as_str())
            .and_then(|e| serde_json::from_str(e).ok())
            .unwrap_or(Value::Null);
        let (Some(day), Some(sym)) = (
            ev["look"]["day"].as_str(),
            idea.get("symbol").and_then(|s| s.as_str()),
        ) else {
            return vec![];
        };
        let told = ev["look"]["reasons"].as_array().map_or(0, |a| a.len());
        self.look_mark(&format!("{MARK}{day}:{sym}"))
            .and_then(|m| m["reasons"].as_array().cloned())
            .unwrap_or_default()
            .iter()
            .skip(told)
            .filter_map(|r| r["words"].as_str().map(str::to_string))
            .collect()
    }

    pub fn requeue_and_tidy(&self) {
        let day = calendar::ny(self.host.now()).0;
        let oldest = (day - chrono::Duration::days(store::NEWS_KEEP_DAYS)).to_string();
        let rows = self
            .store()
            .query_json(
                "SELECT key, value FROM screen_marks WHERE key LIKE 'bigdata_look%'",
                &[],
            )
            .unwrap_or_default();
        for r in rows {
            let key = r["key"].as_str().unwrap_or("");
            if key
                .strip_prefix(MARK)
                .or_else(|| key.strip_prefix(CLOSES_MARK))
                .is_some_and(|rest| rest.get(..10).is_none_or(|d| d < oldest.as_str()))
            {
                let _ = self.store().set_mark(key, None);
                continue;
            }
            let Some((d, sym)) = key
                .strip_prefix(MARK)
                .and_then(|rest| rest.split_once(':'))
                .and_then(|(d, s)| Some((d.parse::<NaiveDate>().ok()?, s.to_string())))
            else {
                continue;
            };
            let state = serde_json::from_str::<Value>(r["value"].as_str().unwrap_or(""))
                .ok()
                .and_then(|m| m["state"].as_str().map(str::to_string))
                .unwrap_or_default();
            match state.as_str() {
                "searching" => self.look_lost(d, &sym, "the service stopped during its search"),
                "waiting" | "queued" if d == day => {
                    let mut q = self.looks.queue.lock().unwrap_or_else(|p| p.into_inner());
                    if !q.iter().any(|j| j.0 == d && j.1 == sym) {
                        q.push_back((d, sym));
                    }
                }
                "waiting" | "queued" => self.end_look(
                    d,
                    &sym,
                    "it was still waiting at midnight: ended, not asked",
                ),
                _ => {}
            }
        }
    }
}

pub async fn run<P: OrderPort + 'static, M: Messenger + Clone + 'static>(app: App<P, M>) {
    let mut day = None;
    loop {
        let today = calendar::ny(app.host.now()).0;
        if day != Some(today) {
            day = Some(today);
            app.requeue_and_tidy();
        }
        app.judge_closes();
        while let Some((d, sym)) = app.take_look() {
            let a = app.clone();
            let s = sym.clone();
            let job = tokio::task::spawn_blocking(move || {
                let b = station_core::Env::load(&a.root)
                    .ok()
                    .and_then(|e| crate::vendors::Bigdata::from_env(&e));
                a.make_look(d, &s, |body| match b {
                    Some(b) => b.news_search(body),
                    None => Err("Bigdata.com has no key".into()),
                })
            });
            match tokio::time::timeout(LOOK_MAX, job).await {
                Ok(Ok(())) => {}
                Ok(Err(_)) => app.look_lost(d, &sym, "the search task stopped unexpectedly"),
                Err(_) => app.look_lost(
                    d,
                    &sym,
                    &format!(
                        "the search did not return in {} seconds",
                        LOOK_MAX.as_secs()
                    ),
                ),
            }
            app.tell_looks(app.looks_empty());
        }
        app.tell_looks(true);
        let _ = tokio::time::timeout(Duration::from_secs(60), app.looks.wake.notified()).await;
    }
}

pub fn start<P: OrderPort + 'static, M: Messenger + Clone + 'static>(app: &App<P, M>) {
    tokio::spawn(run(app.clone()));
}
