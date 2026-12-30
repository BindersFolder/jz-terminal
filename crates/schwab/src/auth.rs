use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use base64::Engine as _;
use chrono::{DateTime, Utc};
use serde_json::Value;
use zeroize::Zeroizing;

use crate::keep::{self, App, Tokens};
use crate::words::{Scrub, decode, encode};
use crate::{AUTHORIZE_PATH, BASE, Client, Req, TOKEN_PATH};

pub const STATE_FOR: Duration = Duration::from_secs(600);
pub const REFRESH_FOR: chrono::Duration = chrono::Duration::days(7);
const STATES_KEPT: usize = 5;

struct Handed {
    state: Zeroizing<String>,
    at: Instant,
    callback: String,
    session: Zeroizing<String>,
}

#[derive(Default)]
pub struct Pending(Mutex<Vec<Handed>>);

impl Pending {
    pub fn mint(
        &self,
        callback: &str,
        session: &str,
        now: Instant,
    ) -> Result<Zeroizing<String>, String> {
        let mut b = [0u8; 32];
        getrandom::getrandom(&mut b).map_err(|_| "no random value could be made".to_string())?;
        let s = Zeroizing::new(b.iter().map(|x| format!("{x:02x}")).collect::<String>());
        let mut v = self.0.lock().expect("pending");
        v.retain(|h| now.duration_since(h.at) < STATE_FOR);
        while v.len() >= STATES_KEPT {
            v.remove(0);
        }
        v.push(Handed {
            state: s.clone(),
            at: now,
            callback: callback.to_string(),
            session: Zeroizing::new(session.to_string()),
        });
        Ok(s)
    }

    pub fn take(&self, state: &str, session: &str, now: Instant) -> Option<String> {
        let mut v = self.0.lock().expect("pending");
        let mut found = None;
        let mut keep = Vec::new();
        for h in v.drain(..) {
            if same(h.state.as_bytes(), state.as_bytes()) {
                if now.duration_since(h.at) < STATE_FOR
                    && same(h.session.as_bytes(), session.as_bytes())
                {
                    found = Some(h.callback);
                }
            } else {
                keep.push(h);
            }
        }
        *v = keep;
        found
    }
}

pub(crate) fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

pub fn sign_in_address(app: &App, callback: &str, state: &str) -> String {
    format!(
        "{BASE}{AUTHORIZE_PATH}?client_id={}&redirect_uri={}&response_type=code&state={}",
        encode(&app.id),
        encode(callback),
        encode(state)
    )
}

pub enum Back {
    Code {
        code: Zeroizing<String>,
        state: Zeroizing<String>,
        session: Option<Zeroizing<String>>,
    },
    Refused {
        words: String,
        state: Option<Zeroizing<String>>,
    },
}

pub const WORDS_MAX: usize = 300;

fn capped(t: &str) -> String {
    let mut out: String = t.chars().take(WORDS_MAX).collect();
    if t.chars().count() > WORDS_MAX {
        out.push('…');
    }
    out
}

pub fn read_back(address: &str) -> Result<Back, String> {
    let a = address.trim();
    let q = match a.find('?') {
        Some(i) => &a[i + 1..],
        None => return Err("that address holds no answer from Schwab (nothing after ?)".into()),
    };
    let q = q.split('#').next().unwrap_or("");
    let (mut code, mut state, mut session, mut error, mut why) = (None, None, None, None, None);
    for part in q.split('&') {
        let (k, v) = part.split_once('=').unwrap_or((part, ""));
        let v = Zeroizing::new(decode(v).ok_or("that address could not be read")?);
        match k {
            "code" => code = Some(v),
            "state" => state = Some(v),
            "session" => session = Some(v),
            "error" => error = Some(v),
            "error_description" => why = Some(v),
            _ => {}
        }
    }
    let mut scrub = Scrub::new();
    for s in [&code, &state, &session].into_iter().flatten() {
        scrub.add(s);
    }
    if let Some(e) = error {
        let words = match why {
            Some(w) => format!("{}: {}", e.as_str(), w.as_str()),
            None => e.to_string(),
        };
        return Ok(Back::Refused {
            words: capped(&scrub.text(&words)),
            state,
        });
    }
    match (code, state) {
        (Some(code), Some(state)) if !code.is_empty() => Ok(Back::Code {
            code,
            state,
            session,
        }),
        (Some(_), None) => {
            Err("Schwab's answer came back without the state value; sign in again".into())
        }
        _ => Err("that address holds no code from Schwab".into()),
    }
}

pub fn from_callback(address: &str, callback: &str) -> bool {
    let a = address.trim();
    if !a.contains("://") {
        return true;
    }
    let base = a.split(['?', '#']).next().unwrap_or("");
    base.trim_end_matches('/') == callback.trim_end_matches('/')
}

#[derive(Debug, Clone)]
pub struct Refused {
    pub status: Option<u16>,
    pub text: String,
}

pub const WEEK_ENDED: &str = "the weekly sign-in has ended";

impl Refused {
    pub fn ended(&self) -> bool {
        if self.status == Some(401) && self.text == WEEK_ENDED {
            return true;
        }
        let t = self.text.to_ascii_lowercase();
        matches!(self.status, Some(400 | 401))
            && ["invalid_grant", "refresh_token", "refresh token"]
                .iter()
                .any(|w| t.contains(w))
    }
    pub fn words(&self) -> String {
        match self.status {
            Some(s) => format!("Schwab answered {s}: {}", self.text),
            None => self.text.clone(),
        }
    }
}

fn basic(app: &App) -> String {
    let raw = Zeroizing::new(format!("{}:{}", app.id.as_str(), app.secret.as_str()));
    format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(raw.as_bytes())
    )
}

fn token_post(
    client: &Client,
    app: &App,
    form: Vec<(&'static str, String)>,
    scrub: &Scrub,
) -> Result<Value, Refused> {
    let r = client
        .send(Req {
            method: "POST",
            url: format!("{BASE}{TOKEN_PATH}"),
            authorization: basic(app),
            form: Some(form),
            json: None,
            trade: None,
        })
        .map_err(|e| Refused {
            status: None,
            text: scrub.text(&e),
        })?;
    if !(200..300).contains(&r.status) {
        return Err(Refused {
            status: Some(r.status),
            text: capped(&scrub.text(r.body.trim())),
        });
    }
    serde_json::from_str(&r.body).map_err(|_| Refused {
        status: Some(r.status),
        text: "Schwab's answer was not JSON".into(),
    })
}

fn scrub_for(app: &App) -> Scrub {
    let mut s = Scrub::new();
    s.add(&app.id);
    s.add(&app.secret);
    s
}

fn tokens_from(
    v: &Value,
    now: DateTime<Utc>,
    refresh_until: DateTime<Utc>,
    signed_in_at: DateTime<Utc>,
    old_refresh: Option<&str>,
) -> Result<Tokens, Refused> {
    let access = v["access_token"].as_str().filter(|s| !s.is_empty());
    let refresh = v["refresh_token"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or(old_refresh);
    let (Some(access), Some(refresh)) = (access, refresh) else {
        return Err(Refused {
            status: None,
            text: "Schwab's answer held no tokens".into(),
        });
    };
    let secs = v["expires_in"].as_i64().unwrap_or(1800).clamp(60, 7200);
    Ok(Tokens {
        access_token: access.into(),
        refresh_token: refresh.into(),
        access_until: now + chrono::Duration::seconds(secs),
        refresh_until,
        signed_in_at,
    })
}

pub fn sign_in(
    root: &Path,
    client: &Client,
    code: &str,
    callback: &str,
    extra: &[&str],
    now: DateTime<Utc>,
) -> Result<Tokens, Refused> {
    let _held = keep::hold(root).map_err(|text| Refused { status: None, text })?;
    let app = keep::app(root).ok_or(Refused {
        status: None,
        text: "the Client ID and Client Secret are not saved".into(),
    })?;
    let mut scrub = scrub_for(&app);
    scrub.add(code);
    for e in extra {
        scrub.add(e);
    }
    let v = token_post(
        client,
        &app,
        vec![
            ("grant_type", "authorization_code".into()),
            ("code", code.into()),
            ("redirect_uri", callback.into()),
        ],
        &scrub,
    )?;
    let t = tokens_from(&v, now, now + REFRESH_FOR, now, None)?;
    keep::save_tokens(root, &t).map_err(|text| Refused { status: None, text })?;
    let m = keep::Marks {
        helper: crate::helper::signed_in(root, &t, now).err(),
        ..keep::Marks::fresh(root)
    };
    let _ = keep::save_marks(root, &m);
    Ok(t)
}

pub fn renew(root: &Path, client: &Client, now: DateTime<Utc>) -> Result<Tokens, Refused> {
    renew_unless(root, client, now, None)
}

pub fn renew_from(
    root: &Path,
    client: &Client,
    now: DateTime<Utc>,
    seen: DateTime<Utc>,
) -> Result<Tokens, Refused> {
    renew_unless(root, client, now, Some(seen))
}

fn renew_unless(
    root: &Path,
    client: &Client,
    now: DateTime<Utc>,
    seen: Option<DateTime<Utc>>,
) -> Result<Tokens, Refused> {
    let _held = keep::hold(root).map_err(|text| Refused { status: None, text })?;
    let app = keep::app(root).ok_or(Refused {
        status: None,
        text: "the Client ID and Client Secret are not saved".into(),
    })?;
    let old = keep::tokens(root).ok_or(Refused {
        status: None,
        text: "not signed in".into(),
    })?;
    if seen.is_some_and(|s| old.access_until > s) {
        return Ok(old);
    }
    if now >= old.refresh_until {
        return Err(Refused {
            status: Some(401),
            text: WEEK_ENDED.into(),
        });
    }
    let mut scrub = scrub_for(&app);
    scrub.add(&old.refresh_token);
    scrub.add(&old.access_token);
    let v = token_post(
        client,
        &app,
        vec![
            ("grant_type", "refresh_token".into()),
            ("refresh_token", old.refresh_token.clone()),
        ],
        &scrub,
    )?;
    let t = tokens_from(
        &v,
        now,
        old.refresh_until,
        old.signed_in_at,
        Some(&old.refresh_token),
    )?;
    keep::save_tokens(root, &t).map_err(|text| Refused { status: None, text })?;
    let mut m = keep::marks(root);
    let mut helper = crate::helper::write_token(root, &t, now).err();
    if helper.is_none() && now - t.signed_in_at < crate::helper::MAX_AGE {
        helper = crate::helper::mark_restart(root).err();
    }
    if m.helper != helper {
        m.helper = helper;
        let _ = keep::save_marks(root, &m);
    }
    Ok(t)
}

pub const DUE: chrono::Duration = chrono::Duration::minutes(5);
pub const HELPER_WAIT: Duration = Duration::from_secs(5);
pub const TRY_EVERY: chrono::Duration = chrono::Duration::minutes(1);
pub const RETRY_AFTER: chrono::Duration = chrono::Duration::minutes(5);
pub const REFUSED_FOR: chrono::Duration = chrono::Duration::hours(1);

pub struct Fresh<'a> {
    pub nudge: Option<&'a dyn Fn() -> bool>,
    pub wait: Duration,
    pub helper_refused: bool,
    pub retry: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Kept {
    NotSignedIn,
    Fresh,
    Held(Option<String>),
    ByHelper,
    Renewed,
    Failed(String),
    Ended(String),
}

const READS_STOP: chrono::Duration = chrono::Duration::seconds(60);

fn once_past_end(root: &Path, access_until: DateTime<Utc>) -> bool {
    static TRIED: std::sync::Mutex<Vec<(std::path::PathBuf, DateTime<Utc>)>> =
        std::sync::Mutex::new(Vec::new());
    let mut g = TRIED.lock().expect("tried");
    if g.iter().any(|(r, a)| r == root && *a == access_until) {
        return false;
    }
    g.retain(|(r, _)| r != root);
    g.push((root.to_path_buf(), access_until));
    true
}

fn clear_failure(root: &Path) {
    let mut m = keep::marks(root);
    if m.renew_failed.is_some() || m.renew_refused_since.is_some() || m.renew_told {
        m.renew_failed = None;
        m.renew_failed_at = None;
        m.renew_refused_since = None;
        m.renew_told = false;
        let _ = keep::save_marks(root, &m);
    }
}

pub fn keep_fresh(root: &Path, client: &Client, now: DateTime<Utc>, f: &Fresh) -> Kept {
    let Some(t) = keep::tokens(root) else {
        return Kept::NotSignedIn;
    };
    if now >= t.refresh_until {
        return Kept::Ended("the weekly sign-in ended".into());
    }
    crate::helper::adopt(root);
    let Some(t) = keep::tokens(root) else {
        return Kept::NotSignedIn;
    };
    let mut m = keep::marks(root);
    let due = t.access_until - now < DUE;
    if !(due || f.helper_refused || (f.retry && m.renew_failed.is_some())) {
        return Kept::Fresh;
    }
    let held = (!f.retry
        && m.renew_failed.is_some()
        && m.renew_failed_at.is_some_and(|a| now - a < RETRY_AFTER))
        || m.renew_tried_at
            .is_some_and(|a| now >= a && now - a < TRY_EVERY);
    if held
        && !(t.access_until - now < READS_STOP
            && m.renew_failed.is_some()
            && m.renew_refused_since.is_none()
            && once_past_end(root, t.access_until))
    {
        return Kept::Held(m.renew_failed);
    }
    m.renew_tried_at = Some(now);
    let _ = keep::save_marks(root, &m);
    let seen = t.access_until;
    drop(t);
    if due
        && !f.helper_refused
        && let Some(nudge) = f.nudge
        && nudge()
    {
        let until = Instant::now() + f.wait;
        loop {
            crate::helper::adopt(root);
            if keep::tokens(root).is_some_and(|t| t.access_until - now >= DUE) {
                clear_failure(root);
                return Kept::ByHelper;
            }
            if Instant::now() >= until {
                break;
            }
            std::thread::sleep(Duration::from_millis(250).min(f.wait));
        }
    }
    let seen = keep::tokens(root).map_or(seen, |t| t.access_until.max(seen));
    let e = match renew_from(root, client, now, seen) {
        Ok(_) => {
            clear_failure(root);
            return Kept::Renewed;
        }
        Err(e) if e.ended() => return Kept::Ended(e.words()),
        Err(e) => e,
    };
    let words = e.words();
    let mut m = keep::marks(root);
    if matches!(e.status, Some(400 | 401)) {
        let since = *m.renew_refused_since.get_or_insert(now);
        if now - since >= REFUSED_FOR {
            return Kept::Ended(format!(
                "Schwab refused every renewal for an hour: {}",
                words.chars().take(200).collect::<String>()
            ));
        }
    } else {
        m.renew_refused_since = None;
    }
    m.renew_failed = Some(words.clone());
    m.renew_failed_at = Some(now);
    let _ = keep::save_marks(root, &m);
    Kept::Failed(words)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_state_is_used_once_and_only_while_fresh() {
        let p = Pending::default();
        let t0 = Instant::now();
        let s = p.mint("https://127.0.0.1", "SESSION-A", t0).unwrap();
        assert_eq!(s.len(), 64);
        assert!(p.take("nope", "SESSION-A", t0).is_none());
        assert_eq!(
            p.take(&s, "SESSION-A", t0).as_deref(),
            Some("https://127.0.0.1")
        );
        assert!(p.take(&s, "SESSION-A", t0).is_none(), "single use");
        let s2 = p.mint("x", "SESSION-A", t0).unwrap();
        assert!(
            p.take(&s2, "SESSION-A", t0 + STATE_FOR + Duration::from_secs(1))
                .is_none()
        );
        let s3 = p.mint("x", "SESSION-A", t0).unwrap();
        assert!(p.take(&s3, "SESSION-B", t0).is_none());
        assert!(p.take(&s3, "SESSION-A", t0).is_none());
    }

    #[test]
    fn the_way_home_is_read_from_a_whole_address_or_its_query() {
        for a in [
            "https://127.0.0.1/?code=C0.abc%40&session=S-1&state=ST",
            "?code=C0.abc%40&state=ST",
        ] {
            match read_back(a).unwrap() {
                Back::Code { code, state, .. } => {
                    assert_eq!(code.as_str(), "C0.abc@");
                    assert_eq!(state.as_str(), "ST");
                }
                Back::Refused { .. } => panic!(),
            }
        }
        assert!(read_back("https://127.0.0.1/").is_err());
        assert!(read_back("https://127.0.0.1/?code=C0").is_err());
        match read_back(
            "https://127.0.0.1/?error=access_denied&error_description=The+user+said+no&state=ST",
        )
        .unwrap()
        {
            Back::Refused { words, state } => {
                assert_eq!(words, "access_denied: The user said no");
                assert_eq!(state.as_deref().map(String::as_str), Some("ST"));
            }
            _ => panic!(),
        }
        let long = format!("?error=x&error_description={}", "a+".repeat(2000));
        match read_back(&long).unwrap() {
            Back::Refused { words, state } => {
                assert!(words.chars().count() <= WORDS_MAX + 1, "{}", words.len());
                assert!(state.is_none());
            }
            _ => panic!(),
        }
        assert!(from_callback(
            "https://127.0.0.1/?code=x",
            "https://127.0.0.1"
        ));
        assert!(!from_callback(
            "https://example.com/?code=x",
            "https://127.0.0.1"
        ));
        assert!(from_callback("?code=x", "https://127.0.0.1"));
    }

    use crate::fake::Fake;
    use std::sync::Arc;

    fn kept(left: chrono::Duration) -> (tempfile::TempDir, Arc<Fake>, Client, DateTime<Utc>) {
        let d = tempfile::tempdir().unwrap();
        keep::save_app(d.path(), "CLIENT-ID-0001", "CLIENT-SECRET-0001").unwrap();
        let now = Utc::now();
        let t = Tokens {
            access_token: "ACCESS-TOKEN-VALUE-0000".into(),
            refresh_token: "REFRESH-TOKEN-VALUE-0001".into(),
            access_until: now + left,
            refresh_until: now + chrono::Duration::days(6),
            signed_in_at: now - chrono::Duration::days(1),
        };
        keep::save_tokens(d.path(), &t).unwrap();
        crate::helper::write_token(d.path(), &t, now).unwrap();
        let fake = Arc::new(Fake::full());
        let c = Client::with(fake.clone());
        (d, fake, c, now)
    }

    fn posts(f: &Fake) -> usize {
        f.sent
            .lock()
            .unwrap()
            .iter()
            .filter(|s| s.0 == "POST")
            .count()
    }

    fn helper_renews(root: &Path, now: DateTime<Utc>) {
        let mut t = keep::tokens(root).unwrap();
        t.access_token = "ACCESS-TOKEN-BY-HELPER".into();
        t.access_until = now + chrono::Duration::minutes(30);
        crate::helper::write_token(root, &t, now).unwrap();
    }

    fn ask(nudge: Option<&dyn Fn() -> bool>) -> Fresh<'_> {
        Fresh {
            nudge,
            wait: Duration::from_millis(400),
            helper_refused: false,
            retry: false,
        }
    }

    #[test]
    fn an_idle_sign_in_is_renewed_before_its_access_token_ends() {
        let (d, fake, c, now) = kept(chrono::Duration::minutes(6));
        assert_eq!(keep_fresh(d.path(), &c, now, &ask(None)), Kept::Fresh);
        assert_eq!(posts(&fake), 0);
        let later = now + chrono::Duration::minutes(2);
        assert_eq!(keep_fresh(d.path(), &c, later, &ask(None)), Kept::Renewed);
        assert_eq!(posts(&fake), 1);
        let t = keep::tokens(d.path()).unwrap();
        assert!(t.access_until - later > chrono::Duration::minutes(29));
        assert!(
            crate::helper::dir(d.path())
                .join(crate::helper::RESTART)
                .exists()
        );
    }

    #[test]
    fn a_helper_that_answers_but_never_renews_is_nudged_then_the_terminal_renews() {
        let (d, fake, c, now) = kept(chrono::Duration::minutes(4));
        let nudged = std::cell::Cell::new(0);
        let nudge = || {
            nudged.set(nudged.get() + 1);
            true
        };
        let t0 = Instant::now();
        assert_eq!(
            keep_fresh(d.path(), &c, now, &ask(Some(&nudge))),
            Kept::Renewed
        );
        assert!(t0.elapsed() >= Duration::from_millis(400), "it waited");
        assert!(
            t0.elapsed() < Duration::from_secs(3),
            "seconds, not minutes"
        );
        assert_eq!(nudged.get(), 1);
        assert_eq!(posts(&fake), 1);
        let file: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(crate::helper::dir(d.path()).join(crate::helper::TOKEN))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(file["token"]["access_token"], "ACCESS-TOKEN-VALUE-0001");
        assert!(
            crate::helper::dir(d.path())
                .join(crate::helper::RESTART)
                .exists()
        );
    }

    #[test]
    fn a_helper_that_renews_when_nudged_is_left_to_it() {
        let (d, fake, c, now) = kept(chrono::Duration::minutes(4));
        let root = d.path().to_path_buf();
        let nudge = || {
            helper_renews(&root, now);
            true
        };
        assert_eq!(
            keep_fresh(d.path(), &c, now, &ask(Some(&nudge))),
            Kept::ByHelper
        );
        assert_eq!(posts(&fake), 0);
        assert_eq!(
            keep::tokens(d.path()).unwrap().access_token,
            "ACCESS-TOKEN-BY-HELPER"
        );
    }

    #[test]
    fn a_helper_that_renews_late_finds_the_terminal_renewed_and_is_taken_later() {
        let (d, fake, c, now) = kept(chrono::Duration::minutes(4));
        let nudge = || true;
        assert_eq!(
            keep_fresh(d.path(), &c, now, &ask(Some(&nudge))),
            Kept::Renewed
        );
        assert_eq!(posts(&fake), 1);
        helper_renews(d.path(), now + chrono::Duration::minutes(1));
        let next = now + chrono::Duration::minutes(2);
        assert_eq!(keep_fresh(d.path(), &c, next, &ask(None)), Kept::Fresh);
        assert_eq!(
            keep::tokens(d.path()).unwrap().access_token,
            "ACCESS-TOKEN-BY-HELPER"
        );
        assert_eq!(posts(&fake), 1);
    }

    #[test]
    fn a_helper_that_is_down_is_not_waited_for() {
        let (d, fake, c, now) = kept(chrono::Duration::seconds(20));
        let nudge = || false;
        let f = Fresh {
            wait: Duration::from_secs(30),
            ..ask(Some(&nudge))
        };
        let t0 = Instant::now();
        assert_eq!(keep_fresh(d.path(), &c, now, &f), Kept::Renewed);
        assert!(t0.elapsed() < f.wait, "{:?}", t0.elapsed());
        assert_eq!(posts(&fake), 1);
    }

    #[test]
    fn two_owners_at_once_renew_once() {
        let (d, fake, c, now) = kept(chrono::Duration::minutes(3));
        let seen = keep::tokens(d.path()).unwrap().access_until;
        renew_from(d.path(), &c, now, seen).unwrap();
        renew_from(d.path(), &c, now, seen).unwrap();
        assert_eq!(posts(&fake), 1);
        let (d, fake, c, now) = kept(chrono::Duration::minutes(3));
        let seen = keep::tokens(d.path()).unwrap().access_until;
        let root = d.path().to_path_buf();
        let hs: Vec<_> = (0..2)
            .map(|_| {
                let (root, c) = (root.clone(), c.clone());
                std::thread::spawn(move || renew_from(&root, &c, now, seen).unwrap())
            })
            .collect();
        for h in hs {
            h.join().unwrap();
        }
        assert_eq!(posts(&fake), 1);
    }

    #[test]
    fn at_most_one_try_a_minute_and_a_failure_waits_five() {
        let (d, fake, c, now) = kept(chrono::Duration::minutes(3));
        fake.answer(crate::TOKEN_PATH, 503, "Service Unavailable");
        assert!(matches!(
            keep_fresh(d.path(), &c, now, &ask(None)),
            Kept::Failed(w) if w.contains("503")
        ));
        for s in [1, 30, 59, 61, 120] {
            let at = now + chrono::Duration::seconds(s);
            assert!(
                matches!(
                    keep_fresh(d.path(), &c, at, &ask(None)),
                    Kept::Held(Some(_))
                ),
                "{s}"
            );
        }
        assert_eq!(posts(&fake), 1);
        fake.answer(
            crate::TOKEN_PATH,
            200,
            r#"{"expires_in":1800,"access_token":"ACCESS-TOKEN-VALUE-0002"}"#,
        );
        let at = now + chrono::Duration::minutes(5);
        assert_eq!(keep_fresh(d.path(), &c, at, &ask(None)), Kept::Renewed);
        assert_eq!(posts(&fake), 2);
        let m = keep::marks(d.path());
        assert!(m.renew_failed.is_none() && !m.renew_told);
        let mut t = keep::tokens(d.path()).unwrap();
        t.access_until = at + chrono::Duration::seconds(30);
        keep::save_tokens(d.path(), &t).unwrap();
        crate::helper::write_token(d.path(), &t, at).unwrap();
        let soon = at + chrono::Duration::seconds(20);
        assert_eq!(keep_fresh(d.path(), &c, soon, &ask(None)), Kept::Held(None));
        assert_eq!(posts(&fake), 2);
    }

    #[test]
    fn a_token_at_its_end_after_a_failed_try_is_tried_once_more_inside_the_bounds() {
        let (d, fake, c, now) = kept(chrono::Duration::minutes(4));
        fake.answer(crate::TOKEN_PATH, 503, "Service Unavailable");
        assert!(matches!(
            keep_fresh(d.path(), &c, now, &ask(None)),
            Kept::Failed(_)
        ));
        let at = now + chrono::Duration::seconds(90);
        assert!(matches!(
            keep_fresh(d.path(), &c, at, &ask(None)),
            Kept::Held(_)
        ));
        assert_eq!(posts(&fake), 1);
        let at = now + chrono::Duration::seconds(210);
        assert!(matches!(
            keep_fresh(d.path(), &c, at, &ask(None)),
            Kept::Failed(_)
        ));
        assert_eq!(posts(&fake), 2);
        for s in [211, 240, 300, 400] {
            let at = now + chrono::Duration::seconds(s);
            assert!(
                matches!(keep_fresh(d.path(), &c, at, &ask(None)), Kept::Held(_)),
                "{s}"
            );
        }
        assert_eq!(posts(&fake), 2);
        let (d, fake, c, now) = kept(chrono::Duration::seconds(30));
        fake.answer(crate::TOKEN_PATH, 503, "Service Unavailable");
        let before = || {
            let mut m = keep::marks(d.path());
            m.renew_failed = Some("Schwab answered 503".into());
            m.renew_failed_at = Some(now - chrono::Duration::minutes(1));
            m.renew_tried_at = Some(now - chrono::Duration::seconds(30));
            keep::save_marks(d.path(), &m).unwrap();
        };
        before();
        assert!(matches!(
            keep_fresh(d.path(), &c, now, &ask(None)),
            Kept::Failed(_)
        ));
        before();
        assert!(matches!(
            keep_fresh(d.path(), &c, now, &ask(None)),
            Kept::Held(_)
        ));
        assert_eq!(posts(&fake), 1);
    }

    #[test]
    fn a_400_or_401_refusal_is_never_tried_again_inside_the_bounds() {
        let (d, fake, c, now) = kept(chrono::Duration::minutes(4));
        fake.answer(crate::TOKEN_PATH, 401, r#"{"error":"unauthorized"}"#);
        assert!(matches!(
            keep_fresh(d.path(), &c, now, &ask(None)),
            Kept::Failed(_)
        ));
        let at = now + chrono::Duration::seconds(210);
        assert!(matches!(
            keep_fresh(d.path(), &c, at, &ask(None)),
            Kept::Held(_)
        ));
        assert_eq!(posts(&fake), 1);
    }

    #[test]
    fn a_refused_renewal_ends_the_sign_in_by_the_same_rules() {
        let (d, fake, c, now) = kept(chrono::Duration::minutes(3));
        fake.answer(
            crate::TOKEN_PATH,
            400,
            r#"{"error":"invalid_grant","error_description":"bad refresh token"}"#,
        );
        assert!(matches!(
            keep_fresh(d.path(), &c, now, &ask(None)),
            Kept::Ended(w) if w.contains("invalid_grant")
        ));
        let (d, fake, c, now) = kept(chrono::Duration::minutes(3));
        fake.answer(crate::TOKEN_PATH, 401, "Unauthorized");
        for m in [0, 5, 10, 30, 59] {
            let at = now + chrono::Duration::minutes(m);
            assert!(
                matches!(keep_fresh(d.path(), &c, at, &ask(None)), Kept::Failed(_)),
                "minute {m}"
            );
        }
        let at = now + chrono::Duration::minutes(65);
        assert!(matches!(
            keep_fresh(d.path(), &c, at, &ask(None)),
            Kept::Ended(w) if w.contains("for an hour")
        ));
        let (d, fake, c, _) = kept(chrono::Duration::minutes(3));
        let end = keep::tokens(d.path()).unwrap().refresh_until;
        assert!(matches!(
            keep_fresh(d.path(), &c, end, &ask(None)),
            Kept::Ended(_)
        ));
        assert_eq!(posts(&fake), 0);
    }

    #[test]
    fn test_tries_a_failed_renewal_again_at_once_and_a_refused_helper_token_is_renewed_here() {
        let (d, fake, c, now) = kept(chrono::Duration::minutes(20));
        let mut m = keep::marks(d.path());
        m.renew_failed = Some("Schwab answered 503: Service Unavailable".into());
        m.renew_failed_at = Some(now);
        keep::save_marks(d.path(), &m).unwrap();
        assert!(matches!(
            keep_fresh(d.path(), &c, now, &ask(None)),
            Kept::Fresh
        ));
        let retry = Fresh {
            retry: true,
            ..ask(None)
        };
        assert_eq!(keep_fresh(d.path(), &c, now, &retry), Kept::Renewed);
        assert_eq!(posts(&fake), 1);
        let nudge = || -> bool { panic!("not nudged") };
        let refused = Fresh {
            helper_refused: true,
            ..ask(Some(&nudge))
        };
        let later = now + chrono::Duration::minutes(2);
        assert_eq!(keep_fresh(d.path(), &c, later, &refused), Kept::Renewed);
        assert_eq!(posts(&fake), 2);
    }

    #[test]
    fn the_sign_in_address_carries_the_callback_and_state_encoded() {
        let app = App {
            id: Zeroizing::new("ID1".into()),
            secret: Zeroizing::new("S".into()),
        };
        let a = sign_in_address(&app, "https://127.0.0.1", "ab");
        assert_eq!(
            a,
            "https://api.schwabapi.com/v1/oauth/authorize?client_id=ID1&redirect_uri=https%3A%2F%2F127.0.0.1&response_type=code&state=ab"
        );
    }
}
