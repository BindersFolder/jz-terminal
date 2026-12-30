use std::path::Path;
use std::time::Instant;

use chrono::{DateTime, Utc};
use serde_json::Value;
use zeroize::Zeroizing;

use crate::keep;
use crate::market::{Lane, Lanes, Problem, bearer};
use crate::words::Scrub;
use crate::{BASE, Client, Req, USER_PREFERENCE_PATH};

const WORDS_MAX: usize = 300;

pub struct StreamerPrefs {
    pub socket_url: String,
    customer_id: Zeroizing<String>,
    correl_id: Zeroizing<String>,
    pub channel: String,
    pub function_id: String,
}

impl StreamerPrefs {
    pub fn with_current_token(
        &self,
        root: &Path,
        now: DateTime<Utc>,
    ) -> Result<StreamerInfo, Problem> {
        let tokens = keep::tokens(root).ok_or(Problem::NotSignedIn)?;
        if now >= tokens.refresh_until {
            return Err(Problem::Ended);
        }
        Ok(StreamerInfo {
            socket_url: self.socket_url.clone(),
            customer_id: self.customer_id.clone(),
            correl_id: self.correl_id.clone(),
            channel: self.channel.clone(),
            function_id: self.function_id.clone(),
            access_token: Zeroizing::new(tokens.access_token.clone()),
            access_until: tokens.access_until,
        })
    }
}

pub struct StreamerInfo {
    pub socket_url: String,
    pub customer_id: Zeroizing<String>,
    pub correl_id: Zeroizing<String>,
    pub channel: String,
    pub function_id: String,
    pub access_token: Zeroizing<String>,
    pub access_until: DateTime<Utc>,
}

impl StreamerInfo {
    pub fn prefs(&self) -> StreamerPrefs {
        StreamerPrefs {
            socket_url: self.socket_url.clone(),
            customer_id: self.customer_id.clone(),
            correl_id: self.correl_id.clone(),
            channel: self.channel.clone(),
            function_id: self.function_id.clone(),
        }
    }

    pub fn from_test_parts(
        socket_url: String,
        customer_id: &str,
        correl_id: &str,
        channel: &str,
        function_id: &str,
        access_token: &str,
        access_until: DateTime<Utc>,
    ) -> Self {
        Self {
            socket_url,
            customer_id: Zeroizing::new(customer_id.to_string()),
            correl_id: Zeroizing::new(correl_id.to_string()),
            channel: channel.to_string(),
            function_id: function_id.to_string(),
            access_token: Zeroizing::new(access_token.to_string()),
            access_until,
        }
    }
}

pub fn streamer_socket_url_ok(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("wss://") else {
        return false;
    };
    if rest.is_empty()
        || url
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '@' | '#' | '?' | '\\'))
    {
        return false;
    }
    let authority = rest.split('/').next().unwrap_or("");
    if authority.is_empty() || rest.contains("..") {
        return false;
    }
    let host = authority.strip_suffix(":443").unwrap_or(authority);
    if host.is_empty() || host.contains(':') {
        return false;
    }
    if !host
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
    {
        return false;
    }
    let lower = host.to_ascii_lowercase();
    if lower.starts_with('.') || lower.ends_with('.') || lower.contains("..") {
        return false;
    }
    lower == "streamer-api.schwab.com" || lower.ends_with(".schwab.com")
}

fn non_empty_field(obj: &Value, key: &str) -> Result<String, Problem> {
    obj.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .ok_or_else(|| Problem::Failed(format!("Schwab's streamer info lacked {key}")))
}

pub fn parse_streamer_info(v: &Value) -> Result<(String, String, String, String, String), Problem> {
    let entry = match v.get("streamerInfo") {
        Some(Value::Array(arr)) => arr.first(),
        Some(obj @ Value::Object(_)) => Some(obj),
        _ => None,
    }
    .ok_or_else(|| Problem::Failed("Schwab's preferences held no streamerInfo".into()))?;

    let socket_url = non_empty_field(entry, "streamerSocketUrl")?;
    if !streamer_socket_url_ok(&socket_url) {
        return Err(Problem::Failed(
            "Schwab returned an unexpected streamer address".into(),
        ));
    }
    let customer_id = non_empty_field(entry, "schwabClientCustomerId")?;
    let correl_id = non_empty_field(entry, "schwabClientCorrelId")?;
    let channel = non_empty_field(entry, "schwabClientChannel")?;
    let function_id = non_empty_field(entry, "schwabClientFunctionId")?;
    Ok((socket_url, customer_id, correl_id, channel, function_id))
}

fn scrubbed_cap(scrub: &Scrub, raw: &str) -> String {
    scrub.text(raw.trim()).chars().take(WORDS_MAX).collect()
}

pub fn fetch_streamer_info(
    root: &Path,
    client: &Client,
    lanes: &Lanes,
    now: DateTime<Utc>,
) -> Result<StreamerInfo, Problem> {
    let (auth, mut scrub) = bearer(root, now, chrono::Duration::seconds(60))?;
    let tokens = keep::tokens(root).ok_or(Problem::NotSignedIn)?;
    if now >= tokens.refresh_until {
        return Err(Problem::Ended);
    }
    let access_token = Zeroizing::new(tokens.access_token.clone());
    let access_until = tokens.access_until;
    drop(tokens);

    lanes.take(Lane::Rest, Instant::now())?;
    let resp = client
        .send(Req {
            method: "GET",
            url: format!("{BASE}{USER_PREFERENCE_PATH}"),
            authorization: auth.to_string(),
            form: None,
            json: None,
            trade: None,
        })
        .map_err(|e| Problem::Failed(scrubbed_cap(&scrub, &e)))?;
    if resp.status == 429 {
        lanes.cool(Instant::now(), now);
    }
    if !(200..300).contains(&resp.status) {
        return Err(Problem::Refused {
            status: resp.status,
            words: scrubbed_cap(&scrub, &resp.body),
        });
    }
    let v: Value = serde_json::from_str(&resp.body)
        .map_err(|_| Problem::Failed("Schwab's preferences answer was not JSON".into()))?;
    let (socket_url, customer_id, correl_id, channel, function_id) = parse_streamer_info(&v)
        .map_err(|p| match p {
            Problem::Failed(w) => Problem::Failed(scrubbed_cap(&scrub, &w)),
            other => other,
        })?;
    scrub.add(&customer_id);
    scrub.add(&correl_id);
    Ok(StreamerInfo {
        socket_url,
        customer_id: Zeroizing::new(customer_id),
        correl_id: Zeroizing::new(correl_id),
        channel,
        function_id,
        access_token,
        access_until,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth;
    use crate::fake::Fake;
    use std::sync::Arc;

    fn signed_in(fake: Arc<Fake>) -> (tempfile::TempDir, Client, Lanes) {
        let d = tempfile::tempdir().unwrap();
        keep::save_app(d.path(), "CLIENT-ID-0001", "CLIENT-SECRET-0001").unwrap();
        let c = Client::with(fake);
        auth::sign_in(
            d.path(),
            &c,
            "AUTH-CODE-0001",
            "https://127.0.0.1",
            &[],
            Utc::now(),
        )
        .unwrap();
        (d, c, Lanes::default())
    }

    #[test]
    fn socket_url_allowlist_checks_scheme_host_and_port() {
        assert!(streamer_socket_url_ok("wss://streamer-api.schwab.com/ws"));
        assert!(streamer_socket_url_ok(
            "wss://streamer-api.schwab.com:443/ws"
        ));
        assert!(streamer_socket_url_ok("wss://n9.streamer.schwab.com/ws"));
        assert!(!streamer_socket_url_ok("ws://streamer-api.schwab.com/ws"));
        assert!(!streamer_socket_url_ok(
            "https://streamer-api.schwab.com/ws"
        ));
        assert!(!streamer_socket_url_ok("wss://evil.example/ws"));
        assert!(!streamer_socket_url_ok(
            "wss://streamer-api.schwab.com.evil.example/ws"
        ));
        assert!(!streamer_socket_url_ok(
            "wss://user@streamer-api.schwab.com/ws"
        ));
        assert!(!streamer_socket_url_ok(
            "wss://streamer-api.schwab.com:8443/ws"
        ));
        assert!(!streamer_socket_url_ok(
            "wss://streamer-api.schwab.com/ws?token=abc"
        ));
        assert!(!streamer_socket_url_ok(
            "wss://streamer-api.schwab.com/../ws"
        ));
    }

    #[test]
    fn fetch_parses_streamer_info_array_and_hits_user_preference() {
        let fake = Arc::new(Fake::full());
        let (d, c, lanes) = signed_in(fake.clone());
        let now = Utc::now();
        let info = fetch_streamer_info(d.path(), &c, &lanes, now).unwrap();
        assert_eq!(info.socket_url, "wss://streamer-api.schwab.com/ws");
        assert_eq!(info.customer_id.as_str(), "CUST-ID-0001");
        assert_eq!(info.correl_id.as_str(), "CORREL-ID-0001");
        assert_eq!(info.channel, "N9");
        assert_eq!(info.function_id, "APIAPP");
        assert_eq!(info.access_token.as_str(), "ACCESS-TOKEN-VALUE-0001");
        assert_eq!(fake.count_of("GET", USER_PREFERENCE_PATH), 1);
    }

    #[test]
    fn fetch_scrubs_secrets_on_error_and_rejects_bad_socket_url() {
        let fake = Arc::new(Fake::full());
        fake.answer(
            USER_PREFERENCE_PATH,
            403,
            "denied ACCESS-TOKEN-VALUE-0001 REFRESH-TOKEN-VALUE-0001 CLIENT-SECRET-0001",
        );
        let (d, c, lanes) = signed_in(fake.clone());
        let err = fetch_streamer_info(d.path(), &c, &lanes, Utc::now())
            .err()
            .unwrap()
            .words();
        assert!(!err.contains("ACCESS-TOKEN-VALUE-0001"));
        assert!(!err.contains("REFRESH-TOKEN-VALUE-0001"));
        assert!(!err.contains("CLIENT-SECRET-0001"));

        fake.answer(
            USER_PREFERENCE_PATH,
            200,
            r#"{"streamerInfo":[{"streamerSocketUrl":"wss://evil.example/ws","schwabClientCustomerId":"C","schwabClientCorrelId":"R","schwabClientChannel":"N9","schwabClientFunctionId":"APIAPP"}]}"#,
        );
        let err = fetch_streamer_info(d.path(), &c, &lanes, Utc::now())
            .err()
            .unwrap()
            .words();
        assert!(err.contains("unexpected streamer address"));
    }
}
