#[cfg(any(test, feature = "fake"))]
pub mod fake;

#[cfg(all(feature = "fake", not(debug_assertions)))]
compile_error!("the fake feature is for tests: a release build talks only to the constant address");

use std::io::Read as _;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

pub const PORT: u16 = 8781;
pub const URL: &str = "http://127.0.0.1:8781/mcp";
pub const PROTOCOL: &str = "2025-06-18";
pub const PROTOCOLS: &[&str] = &["2025-06-18", "2025-11-25", "2025-03-26"];
pub const TIMEOUT: Duration = Duration::from_secs(30);
pub const ANSWER_MAX: usize = 2 * 1024 * 1024;
const PAGES_MAX: usize = 5;
pub const KEY_HEADER: &str = "X-Schwab-Gate";

#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    Down(String),
    Protocol(String),
    Server(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Down(w) | Error::Protocol(w) | Error::Server(w) => f.write_str(w),
        }
    }
}

pub struct Reply {
    pub status: u16,
    pub session: Option<String>,
    pub content_type: String,
    pub body: String,
}

pub trait Wire: Send + Sync {
    fn post(&self, body: &str, headers: &[(&'static str, String)]) -> Result<Reply, Error>;
    fn delete(&self, headers: &[(&'static str, String)]);
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tool {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
    pub read_only: Option<bool>,
    pub destructive: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ServerInfo {
    pub name: String,
    pub version: String,
    pub protocol: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    pub is_error: bool,
    pub text: String,
    pub structured: Option<Value>,
}

#[derive(Clone)]
pub struct Client {
    wire: Arc<dyn Wire>,
    key: Option<Arc<String>>,
    needs_key: bool,
}

impl Default for Client {
    fn default() -> Self {
        Self::new()
    }
}

impl Client {
    pub fn new() -> Self {
        Self {
            wire: Arc::new(Net {
                url: URL.to_string(),
                gate: true,
            }),
            key: None,
            needs_key: true,
        }
    }

    #[cfg(any(test, feature = "fake"))]
    pub fn with(wire: Arc<dyn Wire>) -> Self {
        Self {
            wire,
            key: None,
            needs_key: false,
        }
    }

    #[cfg(any(test, feature = "fake"))]
    pub fn at_port(port: u16) -> Self {
        Self {
            wire: Arc::new(Net {
                url: format!("http://127.0.0.1:{port}/mcp"),
                gate: false,
            }),
            key: None,
            needs_key: false,
        }
    }

    pub fn keyed(mut self, key: Option<String>) -> Self {
        self.key = key.filter(|k| !k.is_empty()).map(Arc::new);
        self
    }

    pub fn open(&self) -> Result<Session, Error> {
        if self.needs_key && self.key.is_none() {
            return Err(Error::Down(
                "the helper's gate key is not made yet (the terminal makes it at the next save or sign-in on Setup)".into(),
            ));
        }
        let mut s = Session {
            wire: self.wire.clone(),
            id: None,
            protocol: String::new(),
            server: ServerInfo::default(),
            next: 1,
            key: self.key.clone(),
        };
        let r = s.request(
            "initialize",
            json!({
                "protocolVersion": PROTOCOL,
                "capabilities": {},
                "clientInfo": {"name": "jz-terminal", "version": env!("CARGO_PKG_VERSION")},
            }),
        )?;
        let protocol = r["protocolVersion"].as_str().unwrap_or("").to_string();
        if !PROTOCOLS.contains(&protocol.as_str()) {
            s.end();
            return Err(Error::Protocol(format!(
                "the helper speaks MCP version {:?}, which this terminal does not",
                protocol.chars().take(20).collect::<String>()
            )));
        }
        s.protocol = protocol.clone();
        s.server = ServerInfo {
            name: short(r["serverInfo"]["name"].as_str().unwrap_or("")),
            version: short(r["serverInfo"]["version"].as_str().unwrap_or("")),
            protocol,
        };
        s.notify("notifications/initialized")?;
        Ok(s)
    }
}

fn short(s: &str) -> String {
    s.chars().take(60).collect()
}

pub struct Session {
    wire: Arc<dyn Wire>,
    id: Option<String>,
    protocol: String,
    server: ServerInfo,
    next: u64,
    key: Option<Arc<String>>,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.end();
    }
}

impl Session {
    pub fn server(&self) -> &ServerInfo {
        &self.server
    }

    fn headers(&self) -> Vec<(&'static str, String)> {
        let mut h = Vec::new();
        if let Some(k) = &self.key {
            h.push((KEY_HEADER, k.to_string()));
        }
        if !self.protocol.is_empty() {
            h.push(("MCP-Protocol-Version", self.protocol.clone()));
        }
        if let Some(id) = &self.id {
            h.push(("Mcp-Session-Id", id.clone()));
        }
        h
    }

    fn end(&mut self) {
        if self.id.is_some() {
            self.wire.delete(&self.headers());
            self.id = None;
        }
    }

    fn notify(&mut self, method: &str) -> Result<(), Error> {
        let body = json!({"jsonrpc": "2.0", "method": method}).to_string();
        let r = self.wire.post(&body, &self.headers())?;
        match r.status {
            200..=299 => Ok(()),
            s => Err(Error::Protocol(format!(
                "the helper answered {s} to {method}"
            ))),
        }
    }

    fn request(&mut self, method: &str, params: Value) -> Result<Value, Error> {
        let id = self.next;
        self.next += 1;
        let body =
            json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}).to_string();
        let r = self.wire.post(&body, &self.headers())?;
        if self.id.is_none()
            && let Some(sid) = r.session.as_ref().filter(|s| session_id_ok(s))
        {
            self.id = Some(sid.clone());
        }
        match r.status {
            200 => {}
            404 if self.id.is_some() => {
                return Err(Error::Protocol("the helper's session ended".into()));
            }
            s => {
                return Err(Error::Protocol(format!(
                    "the helper answered HTTP {s} to {method}"
                )));
            }
        }
        let msg = find_reply(&r.content_type, &r.body, id)?;
        if let Some(e) = msg.get("error") {
            let words = e["message"].as_str().unwrap_or("an error with no words");
            return Err(Error::Server(words.chars().take(600).collect()));
        }
        msg.get("result").cloned().ok_or_else(|| {
            Error::Protocol(format!("the helper's answer to {method} had no result"))
        })
    }

    pub fn list_tools(&mut self) -> Result<Vec<Tool>, Error> {
        let mut out = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..PAGES_MAX {
            let params = match &cursor {
                Some(c) => json!({"cursor": c}),
                None => json!({}),
            };
            let r = self.request("tools/list", params)?;
            let Some(list) = r["tools"].as_array() else {
                return Err(Error::Protocol(
                    "the helper's tool list was not a list".into(),
                ));
            };
            for t in list {
                let Some(name) = t["name"].as_str() else {
                    return Err(Error::Protocol(
                        "a tool in the helper's list has no name".into(),
                    ));
                };
                out.push(Tool {
                    name: name.to_string(),
                    description: t["description"].as_str().unwrap_or("").to_string(),
                    input_schema: t
                        .get("inputSchema")
                        .cloned()
                        .unwrap_or_else(|| json!({"type": "object"})),
                    read_only: t["annotations"]["readOnlyHint"].as_bool(),
                    destructive: t["annotations"]["destructiveHint"].as_bool(),
                });
            }
            match r["nextCursor"].as_str() {
                Some(c) if !c.is_empty() => cursor = Some(c.to_string()),
                _ => return Ok(out),
            }
        }
        Err(Error::Protocol(
            "the helper's tool list ran past five pages".into(),
        ))
    }

    pub fn call(&mut self, name: &str, arguments: &Value) -> Result<Answer, Error> {
        let r = self.request("tools/call", json!({"name": name, "arguments": arguments}))?;
        let text = r["content"]
            .as_array()
            .map(|c| {
                c.iter()
                    .filter(|b| b["type"] == "text")
                    .filter_map(|b| b["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default();
        Ok(Answer {
            is_error: r["isError"].as_bool().unwrap_or(false),
            text,
            structured: r.get("structuredContent").cloned().filter(|v| !v.is_null()),
        })
    }
}

fn session_id_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 200 && s.bytes().all(|b| (0x21..=0x7e).contains(&b))
}

pub fn find_reply(content_type: &str, body: &str, id: u64) -> Result<Value, Error> {
    let is_ours = |v: &Value| {
        v["id"].as_u64() == Some(id) && (v.get("result").is_some() || v.get("error").is_some())
    };
    if content_type
        .to_ascii_lowercase()
        .starts_with("text/event-stream")
    {
        let mut data = String::new();
        let take = |data: &mut String| -> Option<Value> {
            let v = serde_json::from_str::<Value>(data).ok();
            data.clear();
            v.filter(is_ours)
        };
        for line in body.lines() {
            let line = line.strip_suffix('\r').unwrap_or(line);
            if line.is_empty() {
                if let Some(v) = take(&mut data) {
                    return Ok(v);
                }
            } else if let Some(d) = line.strip_prefix("data:") {
                if !data.is_empty() {
                    data.push('\n');
                }
                data.push_str(d.strip_prefix(' ').unwrap_or(d));
            }
        }
        if let Some(v) = take(&mut data) {
            return Ok(v);
        }
        return Err(Error::Protocol(
            "the helper's event stream held no answer".into(),
        ));
    }
    match serde_json::from_str::<Value>(body) {
        Ok(v) if is_ours(&v) => Ok(v),
        Ok(Value::Array(a)) => a.into_iter().find(is_ours).ok_or_else(|| {
            Error::Protocol("the helper's answer held no reply to this request".into())
        }),
        _ => Err(Error::Protocol(
            "the helper's answer was not JSON-RPC".into(),
        )),
    }
}

pub fn may_reach(test_build: bool, exe: Option<&str>) -> bool {
    !test_build && exe == Some("station")
}

fn this_build_may_reach() -> bool {
    static NAME: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    let name = NAME.get_or_init(|| {
        std::env::current_exe()
            .ok()?
            .file_stem()?
            .to_str()
            .map(str::to_string)
    });
    may_reach(cfg!(any(test, debug_assertions)), name.as_deref())
}

struct Net {
    url: String,
    gate: bool,
}

impl Net {
    fn agent() -> ureq::Agent {
        ureq::AgentBuilder::new()
            .timeout(TIMEOUT)
            .redirects(0)
            .build()
    }
}

impl Wire for Net {
    fn post(&self, body: &str, headers: &[(&'static str, String)]) -> Result<Reply, Error> {
        if self.gate && !this_build_may_reach() {
            return Err(Error::Down(
                "this build does not connect to the helper".into(),
            ));
        }
        let mut r = Self::agent()
            .post(&self.url)
            .set("Content-Type", "application/json")
            .set("Accept", "application/json, text/event-stream");
        for (k, v) in headers {
            r = r.set(k, v);
        }
        let resp = match r.send_string(body) {
            Ok(resp) => resp,
            Err(ureq::Error::Status(_, resp)) => resp,
            Err(ureq::Error::Transport(t)) => {
                return Err(Error::Down(
                    match t.kind() {
                        ureq::ErrorKind::ConnectionFailed => {
                            "nothing answers at the helper's address"
                        }
                        ureq::ErrorKind::Io => "the connection to the helper broke or timed out",
                        _ => "the request to the helper failed",
                    }
                    .into(),
                ));
            }
        };
        let status = resp.status();
        let session = resp.header("mcp-session-id").map(str::to_string);
        let content_type = resp.header("content-type").unwrap_or("").to_string();
        let mut buf = Vec::new();
        resp.into_reader()
            .take(ANSWER_MAX as u64 + 1)
            .read_to_end(&mut buf)
            .map_err(|_| Error::Down("the helper's answer broke off or timed out".into()))?;
        if buf.len() > ANSWER_MAX {
            return Err(Error::Protocol(format!(
                "the helper's answer was over {} MB; nothing of it was used",
                ANSWER_MAX / (1024 * 1024)
            )));
        }
        let body = String::from_utf8(buf)
            .map_err(|_| Error::Protocol("the helper's answer was not text".into()))?;
        Ok(Reply {
            status,
            session,
            content_type,
            body,
        })
    }

    fn delete(&self, headers: &[(&'static str, String)]) {
        if self.gate && !this_build_may_reach() {
            return;
        }
        let mut r = ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(5))
            .redirects(0)
            .build()
            .delete(&self.url);
        for (k, v) in headers {
            r = r.set(k, v);
        }
        let _ = r.call();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fake::{Helper, tool};

    fn helper() -> Helper {
        Helper::start(vec![
            tool("get_quotes", true),
            tool("preview_equity_order", true),
        ])
    }

    #[test]
    fn the_address_is_the_helper_s_on_this_machine_only() {
        assert_eq!(URL, format!("http://127.0.0.1:{PORT}/mcp"));
        let c = Client::new();
        assert!(
            matches!(c.open().err(), Some(Error::Down(ref w)) if w.contains("gate key")),
            "no key"
        );
        let c = Client::new().keyed(Some("k".repeat(64)));
        assert_eq!(
            c.open().err(),
            Some(Error::Down(
                "this build does not connect to the helper".into()
            ))
        );
        assert!(may_reach(false, Some("station")));
        assert!(!may_reach(true, Some("station")));
        assert!(!may_reach(false, Some("web-1234")));
    }

    #[test]
    fn a_session_lists_and_calls_and_ends() {
        let h = helper();
        let c = Client::at_port(h.port());
        {
            let mut s = c.open().unwrap();
            assert_eq!(s.server().name, "stand-in");
            assert_eq!(s.server().protocol, PROTOCOL);
            let tools = s.list_tools().unwrap();
            let names: Vec<&str> = tools.iter().map(|t| t.name.as_str()).collect();
            assert_eq!(names, ["get_quotes", "preview_equity_order"]);
            assert_eq!(tools[0].read_only, Some(true));
            let a = s.call("get_quotes", &json!({"symbols": "SPY"})).unwrap();
            assert!(!a.is_error);
            assert!(a.text.contains("SPY"), "{}", a.text);
        }
        let seen = h.seen();
        assert_eq!(
            seen,
            [
                "initialize",
                "notifications/initialized",
                "tools/list",
                "tools/call get_quotes",
                "DELETE"
            ]
        );
        assert!(h.every_request_after_initialize_had_the_session());
    }

    #[test]
    fn every_request_carries_the_gate_s_key() {
        let h = helper();
        let key = "a1".repeat(32);
        let c = Client::at_port(h.port()).keyed(Some(key.clone()));
        {
            let mut s = c.open().unwrap();
            s.list_tools().unwrap();
            s.call("get_quotes", &json!({})).unwrap();
        }
        let keys = h.keys();
        assert_eq!(keys.len(), 5, "{keys:?}");
        assert!(keys.iter().all(|k| k.as_deref() == Some(key.as_str())));
    }

    #[test]
    fn an_event_stream_or_plain_json_answer_is_read() {
        let sse = "event: message\r\ndata: {\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\"}\r\n\r\nevent: message\r\ndata: {\"jsonrpc\":\"2.0\",\"id\":3,\r\ndata: \"result\":{\"ok\":1}}\r\n\r\n";
        assert_eq!(
            find_reply("text/event-stream", sse, 3).unwrap()["result"]["ok"],
            1
        );
        assert!(find_reply("text/event-stream", sse, 4).is_err());
        let js = r#"{"jsonrpc":"2.0","id":5,"result":{}}"#;
        assert!(find_reply("application/json", js, 5).is_ok());
        assert!(find_reply("application/json", js, 6).is_err());
        assert!(find_reply("application/json", "<html>", 6).is_err());
    }

    #[test]
    fn an_answer_over_the_size_limit_is_refused_whole() {
        let h = helper();
        h.answer_with_bytes(ANSWER_MAX + 10);
        let c = Client::at_port(h.port());
        let mut s = c.open().unwrap();
        let e = s.call("get_quotes", &json!({})).unwrap_err();
        assert!(
            matches!(e, Error::Protocol(ref w) if w.contains("over 2 MB")),
            "{e:?}"
        );
    }

    #[test]
    fn a_server_error_and_a_tool_error_are_told_apart() {
        let h = helper();
        let c = Client::at_port(h.port());
        let mut s = c.open().unwrap();
        let e = s.call("no_such_tool", &json!({})).unwrap_err();
        assert!(matches!(e, Error::Server(_)), "{e:?}");
        h.fail_tools_with("Schwab API request failed; status=401");
        let a = s.call("get_quotes", &json!({})).unwrap();
        assert!(a.is_error);
        assert!(a.text.contains("401"));
    }

    #[test]
    fn nothing_answering_is_down_and_nothing_is_tried_again() {
        let h = helper();
        let port = h.port();
        drop(h);
        let c = Client::at_port(port);
        assert!(matches!(c.open().err(), Some(Error::Down(_))));
    }

    #[test]
    fn a_slow_helper_is_given_up_at_the_time_limit() {
        let h = helper();
        h.hold_answers(Duration::from_millis(1500));
        let wire = fake::ShortNet::new(h.port(), Duration::from_millis(300));
        let c = Client::with(Arc::new(wire));
        let t0 = std::time::Instant::now();
        assert!(matches!(c.open().err(), Some(Error::Down(_))));
        assert!(t0.elapsed() < Duration::from_millis(1400));
    }

    #[test]
    fn an_unknown_protocol_version_is_refused_and_the_session_ended() {
        let h = helper();
        h.speak("1999-01-01");
        let c = Client::at_port(h.port());
        let e = c.open().err().unwrap();
        assert!(
            matches!(e, Error::Protocol(ref w) if w.contains("1999")),
            "{e:?}"
        );
        assert_eq!(h.seen(), ["initialize", "DELETE"]);
    }
}
