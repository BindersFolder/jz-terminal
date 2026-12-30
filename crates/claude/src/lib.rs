use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use station_core::secrets::{Env, Secret};

pub mod providers;
pub use providers::{MultiClient, Provider, ProviderStatus, provider_of};

pub const URL: &str = "https://api.anthropic.com/v1/messages";
pub const API_VERSION: &str = "2026-10-21";

fn api_error_words(code: u16, err: &Value) -> String {
    let kind = err["error"]["type"].as_str().unwrap_or("unknown");
    let raw = err["error"]["message"].as_str().unwrap_or("");
    let clean: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.is_empty() {
        format!("Claude API returned {code} ({kind})")
    } else {
        let short: String = clean.chars().take(200).collect();
        format!("Claude API returned {code} ({kind}): {short}")
    }
}

pub struct Client {
    key: Secret,
    pub model: String,
    agent: ureq::Agent,
}

#[derive(Debug, Clone)]
pub struct Reply {
    pub text: String,
    pub stop_reason: String,
    pub model: String,
    pub id: String,
    pub usage: Value,
}

impl Client {
    pub fn with_key_and_model(key: Secret, model: String) -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout(std::time::Duration::from_secs(600))
            .build();
        Self { key, model, agent }
    }

    pub fn from_env(env: &Env) -> Option<Self> {
        let key = env.secret("ANTHROPIC_API_KEY")?;
        let model = env.plain("CLAUDE_MODEL")?;
        Some(Self::with_key_and_model(key, model))
    }

    pub fn json_call(
        &self,
        system: &str,
        user: &str,
        schema: &Value,
        max_tokens: u32,
    ) -> Result<Reply> {
        let body = json!({
            "model": self.model,
            "max_tokens": max_tokens,
            "system": system,
            "messages": [{"role": "user", "content": user}],
            "output_config": {"format": {"type": "json_schema", "schema": schema}},
        });
        let mut wait = 5;
        for attempt in 0..5 {
            let r = self
                .agent
                .post(URL)
                .set("content-type", "application/json")
                .set("x-api-key", self.key.expose())
                .set("anthropic-version", API_VERSION)
                .send_json(body.clone());
            match r {
                Ok(resp) => {
                    let v: Value = resp.into_json().context("reading the reply")?;
                    return Ok(parse(&v));
                }
                Err(ureq::Error::Status(code, resp)) => {
                    let err: Value = resp.into_json().unwrap_or(Value::Null);
                    let retry = code == 429 || code >= 500;
                    if !retry || attempt == 4 {
                        bail!("{}", api_error_words(code, &err));
                    }
                }
                Err(ureq::Error::Transport(t)) => {
                    if attempt == 4 {
                        bail!("Claude API connection failed: {}", t.kind());
                    }
                }
            }
            std::thread::sleep(std::time::Duration::from_secs(wait));
            wait *= 2;
        }
        bail!("Claude API: no reply")
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Usage {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub cache_write_5m: u64,
    pub cache_write_1h: u64,
    pub web_searches: u64,
}

#[derive(Debug, Clone, Default)]
pub struct Streamed {
    pub content: Vec<Value>,
    pub stop_reason: String,
    /// As the API names it, which can carry a date or lack this program's `groq:` kind of prefix.
    pub model: String,
    /// The model the answered request asked for, in this program's own name; empty when only one
    /// could have been asked.
    pub sent_to: String,
    pub usage: Usage,
}

fn add_usage(u: &mut Usage, v: &Value) {
    let n = |k: &str| v[k].as_u64();
    if let Some(x) = n("input_tokens") {
        u.input = x;
    }
    if let Some(x) = n("output_tokens") {
        u.output = x;
    }
    if let Some(x) = n("cache_read_input_tokens") {
        u.cache_read = x;
    }
    if let Some(x) = n("cache_creation_input_tokens") {
        u.cache_write = x;
    }
    if let Some(x) = v["cache_creation"]["ephemeral_5m_input_tokens"].as_u64() {
        u.cache_write_5m = x;
    }
    if let Some(x) = v["cache_creation"]["ephemeral_1h_input_tokens"].as_u64() {
        u.cache_write_1h = x;
    }
    if let Some(x) = v["server_tool_use"]["web_search_requests"].as_u64() {
        u.web_searches = x;
    }
}

/// An answer read until `stop` says so: the next read then fails, and dropping the reader hangs up.
pub(crate) struct Until<'a, R> {
    pub(crate) inner: R,
    pub(crate) stop: &'a dyn Fn() -> bool,
}

impl<R: std::io::Read> std::io::Read for Until<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if (self.stop)() {
            return Err(std::io::Error::other("stopped"));
        }
        self.inner.read(buf)
    }
}

pub fn read_stream(
    r: impl std::io::BufRead,
    on_text: &mut dyn FnMut(&str),
) -> std::result::Result<Streamed, StreamError> {
    let mut out = Streamed::default();
    let mut partial: Vec<String> = vec![];
    let mut done = false;
    for line in r.lines() {
        let line =
            line.map_err(|e| StreamError::new(format!("the stream broke: {}", e.kind()), &out))?;
        let Some(data) = line.strip_prefix("data:") else {
            continue;
        };
        let v: Value = match serde_json::from_str(data.trim()) {
            Ok(v) => v,
            Err(_) => continue,
        };
        match v["type"].as_str().unwrap_or("") {
            "message_start" => {
                out.model = v["message"]["model"].as_str().unwrap_or("").to_string();
                add_usage(&mut out.usage, &v["message"]["usage"]);
            }
            "content_block_start" => {
                let i = v["index"].as_u64().unwrap_or(0) as usize;
                while out.content.len() <= i {
                    out.content.push(Value::Null);
                    partial.push(String::new());
                }
                out.content[i] = v["content_block"].clone();
            }
            "content_block_delta" => {
                let i = v["index"].as_u64().unwrap_or(0) as usize;
                let Some(b) = out.content.get_mut(i) else {
                    continue;
                };
                let d = &v["delta"];
                match d["type"].as_str().unwrap_or("") {
                    "text_delta" => {
                        let t = d["text"].as_str().unwrap_or("");
                        let cur = b["text"].as_str().unwrap_or("").to_string();
                        b["text"] = Value::String(cur + t);
                        on_text(t);
                    }
                    "thinking_delta" => {
                        let t = d["thinking"].as_str().unwrap_or("");
                        let cur = b["thinking"].as_str().unwrap_or("").to_string();
                        b["thinking"] = Value::String(cur + t);
                    }
                    "signature_delta" => {
                        b["signature"] = d["signature"].clone();
                    }
                    "citations_delta" => {
                        if !b["citations"].is_array() {
                            b["citations"] = json!([]);
                        }
                        if let Some(a) = b["citations"].as_array_mut() {
                            a.push(d["citation"].clone());
                        }
                    }
                    "input_json_delta" => {
                        partial[i].push_str(d["partial_json"].as_str().unwrap_or(""));
                    }
                    _ => {}
                }
            }
            "content_block_stop" => {
                let i = v["index"].as_u64().unwrap_or(0) as usize;
                if let Some(b) = out.content.get_mut(i)
                    && (b["type"] == "tool_use" || b["type"] == "server_tool_use")
                {
                    let raw = partial[i].trim();
                    b["input"] = if raw.is_empty() {
                        json!({})
                    } else {
                        serde_json::from_str(raw).unwrap_or_else(|_| json!({"__invalid_json": raw}))
                    };
                }
            }
            "message_delta" => {
                if let Some(s) = v["delta"]["stop_reason"].as_str() {
                    out.stop_reason = s.to_string();
                }
                add_usage(&mut out.usage, &v["usage"]);
            }
            "message_stop" => done = true,
            "error" => {
                let kind = v["error"]["type"].as_str().unwrap_or("unknown");
                return Err(StreamError::new(
                    format!("Claude API error during the reply ({kind})"),
                    &out,
                ));
            }
            _ => {}
        }
    }
    if !done {
        return Err(StreamError::new(
            "the reply stopped before its end".into(),
            &out,
        ));
    }
    out.content.retain(|b| !b.is_null());
    Ok(out)
}

#[derive(Debug)]
pub struct StreamError {
    pub message: String,
    pub usage: Usage,
    pub model: String,
}

impl StreamError {
    /// Whether the answer had begun: the AI took the request, and it is paid for.
    pub fn began(&self) -> bool {
        self.message.starts_with("the stream broke")
    }

    /// A call that had no answer: nothing was used.
    pub(crate) fn unanswered(message: impl Into<String>, model: &str) -> Self {
        Self {
            message: message.into(),
            usage: Usage::default(),
            model: model.to_string(),
        }
    }

    pub(crate) fn new(message: String, so_far: &Streamed) -> Self {
        Self {
            message,
            usage: so_far.usage,
            model: so_far.model.clone(),
        }
    }
}

impl std::fmt::Display for StreamError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl Client {
    pub fn model(&self) -> &str {
        &self.model
    }

    pub fn stream_call(
        &self,
        body: &Value,
        betas: &[&str],
        on_text: &mut dyn FnMut(&str),
    ) -> std::result::Result<Streamed, StreamError> {
        self.stream_call_until(body, betas, &|| false, on_text)
    }

    /// As `stream_call`, given up as soon as `stop` says so.
    pub fn stream_call_until(
        &self,
        body: &Value,
        betas: &[&str],
        stop: &dyn Fn() -> bool,
        on_text: &mut dyn FnMut(&str),
    ) -> std::result::Result<Streamed, StreamError> {
        let mut body = body.clone();
        body["stream"] = Value::Bool(true);
        let fail = |m: String| StreamError::unanswered(m, "");
        let mut wait = 2;
        for attempt in 0..4 {
            if stop() {
                return Err(fail("stopped".into()));
            }
            let mut req = self
                .agent
                .post(URL)
                .set("content-type", "application/json")
                .set("x-api-key", self.key.expose())
                .set("anthropic-version", API_VERSION);
            if !betas.is_empty() {
                req = req.set("anthropic-beta", &betas.join(","));
            }
            match req.send_json(body.clone()) {
                Ok(resp) => {
                    let inner = resp.into_reader();
                    let r = std::io::BufReader::new(Until { inner, stop });
                    return read_stream(r, on_text);
                }
                Err(ureq::Error::Status(code, resp)) => {
                    let err: Value = resp.into_json().unwrap_or(Value::Null);
                    if !(code == 429 || code >= 500) || attempt == 3 {
                        return Err(fail(api_error_words(code, &err)));
                    }
                }
                Err(ureq::Error::Transport(t)) => {
                    if attempt == 3 {
                        return Err(fail(format!("Claude API connection failed: {}", t.kind())));
                    }
                }
            }
            std::thread::sleep(std::time::Duration::from_secs(wait));
            wait *= 2;
        }
        Err(fail("Claude API: no reply".into()))
    }

    pub fn warm_call(
        &self,
        body: &Value,
        betas: &[&str],
    ) -> std::result::Result<Streamed, StreamError> {
        let mut body = body.clone();
        if let Some(o) = body.as_object_mut() {
            o.remove("stream");
        }
        let fail = |m: String| StreamError::unanswered(m, "");
        let mut req = self
            .agent
            .post(URL)
            .set("content-type", "application/json")
            .set("x-api-key", self.key.expose())
            .set("anthropic-version", API_VERSION);
        if !betas.is_empty() {
            req = req.set("anthropic-beta", &betas.join(","));
        }
        match req.send_json(body) {
            Ok(resp) => {
                let v: Value = resp
                    .into_json()
                    .map_err(|_| fail("the refresh's answer did not read".into()))?;
                Ok(parse_whole(&v))
            }
            Err(ureq::Error::Status(code, resp)) => {
                let err: Value = resp.into_json().unwrap_or(Value::Null);
                Err(fail(api_error_words(code, &err)))
            }
            Err(ureq::Error::Transport(t)) => {
                Err(fail(format!("Claude API connection failed: {}", t.kind())))
            }
        }
    }
}

pub fn parse_whole(v: &Value) -> Streamed {
    let mut out = Streamed {
        content: v["content"].as_array().cloned().unwrap_or_default(),
        stop_reason: v["stop_reason"].as_str().unwrap_or("").into(),
        model: v["model"].as_str().unwrap_or("").into(),
        ..Default::default()
    };
    add_usage(&mut out.usage, &v["usage"]);
    out
}

fn parse(v: &Value) -> Reply {
    let text = v["content"]
        .as_array()
        .map(|blocks| {
            blocks
                .iter()
                .filter(|b| b["type"] == "text")
                .filter_map(|b| b["text"].as_str())
                .collect::<Vec<_>>()
                .join("")
        })
        .unwrap_or_default();
    Reply {
        text,
        stop_reason: v["stop_reason"].as_str().unwrap_or("").into(),
        model: v["model"].as_str().unwrap_or("").into(),
        id: v["id"].as_str().unwrap_or("").into(),
        usage: v["usage"].clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stream_rebuilds_text_thinking_and_tool_input_exactly() {
        let sse = r#"event: message_start
data: {"type":"message_start","message":{"id":"msg_1","model":"claude-x","usage":{"input_tokens":120,"cache_read_input_tokens":40}}}

event: content_block_start
data: {"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}

data: {"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"sig=="}}

data: {"type":"content_block_stop","index":0}

data: {"type":"content_block_start","index":1,"content_block":{"type":"text","text":""}}

data: {"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"Let me "}}

data: {"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"look."}}

data: {"type":"content_block_stop","index":1}

data: {"type":"content_block_start","index":2,"content_block":{"type":"tool_use","id":"toolu_1","name":"get_books","input":{}}}

data: {"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":"{\"book\": "}}

data: {"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":"\"me\"}"}}

data: {"type":"content_block_stop","index":2}

data: {"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":33}}

data: {"type":"message_stop"}
"#;
        let mut seen = String::new();
        let r = read_stream(sse.as_bytes(), &mut |t| seen.push_str(t)).unwrap();
        assert_eq!(seen, "Let me look.");
        assert_eq!(r.stop_reason, "tool_use");
        assert_eq!(
            r.usage,
            Usage {
                input: 120,
                output: 33,
                cache_read: 40,
                ..Default::default()
            }
        );
        assert_eq!(
            r.content[0],
            json!({"type": "thinking", "thinking": "", "signature": "sig=="})
        );
        assert_eq!(
            r.content[1],
            json!({"type": "text", "text": "Let me look."})
        );
        assert_eq!(r.content[2]["input"], json!({"book": "me"}));
        let cited = r#"data: {"type":"message_start","message":{"model":"m","usage":{"input_tokens":1}}}

data: {"type":"content_block_start","index":0,"content_block":{"type":"text","text":"","citations":[]}}

data: {"type":"content_block_delta","index":0,"delta":{"type":"citations_delta","citation":{"type":"web_search_result_location","url":"https://a.example/x","title":"A","cited_text":"gold","encrypted_index":"e1"}}}

data: {"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Gold fell."}}

data: {"type":"content_block_stop","index":0}

data: {"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":3}}

data: {"type":"message_stop"}
"#;
        let c = read_stream(cited.as_bytes(), &mut |_| {}).unwrap();
        assert_eq!(c.content[0]["text"], "Gold fell.");
        assert_eq!(c.content[0]["citations"][0]["url"], "https://a.example/x");
        assert_eq!(c.content[0]["citations"][0]["encrypted_index"], "e1");
        let cut = sse
            .split("data: {\"type\":\"message_delta\"")
            .next()
            .unwrap();
        let e = read_stream(cut.as_bytes(), &mut |_| {}).unwrap_err();
        assert_eq!(e.usage.input, 120);
        let bad = "data: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\"}}\n";
        assert!(
            read_stream(bad.as_bytes(), &mut |_| {})
                .unwrap_err()
                .message
                .contains("overloaded_error")
        );
    }

    #[test]
    fn cache_writes_are_read_by_lifetime() {
        let sse = r#"data: {"type":"message_start","message":{"model":"m","usage":{"input_tokens":5,"cache_creation_input_tokens":248,"cache_creation":{"ephemeral_5m_input_tokens":148,"ephemeral_1h_input_tokens":100}}}}

data: {"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":1}}

data: {"type":"message_stop"}
"#;
        let u = read_stream(sse.as_bytes(), &mut |_| {}).unwrap().usage;
        assert_eq!(
            (u.cache_write, u.cache_write_5m, u.cache_write_1h),
            (248, 148, 100)
        );
        let w = parse_whole(
            &json!({"model": "m", "content": [], "stop_reason": "max_tokens",
            "usage": {"input_tokens": 8, "output_tokens": 0, "cache_read_input_tokens": 75000,
                "cache_creation_input_tokens": 0, "cache_creation": {"ephemeral_5m_input_tokens": 0, "ephemeral_1h_input_tokens": 0}}}),
        );
        assert_eq!(w.stop_reason, "max_tokens");
        assert_eq!((w.usage.input, w.usage.cache_read), (8, 75000));
        let old = parse_whole(&json!({"usage": {"cache_creation_input_tokens": 9}}));
        assert_eq!(
            (
                old.usage.cache_write,
                old.usage.cache_write_5m,
                old.usage.cache_write_1h
            ),
            (9, 0, 0)
        );
    }

    #[test]
    fn parses_text_blocks_and_stop_reason() {
        let v = json!({"id": "msg_1", "model": "m", "stop_reason": "end_turn",
            "content": [{"type": "thinking", "thinking": ""}, {"type": "text", "text": "{\"a\":"}, {"type": "text", "text": "1}"}],
            "usage": {"input_tokens": 3}});
        let r = parse(&v);
        assert_eq!(r.text, "{\"a\":1}");
        assert_eq!(r.stop_reason, "end_turn");
    }

    #[test]
    fn api_error_words_keeps_prefix_and_sanitizes_message() {
        let with_msg = json!({
            "type": "error",
            "error": {
                "type": "invalid_request_error",
                "message": "Your credit balance\nis too low.\tPlease upgrade."
            }
        });
        assert_eq!(
            api_error_words(400, &with_msg),
            "Claude API returned 400 (invalid_request_error): Your credit balance is too low. Please upgrade."
        );
        let long = json!({
            "error": {
                "type": "rate_limit_error",
                "message": "x".repeat(250)
            }
        });
        let got = api_error_words(429, &long);
        assert!(got.starts_with("Claude API returned 429 (rate_limit_error): "));
        assert_eq!(
            got.len(),
            "Claude API returned 429 (rate_limit_error): ".len() + 200
        );
        assert_eq!(
            api_error_words(500, &json!({"error": {"type": "api_error"}})),
            "Claude API returned 500 (api_error)"
        );
        assert_eq!(
            api_error_words(502, &Value::Null),
            "Claude API returned 502 (unknown)"
        );
    }
}
