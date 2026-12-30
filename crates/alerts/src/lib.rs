//! The bot token sits in Telegram's URL path, so no error from the HTTP
//! client is ever formatted whole: errors say only the HTTP status or the
//! transport error kind.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use station_core::Env;
use station_core::secrets::Secret;
use store::Store;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Update {
    pub update_id: i64,
    pub chat_id: i64,
    pub text: String,
}

pub trait Messenger: Send + Sync {
    fn send(&self, text: &str) -> Result<(), String>;
    fn updates(&self, offset: i64) -> Result<Vec<Update>, String>;
    fn chat_id(&self) -> i64;
}

pub struct Telegram {
    token: Secret,
    chat_id: i64,
    agent: ureq::Agent,
    base: String,
}

pub fn telegram_missing(env: &Env) -> Vec<&'static str> {
    let mut missing = vec![];
    if !env.is_set("TELEGRAM_BOT_TOKEN") {
        missing.push("TELEGRAM_BOT_TOKEN");
    }
    match env.plain("TELEGRAM_CHAT_ID") {
        None => missing.push("TELEGRAM_CHAT_ID"),
        Some(c) if c.parse::<i64>().is_err() => missing.push("TELEGRAM_CHAT_ID (not a number)"),
        Some(_) => {}
    }
    missing
}

fn quiet(e: ureq::Error) -> String {
    match e {
        ureq::Error::Status(code, _) => format!("telegram answered HTTP {code}"),
        ureq::Error::Transport(t) => format!("telegram unreachable ({})", t.kind()),
    }
}

impl Telegram {
    pub fn from_env(env: &Env) -> Option<Self> {
        if !telegram_missing(env).is_empty() {
            return None;
        }
        Some(Self {
            token: env.secret("TELEGRAM_BOT_TOKEN")?,
            chat_id: env.plain("TELEGRAM_CHAT_ID")?.parse().ok()?,
            agent: ureq::AgentBuilder::new()
                .timeout(Duration::from_secs(40))
                .build(),
            base: "https://api.telegram.org".into(),
        })
    }

    fn url(&self, method: &str) -> String {
        format!("{}/bot{}/{method}", self.base, self.token.expose())
    }
}

impl Messenger for Telegram {
    fn send(&self, text: &str) -> Result<(), String> {
        self.agent
            .post(&self.url("sendMessage"))
            .send_json(serde_json::json!({ "chat_id": self.chat_id, "text": format!("JZ Terminal: {text}") }))
            .map(|_| ())
            .map_err(quiet)
    }

    fn updates(&self, offset: i64) -> Result<Vec<Update>, String> {
        let body: serde_json::Value = self
            .agent
            .post(&self.url("getUpdates"))
            .send_json(serde_json::json!({ "offset": offset, "timeout": 25, "allowed_updates": ["message"] }))
            .map_err(quiet)?
            .into_json()
            .map_err(|_| "telegram sent an unreadable answer".to_string())?;
        Ok(parse_updates(&body))
    }

    fn chat_id(&self) -> i64 {
        self.chat_id
    }
}

fn parse_updates(body: &serde_json::Value) -> Vec<Update> {
    body["result"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|u| {
                    Some(Update {
                        update_id: u["update_id"].as_i64()?,
                        chat_id: u["message"]["chat"]["id"].as_i64().unwrap_or(0),
                        text: u["message"]["text"].as_str().unwrap_or("").to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

#[derive(Default)]
pub struct FakeMessenger {
    pub sent: Mutex<Vec<String>>,
    pub inbox: Mutex<Vec<Update>>,
    pub chat: i64,
    pub offline: bool,
}

impl FakeMessenger {
    pub fn new(chat: i64) -> Self {
        Self {
            chat,
            ..Self::default()
        }
    }

    pub fn sent(&self) -> Vec<String> {
        self.sent.lock().map(|s| s.clone()).unwrap_or_default()
    }

    pub fn push_reply(&self, update_id: i64, chat_id: i64, text: &str) {
        if let Ok(mut i) = self.inbox.lock() {
            i.push(Update {
                update_id,
                chat_id,
                text: text.into(),
            });
        }
    }
}

impl Messenger for FakeMessenger {
    fn send(&self, text: &str) -> Result<(), String> {
        if self.offline {
            return Err("telegram is not set up".into());
        }
        self.sent
            .lock()
            .map_err(|_| "poisoned")?
            .push(text.to_string());
        Ok(())
    }

    fn updates(&self, offset: i64) -> Result<Vec<Update>, String> {
        Ok(self
            .inbox
            .lock()
            .map_err(|_| "poisoned")?
            .iter()
            .filter(|u| u.update_id >= offset)
            .cloned()
            .collect())
    }

    fn chat_id(&self) -> i64 {
        self.chat
    }
}

impl<T: Messenger + ?Sized> Messenger for Arc<T> {
    fn send(&self, text: &str) -> Result<(), String> {
        (**self).send(text)
    }
    fn updates(&self, offset: i64) -> Result<Vec<Update>, String> {
        (**self).updates(offset)
    }
    fn chat_id(&self) -> i64 {
        (**self).chat_id()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    Yes(String),
    No(String),
}

pub fn parse_reply(text: &str) -> Option<Reply> {
    let mut parts = text.split_whitespace();
    let word = parts.next()?.to_ascii_uppercase();
    let r = parts.next()?.to_string();
    if parts.next().is_some() {
        return None;
    }
    match word.as_str() {
        "YES" => Some(Reply::Yes(r)),
        "NO" => Some(Reply::No(r)),
        _ => None,
    }
}

pub const APPROVAL_REQUEST: &str = "approval_request";
pub const APPROVAL: &str = "approval";
const OFFSET: &str = "telegram_offset";

pub struct ApprovalReader<M: Messenger> {
    pub messenger: M,
    pub store: Arc<Store>,
}

impl<M: Messenger> ApprovalReader<M> {
    fn offset(&self) -> i64 {
        self.store
            .notes(OFFSET, None)
            .ok()
            .and_then(|n| n.last().and_then(|n| n.text.parse().ok()))
            .unwrap_or(0)
    }

    pub fn poll(&self) -> Result<Vec<Reply>, String> {
        let offset = self.offset();
        let updates = self.messenger.updates(offset)?;
        let mut saved = vec![];
        let mut next = offset;
        for u in updates {
            next = next.max(u.update_id + 1);
            if u.chat_id != self.messenger.chat_id() {
                continue;
            }
            let Some(reply) = parse_reply(&u.text) else {
                continue;
            };
            let (r, word) = match &reply {
                Reply::Yes(r) => (r, "YES"),
                Reply::No(r) => (r, "NO"),
            };
            let requests = self
                .store
                .notes(APPROVAL_REQUEST, Some(r))
                .map_err(|e| e.to_string())?;
            let Some(req) = requests.last() else {
                continue;
            };
            let answered = !self
                .store
                .notes(APPROVAL, Some(r))
                .map_err(|e| e.to_string())?
                .is_empty();
            if answered {
                continue;
            }
            self.store
                .insert_note(&req.strategy, req.mode, APPROVAL, r, word)
                .map_err(|e| e.to_string())?;
            saved.push(reply);
        }
        if next != offset {
            self.store
                .insert_note(
                    "system",
                    station_core::Mode::Paper,
                    OFFSET,
                    "",
                    &next.to_string(),
                )
                .map_err(|e| e.to_string())?;
        }
        Ok(saved)
    }
}

pub fn approval(store: &Store, order_ref: &str) -> Option<bool> {
    store
        .notes(APPROVAL, Some(order_ref))
        .ok()?
        .first()
        .map(|n| n.text == "YES")
}

#[cfg(test)]
mod tests {
    use super::*;
    use station_core::Mode;

    #[test]
    fn replies_parse() {
        assert_eq!(
            parse_reply("yes bot1-20261127-QQQM-BUY"),
            Some(Reply::Yes("bot1-20261127-QQQM-BUY".into()))
        );
        assert_eq!(parse_reply("NO r"), Some(Reply::No("r".into())));
        assert_eq!(parse_reply("YES"), None);
        assert_eq!(parse_reply("YES a b"), None);
        assert_eq!(parse_reply("maybe r"), None);
    }

    #[test]
    fn only_my_chat_and_only_asked_refs_count() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        store
            .insert_note("claude", Mode::Paper, APPROVAL_REQUEST, "r1", "asked")
            .unwrap();
        let m = Arc::new(FakeMessenger::new(42));
        m.push_reply(1, 99, "YES r1");
        m.push_reply(2, 42, "YES r2");
        m.push_reply(3, 42, "hello");
        let reader = ApprovalReader {
            messenger: m.clone(),
            store: store.clone(),
        };
        assert!(reader.poll().unwrap().is_empty());
        assert_eq!(approval(&store, "r1"), None);
        m.push_reply(4, 42, "YES r1");
        m.push_reply(5, 42, "NO r1");
        assert_eq!(reader.poll().unwrap(), vec![Reply::Yes("r1".into())]);
        assert_eq!(approval(&store, "r1"), Some(true));
        assert!(reader.poll().unwrap().is_empty());
        assert_eq!(store.notes(APPROVAL, Some("r1")).unwrap().len(), 1);
    }

    #[test]
    fn missing_settings_are_named_not_shown() {
        let env = Env::from_text("TELEGRAM_CHAT_ID=abc\n");
        assert_eq!(
            telegram_missing(&env),
            vec!["TELEGRAM_BOT_TOKEN", "TELEGRAM_CHAT_ID (not a number)"]
        );
        assert!(Telegram::from_env(&env).is_none());
        let ok = Env::from_text("TELEGRAM_BOT_TOKEN=x\nTELEGRAM_CHAT_ID=5\n");
        assert!(telegram_missing(&ok).is_empty());
        assert_eq!(Telegram::from_env(&ok).unwrap().chat_id(), 5);
    }

    #[test]
    fn transport_errors_never_carry_the_url() {
        let env = Env::from_text("TELEGRAM_BOT_TOKEN=SECRETTOKEN\nTELEGRAM_CHAT_ID=5\n");
        let mut t = Telegram::from_env(&env).unwrap();
        t.base = "http://127.0.0.1:1".into();
        let e = t.send("x").unwrap_err();
        assert!(
            !e.contains("SECRETTOKEN") && !e.contains("127.0.0.1"),
            "{e}"
        );
        let e = t.updates(0).unwrap_err();
        assert!(!e.contains("SECRETTOKEN"), "{e}");
    }

    #[test]
    fn updates_parse() {
        let body = serde_json::json!({"ok": true, "result": [
            {"update_id": 7, "message": {"chat": {"id": 42}, "text": "YES r"}},
            {"update_id": 8, "edited_message": {}}
        ]});
        let u = parse_updates(&body);
        assert_eq!(u.len(), 2);
        assert_eq!(
            (u[0].update_id, u[0].chat_id, u[0].text.as_str()),
            (7, 42, "YES r")
        );
    }
}
