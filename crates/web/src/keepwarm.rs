use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::Inner;
use super::chat::{self, ChatSettings, Gear, NoRoom};
use alerts::Messenger;
use engine::OrderPort;

pub const KEEP_DEFAULT: i64 = 30;
pub const KEEP_MAX: i64 = 240;
pub const LIFE_MIN: u32 = 60;
pub const MARGIN_MIN: u32 = 5;
const API_SAID: &str = "Claude API returned ";
pub const PLACEHOLDER: &str = "warmup";
pub const PLACEHOLDER_TOKENS: u64 = 64;

pub fn plan(
    answered: Duration,
    keep: Duration,
    life: Duration,
    margin: Duration,
) -> (Vec<Duration>, Duration) {
    let end = answered + keep;
    let mut lapse = life;
    let mut at = vec![];
    if keep.is_zero() || margin >= life {
        return (at, lapse);
    }
    while lapse < end {
        let r = lapse - margin;
        at.push(r);
        lapse = r + life;
    }
    (at, lapse)
}

pub fn refresh_body(model: &str, system: &Value, tools: &Value) -> Value {
    json!({
        "model": model, "max_tokens": 0, "system": system, "tools": tools,
        "messages": [{"role": "user", "content": PLACEHOLDER}],
    })
}

pub fn refresh_read(model: &str, prefix: u64) -> f64 {
    chat::cost(
        model,
        &claude::Usage {
            input: PLACEHOLDER_TOKENS,
            cache_read: prefix,
            ..Default::default()
        },
    )
}

pub fn refresh_most(model: &str, prefix: u64) -> f64 {
    chat::cost(
        model,
        &claude::Usage {
            input: PLACEHOLDER_TOKENS,
            cache_write: prefix,
            cache_write_1h: prefix,
            ..Default::default()
        },
    )
}

pub fn cost_words(s: &ChatSettings, prefix: u64) -> String {
    let m = Duration::from_secs(60);
    let (at, _) = plan(
        m,
        m * s.keep_warm_minutes.clamp(0, KEEP_MAX) as u32,
        m * LIFE_MIN,
        m * MARGIN_MIN,
    );
    if s.lean_mode {
        return "Off: Lean / Tool-only mode skips cache warmups ($0.00).".into();
    }
    if s.keep_warm_minutes <= 0 {
        return "Off: the context lapses an hour after the last request.".into();
    }
    if at.is_empty() {
        return format!(
            "{} minutes: the hour the context is cached already covers it; no refresh, $0.00.",
            s.keep_warm_minutes
        );
    }
    let n = at.len() as f64;
    format!(
        "{} minutes: {} refresh(es) after an answer, about ${:.2} on QUICK and ${:.2} on DEEP while the cache holds (about {prefix} tokens read each); at most ${:.2} and ${:.2} if it dropped the context and each refresh writes it again.",
        s.keep_warm_minutes,
        at.len(),
        n * refresh_read(&s.quick_model, prefix),
        n * refresh_read(&s.deep_model, prefix),
        n * refresh_most(&s.quick_model, prefix),
        n * refresh_most(&s.deep_model, prefix),
    )
}

pub fn line(w: &WarmView, now: chrono::DateTime<chrono::Utc>) -> Option<String> {
    let until = chrono::DateTime::parse_from_rfc3339(&w.until_utc).ok()?;
    if until <= now {
        return None;
    }
    let gear = w.gear.to_uppercase();
    let most = if w.status == "on" && w.sent < w.planned {
        " at most"
    } else {
        ""
    };
    Some(if w.status.starts_with("ended") {
        format!("{gear} context ready until {}", w.until)
    } else {
        format!(
            "{gear} context kept ready until {}{most} · about ${:.2}, at most ${:.2}",
            w.until, w.about_usd, w.at_most_usd
        )
    })
}

pub fn stopped_words(at: &str, refused: bool) -> String {
    let why = if refused {
        "the API did not take the refresh"
    } else {
        "no answer"
    };
    format!("Keep-ready stopped at {at}: {why}")
}

fn api_answered(e: &claude::StreamError) -> bool {
    e.message.starts_with(API_SAID)
}

enum Stop {
    Changed,
    NotSent(String),
    Refused(String),
    NoAnswer(String),
}

#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct WarmView {
    pub gear: String,
    pub model: String,
    pub until: String,
    pub until_utc: String,
    pub planned: usize,
    pub sent: usize,
    pub about_usd: f64,
    pub at_most_usd: f64,
    pub spent_usd: f64,
    pub status: String,
}

pub struct Warm {
    pub view: WarmView,
    id: u64,
    prefix: Arc<Prefix>,
    task: Option<tokio::task::AbortHandle>,
}

static WARM_IDS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

#[derive(Default)]
pub struct TurnSeen {
    pub last_start: Option<Instant>,
    pub cached: bool,
    pub prompt_tokens: u64,
}

struct Prefix {
    gear: Gear,
    model: String,
    effort: String,
    system: Value,
    tools: Value,
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    pub fn set_keep_warm_minute(&self, d: Duration) {
        self.chat.lock().expect("chat").warm_minute = Some(d);
    }

    pub fn set_keep_warm_pause(&self, d: Duration) {
        self.chat.lock().expect("chat").warm_pause = Some(d);
    }

    pub(crate) fn warm_pause(&self) -> Option<Duration> {
        self.chat.lock().expect("chat").warm_pause
    }

    fn warm_minute(&self) -> Duration {
        self.chat
            .lock()
            .expect("chat")
            .warm_minute
            .unwrap_or(Duration::from_secs(60))
    }

    pub(crate) fn prefix_estimate(&self, s: &ChatSettings) -> u64 {
        let (system, tools) = self.askj_prefix(s);
        crate::pack::token_estimate(&format!("{system}{tools}")) as u64
    }

    pub(crate) fn stop_warm(&self) {
        if let Some(w) = self.chat.lock().expect("chat").warm.take()
            && let Some(t) = w.task
        {
            t.abort();
        }
    }

    fn warm_update(&self, id: u64, f: impl FnOnce(&mut WarmView)) {
        if let Some(w) = self.chat.lock().expect("chat").warm.as_mut()
            && w.id == id
        {
            f(&mut w.view);
        }
    }

    fn warm_end(&self, id: u64) {
        let mut c = self.chat.lock().expect("chat");
        if c.warm.as_ref().is_some_and(|w| w.id == id) {
            c.warm = None;
        }
    }

    fn warm_stopped(&self, id: u64, refused: bool, why: &str) {
        let (_, t) = super::calendar::ny(self.host.now());
        let words = stopped_words(&t.format("%H:%M").to_string(), refused);
        eprintln!("askj: {words} ({why})");
        let mut c = self.chat.lock().expect("chat");
        if c.warm.as_ref().is_some_and(|w| w.id == id) {
            c.warm = None;
            c.warm_stopped = Some(words);
        }
    }

    pub(crate) fn warm_line(&self) -> Option<String> {
        let (view, id, prefix) = {
            let c = self.chat.lock().expect("chat");
            if let Some(s) = c.warm_stopped.clone() {
                return Some(s);
            }
            let w = c.warm.as_ref()?;
            (w.view.clone(), w.id, w.prefix.clone())
        };
        if self.still_of_use(&prefix).is_err() {
            let mut c = self.chat.lock().expect("chat");
            if c.warm.as_ref().is_some_and(|w| w.id == id)
                && let Some(t) = c.warm.take().and_then(|w| w.task)
            {
                t.abort();
            }
            return None;
        }
        line(&view, self.host.now())
    }

    pub(crate) fn warm_note_clear(&self) {
        self.chat.lock().expect("chat").warm_stopped = None;
    }

    fn until_words(&self, from_now: Duration, minute: Duration) -> (String, String) {
        let secs = from_now.as_secs_f64() / minute.as_secs_f64() * 60.0;
        let at = self.host.now() + chrono::Duration::seconds(secs as i64);
        (
            super::calendar::ny(at).1.format("%H:%M").to_string(),
            at.to_rfc3339(),
        )
    }

    pub(crate) fn start_warm(
        self: &Arc<Self>,
        gear: Gear,
        system: Value,
        tools: Value,
        seen: &TurnSeen,
    ) {
        self.stop_warm();
        let settings = ChatSettings::from_store(self.store());
        let (Some(last), true) = (seen.last_start, seen.cached) else {
            return;
        };
        if settings.keep_warm_minutes <= 0 || settings.lean_mode {
            return;
        }
        let (model, effort) = settings.gear(gear);
        if claude::provider_of(model) != claude::Provider::Anthropic {
            return;
        }
        let prefix = Arc::new(Prefix {
            gear,
            model: model.to_string(),
            effort: effort.to_string(),
            system,
            tools,
        });
        let minute = self.warm_minute();
        let answered = last.elapsed();
        let (at, lapse) = plan(
            answered,
            minute * settings.keep_warm_minutes as u32,
            minute * LIFE_MIN,
            minute * MARGIN_MIN,
        );
        let (until, until_utc) = self.until_words(lapse.saturating_sub(answered), minute);
        let view = WarmView {
            gear: gear.as_str().into(),
            model: prefix.model.clone(),
            until,
            until_utc,
            planned: at.len(),
            sent: 0,
            about_usd: at.len() as f64 * refresh_read(&prefix.model, seen.prompt_tokens),
            at_most_usd: at.len() as f64 * refresh_most(&prefix.model, seen.prompt_tokens),
            spent_usd: 0.0,
            status: if at.is_empty() { "done" } else { "on" }.into(),
        };
        let id = WARM_IDS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut c = self.chat.lock().expect("chat");
        let task = (!at.is_empty()).then(|| {
            let me = self.clone();
            let p = prefix.clone();
            tokio::spawn(async move { me.keep_warm(id, p, last, at, minute).await }).abort_handle()
        });
        c.warm = Some(Warm {
            view,
            id,
            prefix,
            task,
        });
    }

    async fn keep_warm(
        self: Arc<Self>,
        id: u64,
        prefix: Arc<Prefix>,
        last: Instant,
        at: Vec<Duration>,
        minute: Duration,
    ) {
        let life = minute * LIFE_MIN;
        let mut read_at = last;
        for offset in at {
            tokio::time::sleep_until((last + offset).into()).await;
            let start = Instant::now();
            match self.warm_once(&prefix).await {
                Ok(c) => {
                    read_at = start;
                    self.warm_update(id, |v| {
                        v.sent += 1;
                        v.spent_usd += c;
                    });
                }
                Err(Stop::Changed) => return self.warm_end(id),
                Err(Stop::Refused(why)) => return self.warm_stopped(id, true, &why),
                Err(Stop::NoAnswer(why)) => return self.warm_stopped(id, false, &why),
                Err(Stop::NotSent(why)) => {
                    let (until, until_utc) = self.until_words(
                        (read_at + life).saturating_duration_since(Instant::now()),
                        minute,
                    );
                    return self.warm_update(id, |v| {
                        v.status = format!("ended: {why}");
                        v.until = until;
                        v.until_utc = until_utc;
                    });
                }
            }
        }
        self.warm_update(id, |v| v.status = "done".into());
    }

    fn still_of_use(&self, p: &Prefix) -> Result<(), Stop> {
        let settings = ChatSettings::from_store(self.store());
        if settings.keep_warm_minutes <= 0 || settings.lean_mode {
            return Err(Stop::NotSent(
                "keep-warm is off (or Lean mode is on)".into(),
            ));
        }
        if self.chat_model().is_none() {
            return Err(Stop::NotSent("Claude is not set up (no key)".into()));
        }
        let (system, tools) = self.askj_prefix(&settings);
        let (m, e) = settings.gear(p.gear);
        if m != p.model || e != p.effort || system != p.system || tools != p.tools {
            return Err(Stop::Changed);
        }
        Ok(())
    }

    async fn warm_once(self: &Arc<Self>, p: &Prefix) -> Result<f64, Stop> {
        self.still_of_use(p)?;
        let Some(model) = self.chat_model() else {
            return Err(Stop::NotSent("Claude is not set up (no key)".into()));
        };
        let mut body = refresh_body(&p.model, &p.system, &p.tools);
        let betas = chat::request_extras(&p.model, &p.effort, &mut body);
        let bound = chat::request_bound(&p.model, &body);
        let held = match self.reserve(&p.model, &body) {
            Ok(h) => h,
            Err(NoRoom::Unread) => {
                return Err(Stop::NotSent("today's spending could not be read".into()));
            }
            Err(NoRoom::Over(_)) => {
                return Err(Stop::NotSent("today's limit has no room for it".into()));
            }
        };
        let me = self.clone();
        let asked = p.model.clone();
        let (res, c, recorded) = tokio::task::spawn_blocking(move || {
            let b: Vec<&str> = betas.to_vec();
            let res = model.warm(&body, &b);
            let mut bill = chat::Bill::of(&asked, &res, 0);
            if res.as_ref().is_err_and(|e| !api_answered(e)) {
                bill.usd = bill.usd.max(bound);
            }
            let recorded = bill.record(me.store(), &me.ny_day(), 0, "keepwarm");
            drop(held);
            if recorded.is_ok() {
                me.budget_warnings();
            }
            (res, bill.usd, recorded.is_ok())
        })
        .await
        .map_err(|_| Stop::NoAnswer("the refresh did not finish".into()))?;
        if !recorded {
            return Err(Stop::NotSent(
                "its cost could not be written to the store".into(),
            ));
        }
        res.map(|_| c).map_err(|e| {
            if api_answered(&e) {
                Stop::Refused(e.message)
            } else {
                Stop::NoAnswer(e.message)
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refresh_goes_only_when_the_hour_would_end_first() {
        let m = Duration::from_secs(60);
        let p =
            |answered: u32, keep: u32| plan(m * answered, m * keep, m * LIFE_MIN, m * MARGIN_MIN);
        assert_eq!(p(1, 30), (vec![], m * 60));
        assert_eq!(p(1, 0), (vec![], m * 60));
        assert_eq!(p(1, 59), (vec![], m * 60));
        assert_eq!(p(1, 90), (vec![m * 55], m * 115));
        let (at, lapse) = p(1, KEEP_MAX as u32);
        assert_eq!(at, vec![m * 55, m * 110, m * 165, m * 220]);
        assert_eq!(lapse, m * 280);
        assert!(lapse >= m * (1 + KEEP_MAX as u32));
    }

    #[test]
    fn a_failed_refresh_is_said_in_plain_words() {
        assert_eq!(
            stopped_words("14:05", true),
            "Keep-ready stopped at 14:05: the API did not take the refresh"
        );
        assert_eq!(
            stopped_words("14:05", false),
            "Keep-ready stopped at 14:05: no answer"
        );
        let e = |m: &str| claude::StreamError {
            message: m.into(),
            usage: claude::Usage::default(),
            model: String::new(),
        };
        assert!(api_answered(&e(
            "Claude API returned 400 (invalid_request_error)"
        )));
        assert!(!api_answered(&e(
            "Claude API connection failed: Network Error"
        )));
        assert!(!api_answered(&e("the refresh's answer did not read")));
    }

    #[test]
    fn the_refresh_is_the_prefix_and_asks_for_no_answer() {
        let system = json!([{"type": "text", "text": "rules", "cache_control": {"type": "ephemeral", "ttl": "1h"}}]);
        let tools = json!([{"name": "get_books"}]);
        let b = refresh_body("claude-opus-5-5", &system, &tools);
        assert_eq!(b["max_tokens"], 0);
        assert_eq!(b["system"], system);
        assert_eq!(b["tools"], tools);
        assert!(b.get("stream").is_none() && b.get("cache_control").is_none());
        assert!(
            (refresh_read("claude-opus-5-5", 75_775) - (75_775.0 * 0.2 + 64.0 * 4.0) / 1e6).abs()
                < 1e-12
        );
        assert!(
            (refresh_read("claude-fable-5-2", 75_775) - (75_775.0 * 0.2 + 64.0 * 8.0) / 1e6).abs()
                < 1e-12
        );
        assert!(
            (refresh_most("claude-opus-5-5", 75_775) - (75_775.0 * 8.0 + 64.0 * 4.0) / 1e6).abs()
                < 1e-12
        );
        assert!(
            (refresh_most("claude-fable-5-2", 75_775) - (75_775.0 * 16.0 + 64.0 * 8.0) / 1e6).abs()
                < 1e-12
        );
    }
}
