use std::collections::BTreeMap;
use std::io::BufRead;
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};
use station_core::secrets::{Env, Secret};

use crate::{Client, StreamError, Streamed, Until};

pub const OPENAI_URL: &str = "https://api.openai.com/v1/chat/completions";
pub const GROQ_URL: &str = "https://api.groq.com/openai/v1/chat/completions";
pub const VENICE_URL: &str = "https://api.venice.ai/api/v1/chat/completions";
pub const GEMINI_BASE: &str = "https://generativelanguage.googleapis.com/v1beta/models";
pub const DEFAULT_ANTHROPIC_MODEL: &str = "claude-opus-5-5";
pub const DEFAULT_OPENAI_MODEL: &str = "gpt-5.4-mini";
pub const DEFAULT_GEMINI_MODEL: &str = "gemini-3.5-flash-lite";
pub const DEFAULT_VENICE_MODEL: &str = "venice:z-ai-glm-5-3-flash";
pub const DEFAULT_GROQ_MODEL: &str = "groq:openai/gpt-oss-120b";
pub const DEFAULT_OLLAMA_MODEL: &str = "ollama:qwen3:8b";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Provider {
    Anthropic,
    OpenAi,
    Gemini,
    Venice,
    Groq,
    Ollama,
}

impl Provider {
    pub const ALL: [Provider; 6] = [
        Provider::Anthropic,
        Provider::OpenAi,
        Provider::Gemini,
        Provider::Venice,
        Provider::Groq,
        Provider::Ollama,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Provider::Anthropic => "anthropic",
            Provider::OpenAi => "openai",
            Provider::Gemini => "gemini",
            Provider::Venice => "venice",
            Provider::Groq => "groq",
            Provider::Ollama => "ollama",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Provider::Anthropic => "Anthropic (Claude)",
            Provider::OpenAi => "OpenAI",
            Provider::Gemini => "Google Gemini",
            Provider::Venice => "Venice AI",
            Provider::Groq => "Groq (optional)",
            Provider::Ollama => "Custom OpenAI / OpenCode / Lumo / Ollama",
        }
    }

    /// The name in a line of words.
    pub fn short(self) -> &'static str {
        match self {
            Provider::Anthropic => "Claude",
            Provider::OpenAi => "OpenAI",
            Provider::Gemini => "Gemini",
            Provider::Venice => "Venice",
            Provider::Groq => "Groq",
            Provider::Ollama => "Ollama",
        }
    }

    pub fn env_var(self) -> &'static str {
        match self {
            Provider::Anthropic => "ANTHROPIC_API_KEY",
            Provider::OpenAi => "OPENAI_API_KEY",
            Provider::Gemini => "GEMINI_API_KEY",
            Provider::Venice => "VENICE_API_KEY",
            Provider::Groq => "GROQ_API_KEY",
            Provider::Ollama => "OLLAMA_BASE_URL",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "anthropic" | "claude" => Some(Provider::Anthropic),
            "openai" => Some(Provider::OpenAi),
            "gemini" | "google" => Some(Provider::Gemini),
            "venice" => Some(Provider::Venice),
            "groq" => Some(Provider::Groq),
            "ollama" | "opencode" | "lumo" | "custom" => Some(Provider::Ollama),
            _ => None,
        }
    }

    pub fn default_test_model(self) -> &'static str {
        match self {
            Provider::Anthropic => "claude-haiku-5-5",
            Provider::OpenAi => "gpt-5.4-nano",
            Provider::Gemini => DEFAULT_GEMINI_MODEL,
            Provider::Venice => DEFAULT_VENICE_MODEL,
            Provider::Groq => "groq:openai/gpt-oss-20b",
            Provider::Ollama => DEFAULT_OLLAMA_MODEL,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ProviderStatus {
    pub provider: Provider,
    pub configured: bool,
    pub env_var: &'static str,
    pub label: &'static str,
}

pub fn provider_of(model: &str) -> Provider {
    let m = model.trim().to_ascii_lowercase();
    if m.starts_with("groq:") {
        Provider::Groq
    } else if m.starts_with("venice:") {
        Provider::Venice
    } else if m.starts_with("ollama:") {
        Provider::Ollama
    } else if m.starts_with("gemini-") {
        Provider::Gemini
    } else if m.starts_with("gpt-") || m.starts_with("o3") || m.starts_with("o4-") {
        Provider::OpenAi
    } else {
        Provider::Anthropic
    }
}

pub fn fallback_candidates(model: &str) -> &'static [&'static str] {
    let m = model.trim().to_ascii_lowercase();
    if m.contains("fable")
        || m.contains("opus")
        || m.starts_with("gpt-6")
        || m == "gpt-5.5"
        || m == "gpt-5.4"
        || m == "gpt-5.2"
        || m == "gpt-5.1"
        || m == "gemini-3.1-pro-preview"
        || m == "gemini-3.8-flash"
        || m == "gemini-2.5-pro"
        || m == "o4-mini"
    {
        // Deep reasoning tier
        &[
            "claude-opus-5-5",
            "gpt-5.4",
            "gemini-3-flash-preview",
            "claude-sonnet-5-5",
            "gpt-5.4-mini",
            "gemini-3.5-flash-lite",
            "venice:qwen-4-max",
            "groq:openai/gpt-oss-120b",
            "ollama:qwen3:8b",
        ]
    } else if m.contains("haiku")
        || m.contains("flash")
        || m.contains("nano")
        || m.starts_with("groq:")
        || m.starts_with("ollama:")
        || (m.starts_with("venice:") && (m.contains("flash") || m.contains("lite")))
    {
        // Fast / live-feed tier
        &[
            "gemini-3.5-flash-lite",
            "gpt-5.4-nano",
            "claude-haiku-5-5",
            "venice:z-ai-glm-5-3-flash",
            "groq:openai/gpt-oss-120b",
            "gpt-5.4-mini",
            "gemini-3.1-flash-lite",
            "ollama:qwen3:8b",
        ]
    } else {
        // Quick interactive tier
        &[
            "claude-sonnet-5-5",
            "gpt-5.4-mini",
            "gemini-3.5-flash-lite",
            "gemini-3-flash-preview",
            "venice:z-ai-glm-5-3-flash",
            "claude-haiku-5-5",
            "groq:openai/gpt-oss-120b",
            "ollama:qwen3:8b",
        ]
    }
}

fn provider_error_words(label: &str, code: u16, err: &Value) -> String {
    let kind = err["error"]["type"]
        .as_str()
        .or_else(|| err["error"]["status"].as_str())
        .unwrap_or("unknown");
    let raw = err["error"]["message"]
        .as_str()
        .or_else(|| err["message"].as_str())
        .unwrap_or("");
    let clean: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.is_empty() {
        format!("{label} API returned {code} ({kind})")
    } else {
        let short: String = clean.chars().take(200).collect();
        format!("{label} API returned {code} ({kind}): {short}")
    }
}

fn is_failover_error(msg: &str) -> bool {
    // Only fail over on billing, auth, rate-limit, overload, or server errors (before text emitted)
    for code in [
        " 400 ", " 401 ", " 402 ", " 403 ", " 404 ", " 429 ", " 500 ", " 502 ", " 503 ", " 504 ",
        " 529 ",
    ] {
        if msg.contains(code) {
            return true;
        }
    }
    let lower = msg.to_ascii_lowercase();
    lower.contains("connection failed")
        || lower.contains("credit balance")
        || lower.contains("quota")
        || lower.contains("rate limit")
        || lower.contains("overloaded")
}

pub fn statuses_from_env(env: &Env) -> Vec<ProviderStatus> {
    Provider::ALL
        .into_iter()
        .map(|provider| {
            let configured = match provider {
                Provider::Anthropic => {
                    env.is_set("ANTHROPIC_API_KEY") && env.is_set("CLAUDE_MODEL")
                }
                Provider::OpenAi => env.is_set("OPENAI_API_KEY"),
                Provider::Gemini => env.is_set("GEMINI_API_KEY") || env.is_set("GOOGLE_API_KEY"),
                Provider::Venice => env.is_set("VENICE_API_KEY"),
                Provider::Groq => env.is_set("GROQ_API_KEY"),
                Provider::Ollama => env.is_set("OLLAMA_BASE_URL"),
            };
            ProviderStatus {
                provider,
                configured,
                env_var: provider.env_var(),
                label: provider.label(),
            }
        })
        .collect()
}

pub fn openai_compat_completions_url(base: &str) -> String {
    let b = base.trim().trim_end_matches('/');
    if b.ends_with("/chat/completions") {
        b.to_string()
    } else if b.ends_with("/v1") {
        format!("{b}/chat/completions")
    } else {
        format!("{b}/v1/chat/completions")
    }
}

pub struct MultiClient {
    anthropic: Option<Client>,
    openai_key: Option<Secret>,
    gemini_key: Option<Secret>,
    venice_key: Option<Secret>,
    venice_model: Option<String>,
    groq_key: Option<Secret>,
    ollama_url: Option<String>,
    ollama_key: Option<Secret>,
    ollama_model: Option<String>,
    agent: ureq::Agent,
    allow_fallback: bool,
}

impl MultiClient {
    pub fn from_env(env: &Env) -> Option<Self> {
        let anthropic = Client::from_env(env);
        let openai_key = env.secret("OPENAI_API_KEY");
        let gemini_key = env
            .secret("GEMINI_API_KEY")
            .or_else(|| env.secret("GOOGLE_API_KEY"));
        let venice_key = env.secret("VENICE_API_KEY");
        let venice_model = env
            .plain("VENICE_MODEL")
            .map(|m| m.trim().to_string())
            .filter(|m| !m.is_empty());
        let groq_key = env.secret("GROQ_API_KEY");
        let ollama_url = env
            .plain("OLLAMA_BASE_URL")
            .map(|u| u.trim_end_matches('/').to_string());
        let ollama_key = env.secret("OLLAMA_API_KEY");
        let ollama_model = env
            .plain("OLLAMA_MODEL")
            .map(|m| m.trim().to_string())
            .filter(|m| !m.is_empty());
        if anthropic.is_none()
            && openai_key.is_none()
            && gemini_key.is_none()
            && venice_key.is_none()
            && groq_key.is_none()
            && ollama_url.is_none()
        {
            return None;
        }
        let agent = ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(240))
            .build();
        Some(Self {
            anthropic,
            openai_key,
            gemini_key,
            venice_key,
            venice_model,
            groq_key,
            ollama_url,
            ollama_key,
            ollama_model,
            agent,
            allow_fallback: true,
        })
    }

    pub fn venice_default_model(&self) -> String {
        match self.venice_model.as_deref() {
            Some(m) => {
                let clean = m.strip_prefix("venice:").unwrap_or(m);
                format!("venice:{clean}")
            }
            None => DEFAULT_VENICE_MODEL.to_string(),
        }
    }

    pub fn ollama_default_model(&self) -> String {
        match self.ollama_model.as_deref() {
            Some(m) => {
                let clean = m.strip_prefix("ollama:").unwrap_or(m);
                format!("ollama:{clean}")
            }
            None => DEFAULT_OLLAMA_MODEL.to_string(),
        }
    }

    pub fn with_fallback(mut self, allow: bool) -> Self {
        self.allow_fallback = allow;
        self
    }

    pub fn has(&self, p: Provider) -> bool {
        match p {
            Provider::Anthropic => self.anthropic.is_some(),
            Provider::OpenAi => self.openai_key.is_some(),
            Provider::Gemini => self.gemini_key.is_some(),
            Provider::Venice => self.venice_key.is_some(),
            Provider::Groq => self.groq_key.is_some(),
            Provider::Ollama => self.ollama_url.is_some(),
        }
    }

    pub fn primary_model_name(&self) -> String {
        if let Some(c) = &self.anthropic {
            c.model.clone()
        } else if self.openai_key.is_some() {
            DEFAULT_OPENAI_MODEL.into()
        } else if self.gemini_key.is_some() {
            DEFAULT_GEMINI_MODEL.into()
        } else if self.venice_key.is_some() {
            self.venice_default_model()
        } else if self.groq_key.is_some() {
            DEFAULT_GROQ_MODEL.into()
        } else {
            self.ollama_default_model()
        }
    }

    pub fn stream_call(
        &self,
        body: &Value,
        betas: &[&str],
        on_text: &mut dyn FnMut(&str),
    ) -> Result<Streamed, StreamError> {
        self.stream_call_until(body, betas, &|| false, on_text)
    }

    /// As `stream_call`, given up as soon as `stop` says so; no other AI is asked then.
    pub fn stream_call_until(
        &self,
        body: &Value,
        betas: &[&str],
        stop: &dyn Fn() -> bool,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<Streamed, StreamError> {
        let primary_model = body["model"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| self.primary_model_name());
        let primary_provider = provider_of(&primary_model);

        let mut attempts: Vec<String> = Vec::new();
        if self.has(primary_provider) {
            attempts.push(primary_model.clone());
        }
        if self.allow_fallback {
            for &cand in fallback_candidates(&primary_model) {
                let cand_provider = provider_of(cand);
                let resolved = if cand_provider == Provider::Ollama {
                    self.ollama_default_model()
                } else if cand_provider == Provider::Venice && cand == DEFAULT_VENICE_MODEL {
                    self.venice_default_model()
                } else {
                    cand.to_string()
                };
                if resolved != primary_model
                    && self.has(cand_provider)
                    && !attempts.iter().any(|x| x == &resolved)
                {
                    attempts.push(resolved);
                }
            }
        }
        if attempts.is_empty() {
            return Err(StreamError::unanswered(
                format!(
                    "{} is not configured (set {} in AskJ → Providers or .env)",
                    primary_provider.label(),
                    primary_provider.env_var()
                ),
                &primary_model,
            ));
        }

        let mut last_err: Option<StreamError> = None;
        for (idx, model_name) in attempts.iter().enumerate() {
            let mut req_body = body.clone();
            req_body["model"] = Value::String(model_name.clone());
            let target = provider_of(model_name);
            if target != Provider::Anthropic
                && let Some(obj) = req_body.as_object_mut()
            {
                obj.remove("thinking");
                obj.remove("output_config");
                obj.remove("fallbacks");
                obj.remove("cache_control");
            } else if target == Provider::Anthropic
                && let Some(obj) = req_body.as_object_mut()
            {
                obj.remove("_effort");
            }
            let mut emitted = false;
            let mut tap = |piece: &str| {
                if !piece.is_empty() {
                    emitted = true;
                }
                on_text(piece);
            };
            let res = self.call_single(target, &req_body, betas, stop, &mut tap);
            match res {
                Ok(mut streamed) => {
                    if streamed.model.is_empty() {
                        streamed.model = model_name.clone();
                    }
                    streamed.sent_to = model_name.clone();
                    return Ok(streamed);
                }
                Err(mut err) => {
                    // Claude names itself, as it may hand a request to another of its models.
                    if target != Provider::Anthropic || err.model.is_empty() {
                        err.model = model_name.clone();
                    }
                    let can_retry = !stop()
                        && self.allow_fallback
                        && !emitted
                        && idx + 1 < attempts.len()
                        && is_failover_error(&err.message);
                    last_err = Some(err);
                    if !can_retry {
                        break;
                    }
                }
            }
        }
        Err(last_err
            .unwrap_or_else(|| StreamError::unanswered("no AI provider answered", &primary_model)))
    }

    pub fn warm_call(&self, body: &Value, betas: &[&str]) -> Result<Streamed, StreamError> {
        let model = body["model"].as_str().unwrap_or(DEFAULT_ANTHROPIC_MODEL);
        if provider_of(model) != Provider::Anthropic {
            return Err(StreamError::unanswered(
                "keep-warm applies only to Anthropic Claude models",
                model,
            ));
        }
        match &self.anthropic {
            Some(c) => c.warm_call(body, betas),
            None => Err(StreamError::unanswered(
                "Anthropic is not configured",
                model,
            )),
        }
    }

    pub fn test_provider_model(
        &self,
        p: Provider,
        override_model: Option<&str>,
    ) -> Result<(String, u64), String> {
        if !self.has(p) {
            return Err(format!("{} is not set in .env", p.env_var()));
        }
        let model = match override_model.map(str::trim).filter(|s| !s.is_empty()) {
            Some(m) if provider_of(m) == p => m.to_string(),
            _ if p == Provider::Ollama => self.ollama_default_model(),
            _ if p == Provider::Venice => self.venice_default_model(),
            _ => p.default_test_model().to_string(),
        };
        let body = json!({
            "model": model,
            "max_tokens": 32,
            "messages": [{"role": "user", "content": "Reply with the single word OK."}],
        });
        let started = Instant::now();
        let res = self.call_single(p, &body, &[], &|| false, &mut |_| {});
        let ms = started.elapsed().as_millis() as u64;
        match res {
            Ok(s) => Ok((if s.model.is_empty() { model } else { s.model }, ms)),
            Err(e) => Err(e.message),
        }
    }

    pub fn list_provider_models(&self, p: Provider) -> Result<Vec<String>, String> {
        if !self.has(p) {
            return Err(format!("{} is not set in .env", p.env_var()));
        }
        let get_models = |url: &str, bearer: Option<&str>, label: &str| -> Result<Value, String> {
            let mut req = self.agent.get(url).timeout(Duration::from_secs(20));
            if let Some(tok) = bearer {
                req = req.set("authorization", &format!("Bearer {tok}"));
            }
            match req.call() {
                Ok(resp) => resp
                    .into_json::<Value>()
                    .map_err(|e| format!("{label} /models bad JSON: {e}")),
                Err(ureq::Error::Status(code, resp)) => {
                    let v: Value = resp
                        .into_string()
                        .ok()
                        .and_then(|s| serde_json::from_str(&s).ok())
                        .unwrap_or(Value::Null);
                    Err(provider_error_words(label, code, &v))
                }
                Err(ureq::Error::Transport(_)) => Err(format!("{label} /models unreachable")),
            }
        };
        let mut out: Vec<String> = match p {
            Provider::Anthropic => vec![
                "claude-sonnet-5-5".into(),
                "claude-opus-5-5".into(),
                "claude-opus-5".into(),
                "claude-fable-5-2".into(),
                "claude-haiku-5-5".into(),
            ],
            Provider::OpenAi => {
                let key = self.openai_key.as_ref().unwrap().expose();
                let v = get_models("https://api.openai.com/v1/models", Some(key), "OpenAI")?;
                v["data"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|m| m["id"].as_str())
                    .filter(|id| {
                        let l = id.to_ascii_lowercase();
                        (l.starts_with("gpt-4.1")
                            || l.starts_with("gpt-4o")
                            || l.starts_with("gpt-5")
                            || l.starts_with("gpt-6")
                            || l.starts_with("o3")
                            || l.starts_with("o4"))
                            && ![
                                "audio",
                                "realtime",
                                "transcribe",
                                "tts",
                                "image",
                                "search",
                                "diarize",
                                "2024-",
                                "2025-",
                                "2026-",
                                "healthcare",
                            ]
                            .iter()
                            .any(|bad| l.contains(bad))
                    })
                    .map(str::to_string)
                    .collect()
            }
            Provider::Venice => {
                let key = self.venice_key.as_ref().unwrap().expose();
                let v = get_models("https://api.venice.ai/api/v1/models", Some(key), "Venice")?;
                v["data"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|m| m["id"].as_str())
                    .map(|id| format!("venice:{id}"))
                    .collect()
            }
            Provider::Groq => {
                let key = self.groq_key.as_ref().unwrap().expose();
                let v = get_models("https://api.groq.com/openai/v1/models", Some(key), "Groq")?;
                v["data"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|m| m["id"].as_str())
                    .map(|id| format!("groq:{id}"))
                    .collect()
            }
            Provider::Ollama => {
                let base = self.ollama_url.as_deref().unwrap_or("");
                let comp = openai_compat_completions_url(base);
                let url = comp
                    .strip_suffix("/chat/completions")
                    .map(|p| format!("{p}/models"))
                    .unwrap_or_else(|| format!("{}/models", base.trim_end_matches('/')));
                let bearer = self.ollama_key.as_ref().map(Secret::expose);
                let v = get_models(&url, bearer, "Custom Endpoint")?;
                v["data"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|m| m["id"].as_str())
                    .map(|id| format!("ollama:{id}"))
                    .collect()
            }
            Provider::Gemini => {
                let key = self.gemini_key.as_ref().unwrap().expose();
                let resp = self
                    .agent
                    .get(&format!("{GEMINI_BASE}?key={key}"))
                    .timeout(Duration::from_secs(20))
                    .call();
                let v = match resp {
                    Ok(r) => r
                        .into_json::<Value>()
                        .map_err(|e| format!("Gemini /models bad JSON: {e}"))?,
                    Err(ureq::Error::Status(code, r)) => {
                        let ev: Value = r
                            .into_string()
                            .ok()
                            .and_then(|s| serde_json::from_str(&s).ok())
                            .unwrap_or(Value::Null);
                        return Err(provider_error_words("Gemini", code, &ev));
                    }
                    Err(ureq::Error::Transport(_)) => {
                        return Err("Gemini /models unreachable".into());
                    }
                };
                v["models"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|m| {
                        m["supportedGenerationMethods"].as_array().is_some_and(|a| {
                            a.iter().any(|x| x.as_str() == Some("generateContent"))
                        })
                    })
                    .filter_map(|m| m["name"].as_str())
                    .map(|n| n.strip_prefix("models/").unwrap_or(n).to_string())
                    .filter(|id| id.starts_with("gemini-"))
                    .collect()
            }
        };
        out.sort();
        out.dedup();
        Ok(out)
    }

    fn call_single(
        &self,
        target: Provider,
        body: &Value,
        betas: &[&str],
        stop: &dyn Fn() -> bool,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<Streamed, StreamError> {
        let model_name = body["model"].as_str().unwrap_or("").to_string();
        let missing =
            |what: &str| StreamError::unanswered(format!("{what} is not configured"), &model_name);
        match target {
            Provider::Anthropic => {
                let c = self
                    .anthropic
                    .as_ref()
                    .ok_or_else(|| missing("Anthropic API key"))?;
                let cleaned = strip_thought_signatures(body);
                c.stream_call_until(
                    cleaned.as_ref(),
                    if provider_of(&model_name) == Provider::Anthropic {
                        betas
                    } else {
                        &[]
                    },
                    stop,
                    on_text,
                )
            }
            Provider::OpenAi => {
                let key = self
                    .openai_key
                    .as_ref()
                    .ok_or_else(|| missing("OpenAI API key"))?;
                let wire = openai_body(body, Provider::OpenAi);
                self.call_openai_compat(
                    OPENAI_URL,
                    Some(key.expose()),
                    "OpenAI",
                    &model_name,
                    &wire,
                    stop,
                    on_text,
                )
            }
            Provider::Venice => {
                let key = self
                    .venice_key
                    .as_ref()
                    .ok_or_else(|| missing("Venice API key"))?;
                let wire = openai_body(body, Provider::Venice);
                self.call_openai_compat(
                    VENICE_URL,
                    Some(key.expose()),
                    "Venice",
                    &model_name,
                    &wire,
                    stop,
                    on_text,
                )
            }
            Provider::Groq => {
                let key = self
                    .groq_key
                    .as_ref()
                    .ok_or_else(|| missing("Groq API key"))?;
                let wire = openai_body(body, Provider::Groq);
                self.call_openai_compat(
                    GROQ_URL,
                    Some(key.expose()),
                    "Groq",
                    &model_name,
                    &wire,
                    stop,
                    on_text,
                )
            }
            Provider::Ollama => {
                let base = self
                    .ollama_url
                    .as_ref()
                    .ok_or_else(|| missing("OLLAMA_BASE_URL"))?;
                let url = openai_compat_completions_url(base);
                let bearer = self.ollama_key.as_ref().map(Secret::expose);
                let label = if base.to_ascii_lowercase().contains("venice.ai") {
                    "Venice"
                } else {
                    "Custom Endpoint"
                };
                let wire = openai_body(body, Provider::Ollama);
                self.call_openai_compat(&url, bearer, label, &model_name, &wire, stop, on_text)
            }
            Provider::Gemini => {
                let key = self
                    .gemini_key
                    .as_ref()
                    .ok_or_else(|| missing("Google Gemini API key"))?;
                let wire = gemini_body(body);
                let url = format!("{GEMINI_BASE}/{model_name}:streamGenerateContent?alt=sse");
                let req = self
                    .agent
                    .post(&url)
                    .set("content-type", "application/json")
                    .set("x-goog-api-key", key.expose());
                match req.send_json(wire) {
                    Ok(resp) => {
                        let inner = resp.into_reader();
                        let reader = std::io::BufReader::new(Until { inner, stop });
                        read_gemini_stream(reader, &model_name, on_text)
                    }
                    Err(ureq::Error::Status(code, resp)) => {
                        let err: Value = resp.into_json().unwrap_or(Value::Null);
                        Err(StreamError::unanswered(
                            provider_error_words("Gemini", code, &err),
                            &model_name,
                        ))
                    }
                    Err(ureq::Error::Transport(t)) => Err(StreamError::unanswered(
                        format!("Gemini API connection failed: {}", t.kind()),
                        &model_name,
                    )),
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn call_openai_compat(
        &self,
        url: &str,
        bearer: Option<&str>,
        label: &str,
        model_name: &str,
        wire: &Value,
        stop: &dyn Fn() -> bool,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<Streamed, StreamError> {
        let mut req = self
            .agent
            .post(url)
            .set("content-type", "application/json")
            .set("user-agent", "jz-terminal/1.0");
        if let Some(k) = bearer {
            req = req.set("authorization", &format!("Bearer {k}"));
        }
        match req.send_json(wire.clone()) {
            Ok(resp) => {
                let inner = resp.into_reader();
                let reader = std::io::BufReader::new(Until { inner, stop });
                read_openai_stream(reader, model_name, on_text)
            }
            Err(ureq::Error::Status(code, resp)) => {
                let err: Value = resp.into_json().unwrap_or(Value::Null);
                Err(StreamError::unanswered(
                    provider_error_words(label, code, &err),
                    model_name,
                ))
            }
            Err(ureq::Error::Transport(t)) => Err(StreamError::unanswered(
                format!("{label} API connection failed: {}", t.kind()),
                model_name,
            )),
        }
    }
}

fn strip_thought_signatures(body: &Value) -> std::borrow::Cow<'_, Value> {
    let has_sig = body["messages"].as_array().into_iter().flatten().any(|m| {
        m["content"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|b| b.get("thought_signature").is_some())
    });
    if !has_sig {
        return std::borrow::Cow::Borrowed(body);
    }
    let mut out = body.clone();
    if let Some(msgs) = out["messages"].as_array_mut() {
        for msg in msgs {
            if let Some(blocks) = msg["content"].as_array_mut() {
                for b in blocks {
                    if let Some(obj) = b.as_object_mut() {
                        obj.remove("thought_signature");
                    }
                }
            }
        }
    }
    std::borrow::Cow::Owned(out)
}

fn system_text(system: &Value) -> String {
    match system {
        Value::String(s) => s.clone(),
        Value::Array(arr) => arr
            .iter()
            .filter_map(|b| {
                if b["type"] == "text" {
                    b["text"].as_str()
                } else {
                    None
                }
            })
            .collect::<Vec<_>>()
            .join("\n\n"),
        _ => String::new(),
    }
}

fn tool_result_text(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(arr) => arr
            .iter()
            .filter_map(|b| b["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        other => serde_json::to_string(other).unwrap_or_default(),
    }
}

pub fn openai_body(body: &Value, target: Provider) -> Value {
    let raw_model = body["model"].as_str().unwrap_or("");
    let wire_model = raw_model
        .strip_prefix("groq:")
        .or_else(|| raw_model.strip_prefix("ollama:"))
        .or_else(|| raw_model.strip_prefix("venice:"))
        .unwrap_or(raw_model);

    let mut messages = Vec::<Value>::new();
    let sys = system_text(&body["system"]);
    if !sys.trim().is_empty() {
        messages.push(json!({"role": "system", "content": sys}));
    }

    for msg in body["messages"].as_array().into_iter().flatten() {
        let role = msg["role"].as_str().unwrap_or("user");
        match (&msg["content"], role) {
            (Value::String(s), _) => {
                messages.push(json!({"role": role, "content": s}));
            }
            (Value::Array(blocks), "user") => {
                let mut text_parts = Vec::<String>::new();
                for b in blocks {
                    match b["type"].as_str().unwrap_or("") {
                        "tool_result" => {
                            let id = b["tool_use_id"].as_str().unwrap_or("");
                            let txt = tool_result_text(&b["content"]);
                            messages.push(json!({
                                "role": "tool",
                                "tool_call_id": id,
                                "content": txt,
                            }));
                        }
                        "text" => {
                            if let Some(t) = b["text"].as_str() {
                                text_parts.push(t.to_string());
                            }
                        }
                        _ => {}
                    }
                }
                if !text_parts.is_empty() {
                    messages.push(json!({"role": "user", "content": text_parts.join("\n")}));
                }
            }
            (Value::Array(blocks), "assistant") => {
                let mut text_parts = Vec::<String>::new();
                let mut tool_calls = Vec::<Value>::new();
                for b in blocks {
                    match b["type"].as_str().unwrap_or("") {
                        "text" => {
                            if let Some(t) = b["text"].as_str() {
                                text_parts.push(t.to_string());
                            }
                        }
                        "tool_use" => {
                            let id = b["id"].as_str().unwrap_or("call_0");
                            let name = b["name"].as_str().unwrap_or("");
                            let args =
                                serde_json::to_string(&b["input"]).unwrap_or_else(|_| "{}".into());
                            tool_calls.push(json!({
                                "id": id,
                                "type": "function",
                                "function": {"name": name, "arguments": args},
                            }));
                        }
                        _ => {}
                    }
                }
                let mut m = Map::new();
                m.insert("role".into(), json!("assistant"));
                if !text_parts.is_empty() {
                    m.insert("content".into(), json!(text_parts.join("")));
                } else if !tool_calls.is_empty() {
                    m.insert("content".into(), Value::Null);
                } else {
                    m.insert("content".into(), json!(""));
                }
                if !tool_calls.is_empty() {
                    m.insert("tool_calls".into(), Value::Array(tool_calls));
                }
                messages.push(Value::Object(m));
            }
            _ => {}
        }
    }

    let mut out = Map::new();
    out.insert("model".into(), json!(wire_model));
    out.insert("messages".into(), Value::Array(messages));
    out.insert("stream".into(), json!(true));
    if !matches!(target, Provider::Ollama | Provider::Venice) {
        out.insert("stream_options".into(), json!({"include_usage": true}));
    }

    let max_tok = body["max_tokens"].as_u64().unwrap_or(4096);
    let lower = wire_model.to_ascii_lowercase();
    let uses_completion_tokens = target == Provider::OpenAi
        && (lower.starts_with("gpt-5")
            || lower.starts_with("gpt-6")
            || lower.starts_with("o3")
            || lower.starts_with("o4-"));
    if uses_completion_tokens {
        out.insert("max_completion_tokens".into(), json!(max_tok));
        if let Some(eff) = body["_effort"].as_str() {
            let mapped = match eff {
                "low" => "low",
                "high" | "xhigh" | "max" => "high",
                _ => "medium",
            };
            out.insert("reasoning_effort".into(), json!(mapped));
        }
    } else {
        out.insert("max_tokens".into(), json!(max_tok));
    }

    let tools: Vec<Value> = body["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|t| {
            let ty = t["type"].as_str().unwrap_or("");
            !ty.starts_with("web_search") && !ty.starts_with("web_fetch") && t["name"].is_string()
        })
        .map(|t| {
            json!({
                "type": "function",
                "function": {
                    "name": t["name"],
                    "description": t["description"].as_str().unwrap_or(""),
                    "parameters": if t["input_schema"].is_object() {
                        t["input_schema"].clone()
                    } else {
                        json!({"type": "object", "properties": {}})
                    },
                },
            })
        })
        .collect();
    if !tools.is_empty() {
        out.insert("tools".into(), Value::Array(tools));
    }

    Value::Object(out)
}

pub fn read_openai_stream(
    r: impl BufRead,
    fallback_model: &str,
    on_text: &mut dyn FnMut(&str),
) -> Result<Streamed, StreamError> {
    let mut out = Streamed {
        model: fallback_model.to_string(),
        ..Default::default()
    };
    let mut text = String::new();
    let mut calls: BTreeMap<usize, (String, String, String)> = BTreeMap::new();
    let mut finish_reason = String::new();

    for line in r.lines() {
        let line =
            line.map_err(|e| StreamError::new(format!("the stream broke: {}", e.kind()), &out))?;
        let trimmed = line.trim();
        let Some(data) = trimmed.strip_prefix("data:") else {
            continue;
        };
        let payload = data.trim();
        if payload == "[DONE]" {
            break;
        }
        let v: Value = match serde_json::from_str(payload) {
            Ok(x) => x,
            Err(_) => continue,
        };
        if let Some(m) = v["model"].as_str()
            && !m.is_empty()
        {
            out.model = m.to_string();
        }
        if let Some(u) = v["usage"].as_object() {
            let prompt = u.get("prompt_tokens").and_then(Value::as_u64).unwrap_or(0);
            let comp = u
                .get("completion_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let cached = u
                .get("prompt_tokens_details")
                .and_then(|d| d.get("cached_tokens"))
                .and_then(Value::as_u64)
                .unwrap_or(0);
            out.usage.cache_read = cached;
            out.usage.input = prompt.saturating_sub(cached);
            out.usage.output = comp;
        }
        if let Some(choice) = v["choices"].as_array().and_then(|a| a.first()) {
            if let Some(fr) = choice["finish_reason"].as_str() {
                finish_reason = fr.to_string();
            }
            let delta = &choice["delta"];
            if let Some(piece) = delta["content"].as_str()
                && !piece.is_empty()
            {
                text.push_str(piece);
                on_text(piece);
            }
            for tc in delta["tool_calls"].as_array().into_iter().flatten() {
                let idx = tc["index"].as_u64().unwrap_or(0) as usize;
                let entry = calls
                    .entry(idx)
                    .or_insert_with(|| (format!("call_{idx}"), String::new(), String::new()));
                if let Some(id) = tc["id"].as_str()
                    && !id.is_empty()
                {
                    entry.0 = id.to_string();
                }
                if let Some(n) = tc["function"]["name"].as_str() {
                    entry.1.push_str(n);
                }
                if let Some(a) = tc["function"]["arguments"].as_str() {
                    entry.2.push_str(a);
                }
            }
        }
    }

    if !text.is_empty() {
        out.content.push(json!({"type": "text", "text": text}));
    }
    let has_calls = !calls.is_empty();
    for (_, (id, name, args)) in calls {
        let input = if args.trim().is_empty() {
            json!({})
        } else {
            serde_json::from_str(&args).unwrap_or_else(|_| json!({"__invalid_json": args}))
        };
        out.content.push(json!({
            "type": "tool_use",
            "id": id,
            "name": name,
            "input": input,
        }));
    }
    out.stop_reason = if has_calls || finish_reason == "tool_calls" {
        "tool_use".into()
    } else if finish_reason == "length" {
        "max_tokens".into()
    } else {
        "end_turn".into()
    };
    Ok(out)
}

pub fn sanitize_gemini_schema(v: &Value) -> Value {
    match v {
        Value::Object(map) => {
            let mut out = Map::new();
            for (k, val) in map {
                if matches!(
                    k.as_str(),
                    "additionalProperties" | "$schema" | "minItems" | "maxItems"
                ) {
                    continue;
                }
                out.insert(k.clone(), sanitize_gemini_schema(val));
            }
            Value::Object(out)
        }
        Value::Array(arr) => Value::Array(arr.iter().map(sanitize_gemini_schema).collect()),
        other => other.clone(),
    }
}

pub fn gemini_body(body: &Value) -> Value {
    let mut tool_names: BTreeMap<String, String> = BTreeMap::new();
    let mut contents = Vec::<Value>::new();

    for msg in body["messages"].as_array().into_iter().flatten() {
        let role = msg["role"].as_str().unwrap_or("user");
        let gem_role = if role == "assistant" { "model" } else { "user" };
        match &msg["content"] {
            Value::String(s) => {
                contents.push(json!({"role": gem_role, "parts": [{"text": s}]}));
            }
            Value::Array(blocks) => {
                let mut parts = Vec::<Value>::new();
                for b in blocks {
                    match b["type"].as_str().unwrap_or("") {
                        "text" => {
                            if let Some(t) = b["text"].as_str()
                                && !t.is_empty()
                            {
                                parts.push(json!({"text": t}));
                            }
                        }
                        "tool_use" => {
                            let id = b["id"].as_str().unwrap_or("");
                            let name = b["name"].as_str().unwrap_or("");
                            if !id.is_empty() && !name.is_empty() {
                                tool_names.insert(id.to_string(), name.to_string());
                            }
                            let mut fc_part = json!({
                                "functionCall": {
                                    "name": name,
                                    "args": if b["input"].is_object() { b["input"].clone() } else { json!({}) },
                                }
                            });
                            let sig = b["thought_signature"]
                                .as_str()
                                .filter(|s| !s.is_empty())
                                .unwrap_or("skip_thought_signature_validator");
                            fc_part["thoughtSignature"] = json!(sig);
                            parts.push(fc_part);
                        }
                        "tool_result" => {
                            let id = b["tool_use_id"].as_str().unwrap_or("");
                            let name = tool_names
                                .get(id)
                                .cloned()
                                .unwrap_or_else(|| "tool_output".to_string());
                            parts.push(json!({
                                "functionResponse": {
                                    "name": name,
                                    "response": {"result": tool_result_text(&b["content"])},
                                }
                            }));
                        }
                        _ => {}
                    }
                }
                if !parts.is_empty() {
                    contents.push(json!({"role": gem_role, "parts": parts}));
                }
            }
            _ => {}
        }
    }

    let mut out = Map::new();
    out.insert("contents".into(), Value::Array(contents));

    let sys = system_text(&body["system"]);
    if !sys.trim().is_empty() {
        out.insert(
            "systemInstruction".into(),
            json!({"parts": [{"text": sys}]}),
        );
    }

    let max_tok = body["max_tokens"].as_u64().unwrap_or(4096);
    out.insert(
        "generationConfig".into(),
        json!({"maxOutputTokens": max_tok}),
    );

    let decls: Vec<Value> = body["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|t| {
            let ty = t["type"].as_str().unwrap_or("");
            !ty.starts_with("web_search") && !ty.starts_with("web_fetch") && t["name"].is_string()
        })
        .map(|t| {
            let schema = if t["input_schema"].is_object() {
                sanitize_gemini_schema(&t["input_schema"])
            } else {
                json!({"type": "object", "properties": {}})
            };
            json!({
                "name": t["name"],
                "description": t["description"].as_str().unwrap_or(""),
                "parameters": schema,
            })
        })
        .collect();
    if !decls.is_empty() {
        out.insert("tools".into(), json!([{"functionDeclarations": decls}]));
    }

    Value::Object(out)
}

pub fn read_gemini_stream(
    r: impl BufRead,
    fallback_model: &str,
    on_text: &mut dyn FnMut(&str),
) -> Result<Streamed, StreamError> {
    let mut out = Streamed {
        model: fallback_model.to_string(),
        ..Default::default()
    };
    let mut text = String::new();
    let mut call_n = 0usize;
    let mut calls = Vec::<Value>::new();
    let mut finish_reason = String::new();

    for line in r.lines() {
        let line =
            line.map_err(|e| StreamError::new(format!("the stream broke: {}", e.kind()), &out))?;
        let trimmed = line.trim();
        let Some(data) = trimmed.strip_prefix("data:") else {
            continue;
        };
        let payload = data.trim();
        if payload.is_empty() || payload == "[DONE]" {
            continue;
        }
        let v: Value = match serde_json::from_str(payload) {
            Ok(x) => x,
            Err(_) => continue,
        };
        if let Some(m) = v["modelVersion"].as_str()
            && !m.is_empty()
        {
            out.model = m.to_string();
        }
        if let Some(u) = v["usageMetadata"].as_object() {
            let prompt = u
                .get("promptTokenCount")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let cached = u
                .get("cachedContentTokenCount")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let comp = u
                .get("candidatesTokenCount")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            out.usage.cache_read = cached;
            out.usage.input = prompt.saturating_sub(cached);
            out.usage.output = comp;
        }
        if let Some(cand) = v["candidates"].as_array().and_then(|a| a.first()) {
            if let Some(fr) = cand["finishReason"].as_str() {
                finish_reason = fr.to_string();
            }
            for part in cand["content"]["parts"].as_array().into_iter().flatten() {
                if part["thought"].as_bool() != Some(true)
                    && let Some(piece) = part["text"].as_str()
                    && !piece.is_empty()
                {
                    text.push_str(piece);
                    on_text(piece);
                }
                if let Some(fc) = part["functionCall"].as_object() {
                    let name = fc.get("name").and_then(Value::as_str).unwrap_or("");
                    let args = fc.get("args").cloned().unwrap_or_else(|| json!({}));
                    call_n += 1;
                    let mut call = json!({
                        "type": "tool_use",
                        "id": format!("gem_call_{call_n}"),
                        "name": name,
                        "input": args,
                    });
                    if let Some(sig) = part["thoughtSignature"].as_str()
                        && !sig.is_empty()
                    {
                        call["thought_signature"] = json!(sig);
                    }
                    calls.push(call);
                }
            }
        }
    }

    if !text.is_empty() {
        out.content.push(json!({"type": "text", "text": text}));
    }
    let has_calls = !calls.is_empty();
    out.content.extend(calls);
    out.stop_reason = if has_calls {
        "tool_use".into()
    } else if finish_reason == "MAX_TOKENS" {
        "max_tokens".into()
    } else {
        "end_turn".into()
    };
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_models_to_providers_and_fallback_tiers() {
        assert_eq!(provider_of("claude-opus-5-5"), Provider::Anthropic);
        assert_eq!(provider_of("gpt-5.4-mini"), Provider::OpenAi);
        assert_eq!(provider_of("gpt-6.3-astra"), Provider::OpenAi);
        assert_eq!(provider_of("o4-mini"), Provider::OpenAi);
        assert_eq!(provider_of("gemini-3.5-flash-lite"), Provider::Gemini);
        assert_eq!(provider_of("venice:qwen-4-max"), Provider::Venice);
        assert_eq!(provider_of("groq:openai/gpt-oss-120b"), Provider::Groq);
        assert_eq!(provider_of("ollama:qwen3:8b"), Provider::Ollama);
        assert!(fallback_candidates("claude-opus-5-5").contains(&"gpt-5.4"));
        assert!(fallback_candidates("gemini-3.5-flash-lite").contains(&"gpt-5.4-nano"));
        assert!(fallback_candidates("claude-sonnet-5-5").contains(&"gemini-3.5-flash-lite"));
    }

    #[test]
    fn an_answer_names_the_model_it_was_sent_to_not_the_one_first_asked() {
        use std::io::{BufRead, BufReader, Read, Write};
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", server.local_addr().unwrap());
        let served = std::thread::spawn(move || {
            let (mut s, _) = server.accept().unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut len = 0;
            loop {
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    len = n.trim().parse().unwrap();
                }
                if line == "\r\n" {
                    break;
                }
            }
            r.read_exact(&mut vec![0; len]).unwrap();
            let sse = "data: {\"model\":\"qwen3-q4\",\"choices\":[{\"delta\":{\"content\":\"Hi\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
            write!(
                s,
                "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{sse}",
                sse.len()
            )
            .unwrap();
        });
        let env = Env::from_text(&format!("OLLAMA_BASE_URL={base}\nOLLAMA_MODEL=qwen3:8b\n"));
        let r = MultiClient::from_env(&env)
            .unwrap()
            .stream_call(
                &json!({"model": "claude-opus-5-5", "max_tokens": 8, "messages": [{"role": "user", "content": "Hi"}]}),
                &[],
                &mut |_| {},
            )
            .unwrap();
        served.join().unwrap();
        assert_eq!(r.model, "qwen3-q4");
        assert_eq!(r.sent_to, "ollama:qwen3:8b");
    }

    #[test]
    fn an_answer_that_breaks_off_names_the_model_it_was_sent_to() {
        use std::io::{Read, Write};
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", server.local_addr().unwrap());
        let served = std::thread::spawn(move || {
            let (mut s, _) = server.accept().unwrap();
            s.set_read_timeout(Some(Duration::from_millis(200)))
                .unwrap();
            while s.read(&mut [0; 4096]).is_ok_and(|n| n > 0) {}
            write!(
                s,
                "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: 9999\r\nconnection: close\r\n\r\ndata: {{\"model\":\"qwen3-q4\",\"choices\":[{{\"delta\":{{\"content\":\"Hi\"}}}}]}}\n\n"
            )
            .unwrap();
        });
        let env = Env::from_text(&format!("OLLAMA_BASE_URL={base}\nOLLAMA_MODEL=qwen3:8b\n"));
        let e = MultiClient::from_env(&env)
            .unwrap()
            .stream_call(
                &json!({"model": "ollama:qwen3:8b", "max_tokens": 8, "messages": [{"role": "user", "content": "Hi"}]}),
                &[],
                &mut |_| {},
            )
            .unwrap_err();
        served.join().unwrap();
        assert!(e.message.starts_with("the stream broke"), "{}", e.message);
        assert_eq!(e.model, "ollama:qwen3:8b");
    }

    #[test]
    fn parses_openai_sse_text_tool_calls_and_usage() {
        let sse = concat!(
            "data: {\"id\":\"1\",\"model\":\"gpt-5-mini\",\"choices\":[{\"delta\":{\"content\":\"Checking \"},\"finish_reason\":null}]}\n",
            "data: {\"id\":\"1\",\"model\":\"gpt-5-mini\",\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_abc\",\"function\":{\"name\":\"get_micro\",\"arguments\":\"{\\\"sym\\\":\"}}]},\"finish_reason\":null}]}\n",
            "data: {\"id\":\"1\",\"model\":\"gpt-5-mini\",\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"\\\"NVDA\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n",
            "data: {\"id\":\"1\",\"model\":\"gpt-5-mini\",\"choices\":[],\"usage\":{\"prompt_tokens\":100,\"completion_tokens\":25,\"prompt_tokens_details\":{\"cached_tokens\":40}}}\n",
            "data: [DONE]\n"
        );
        let mut seen = String::new();
        let res =
            read_openai_stream(sse.as_bytes(), "gpt-5-mini", &mut |t| seen.push_str(t)).unwrap();
        assert_eq!(seen, "Checking ");
        assert_eq!(res.stop_reason, "tool_use");
        assert_eq!(res.usage.input, 60);
        assert_eq!(res.usage.cache_read, 40);
        assert_eq!(res.usage.output, 25);
        assert_eq!(res.content[0]["text"], "Checking ");
        assert_eq!(res.content[1]["id"], "call_abc");
        assert_eq!(res.content[1]["name"], "get_micro");
        assert_eq!(res.content[1]["input"], json!({"sym": "NVDA"}));
    }

    #[test]
    fn parses_gemini_sse_and_sanitizes_schema() {
        let raw_schema = json!({
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "items": { "type": "array", "minItems": 1, "maxItems": 5, "items": { "type": "string" } }
            },
            "required": ["items"]
        });
        let clean = sanitize_gemini_schema(&raw_schema);
        assert!(clean.get("additionalProperties").is_none());
        assert!(clean.get("$schema").is_none());
        assert!(clean["properties"]["items"].get("minItems").is_none());
        assert!(clean["properties"]["items"].get("maxItems").is_none());
        assert_eq!(clean["required"], json!(["items"]));

        let sse = concat!(
            "data: {\"modelVersion\":\"gemini-3.5-flash-lite\",\"candidates\":[{\"content\":{\"parts\":[{\"thought\":true,\"text\":\"internal\"},{\"text\":\"Live read: \"}]},\"finishReason\":\"STOP\"}]}\n",
            "data: {\"modelVersion\":\"gemini-3.5-flash-lite\",\"candidates\":[{\"content\":{\"parts\":[{\"thoughtSignature\":\"sig_abc\",\"functionCall\":{\"name\":\"get_hod_events\",\"args\":{\"limit\":5}}}]} }],\"usageMetadata\":{\"promptTokenCount\":200,\"cachedContentTokenCount\":50,\"candidatesTokenCount\":30}}\n"
        );
        let mut seen = String::new();
        let res = read_gemini_stream(sse.as_bytes(), "gemini-3.5-flash-lite", &mut |t| {
            seen.push_str(t)
        })
        .unwrap();
        assert_eq!(seen, "Live read: ");
        assert_eq!(res.stop_reason, "tool_use");
        assert_eq!(res.usage.input, 150);
        assert_eq!(res.usage.cache_read, 50);
        assert_eq!(res.usage.output, 30);
        assert_eq!(res.content[1]["id"], "gem_call_1");
        assert_eq!(res.content[1]["name"], "get_hod_events");
        assert_eq!(res.content[1]["input"], json!({"limit": 5}));
        assert_eq!(res.content[1]["thought_signature"], "sig_abc");
    }

    #[test]
    fn openai_body_strips_prefix_and_server_tools_and_uses_completion_tokens_for_gpt5() {
        let b = json!({
            "model": "gpt-5-mini",
            "max_tokens": 512,
            "_effort": "high",
            "system": [{"type": "text", "text": "Rules"}],
            "messages": [
                {"role": "user", "content": "hi"},
                {"role": "assistant", "content": [{"type": "tool_use", "id": "c1", "name": "f", "input": {"a": 1}}]},
                {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "c1", "content": "ok"}]}
            ],
            "tools": [
                {"type": "web_search_20260318", "name": "web_search"},
                {"name": "f", "description": "desc", "input_schema": {"type": "object", "properties": {}}}
            ]
        });
        let w = openai_body(&b, Provider::OpenAi);
        assert_eq!(w["max_completion_tokens"], 512);
        assert_eq!(w["reasoning_effort"], "high");
        assert!(w.get("max_tokens").is_none());
        assert_eq!(w["tools"].as_array().unwrap().len(), 1);
        assert_eq!(w["messages"][3]["role"], "tool");
        assert_eq!(w["messages"][3]["tool_call_id"], "c1");

        let v = openai_body(
            &json!({"model": "venice:z-ai-glm-5-3-flash", "max_tokens": 120, "messages": [{"role": "user", "content": "x"}]}),
            Provider::Venice,
        );
        assert_eq!(v["model"], "z-ai-glm-5-3-flash");
        assert!(v.get("stream_options").is_none());

        let g = openai_body(
            &json!({"model": "groq:openai/gpt-oss-120b", "max_tokens": 120, "messages": [{"role": "user", "content": "x"}]}),
            Provider::Groq,
        );
        assert_eq!(g["model"], "openai/gpt-oss-120b");
        assert_eq!(g["max_tokens"], 120);

        let g6 = openai_body(
            &json!({"model": "gpt-6.3-astra", "max_tokens": 256, "messages": [{"role": "user", "content": "x"}]}),
            Provider::OpenAi,
        );
        assert_eq!(g6["max_completion_tokens"], 256);
        assert!(g6.get("max_tokens").is_none());
    }

    #[test]
    fn gemini_body_maps_tool_results_via_id_table() {
        let b = json!({
            "model": "gemini-3.5-flash-lite",
            "system": [{"type": "text", "text": "Sys"}],
            "messages": [
                {"role": "user", "content": "check"},
                {"role": "assistant", "content": [
                    {"type": "tool_use", "id": "t9", "name": "get_books", "input": {}, "thought_signature": "sig_xyz"},
                    {"type": "tool_use", "id": "t10", "name": "get_orders", "input": {}}
                ]},
                {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "t9", "content": "{}"}]}
            ],
            "tools": [{"name": "get_books", "description": "d", "input_schema": {"type": "object", "additionalProperties": false, "properties": {}}}]
        });
        let g = gemini_body(&b);
        assert_eq!(g["systemInstruction"]["parts"][0]["text"], "Sys");
        assert_eq!(g["contents"][1]["parts"][0]["thoughtSignature"], "sig_xyz");
        assert_eq!(
            g["contents"][1]["parts"][1]["thoughtSignature"],
            "skip_thought_signature_validator"
        );
        assert_eq!(
            g["contents"][2]["parts"][0]["functionResponse"]["name"],
            "get_books"
        );
        assert!(
            g["tools"][0]["functionDeclarations"][0]["parameters"]
                .get("additionalProperties")
                .is_none()
        );
        let stripped = strip_thought_signatures(&b);
        assert!(
            stripped["messages"][1]["content"][0]
                .get("thought_signature")
                .is_none()
        );
    }

    #[test]
    fn provider_error_sanitizes_and_detects_failover() {
        let msg = provider_error_words(
            "OpenAI",
            429,
            &json!({"error": {"type": "rate_limit", "message": "too many\nrequests"}}),
        );
        assert_eq!(
            msg,
            "OpenAI API returned 429 (rate_limit): too many requests"
        );
        assert!(is_failover_error(&msg));
        assert!(is_failover_error(
            "Claude API returned 400 (invalid_request_error): Your credit balance is too low"
        ));
    }

    #[test]
    fn openai_compat_url_handles_ollama_venice_opencode_and_full_paths() {
        assert_eq!(
            openai_compat_completions_url("http://127.0.0.1:11434"),
            "http://127.0.0.1:11434/v1/chat/completions"
        );
        assert_eq!(
            openai_compat_completions_url("https://api.venice.ai/api/v1"),
            "https://api.venice.ai/api/v1/chat/completions"
        );
        assert_eq!(
            openai_compat_completions_url("http://10.0.0.5:4096/v1/"),
            "http://10.0.0.5:4096/v1/chat/completions"
        );
        assert_eq!(
            openai_compat_completions_url("https://api.venice.ai/api/v1/chat/completions"),
            "https://api.venice.ai/api/v1/chat/completions"
        );
        assert_eq!(Provider::parse("venice"), Some(Provider::Venice));
        assert_eq!(Provider::parse("opencode"), Some(Provider::Ollama));
        assert_eq!(Provider::parse("lumo"), Some(Provider::Ollama));
    }
}
