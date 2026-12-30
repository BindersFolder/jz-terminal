use std::time::{Duration, Instant};

use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::{Algorithm, Argon2, Params, Version};
use chrono::{DateTime, Utc};
use store::{SessionRow, Store, stamp};

pub const COOKIE: &str = "station_session";
pub const SESSION_FOR: Duration = Duration::from_secs(7 * 24 * 3600);
pub const MIN_PASSWORD: usize = 12;
pub const FREE_TRIES: u32 = 5;
const FIRST_LOCK: Duration = Duration::from_secs(60);
const LONGEST_LOCK: Duration = Duration::from_secs(3600);
const MAX_SESSIONS: usize = 20;

fn hasher() -> Argon2<'static> {
    Argon2::new(
        Algorithm::Argon2id,
        Version::V0x13,
        Params::new(64 * 1024, 3, 1, None).expect("argon2 params"),
    )
}

pub fn random_hex(bytes: usize) -> String {
    let mut b = vec![0u8; bytes];
    getrandom::getrandom(&mut b).expect("system random source");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn hash_password(password: &str) -> anyhow::Result<String> {
    let mut salt = [0u8; 16];
    getrandom::getrandom(&mut salt).map_err(|_| anyhow::anyhow!("no random source"))?;
    let salt = SaltString::encode_b64(&salt).map_err(|_| anyhow::anyhow!("salt"))?;
    Ok(hasher()
        .hash_password(password.as_bytes(), &salt)
        .map_err(|_| anyhow::anyhow!("the password could not be hashed"))?
        .to_string())
}

pub fn verify_password(password: &str, hash: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(hash) else {
        return false;
    };
    hasher()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
}

pub fn password_problem(password: &str) -> Option<String> {
    if password.chars().count() < MIN_PASSWORD {
        return Some(format!(
            "the password needs at least {MIN_PASSWORD} characters"
        ));
    }
    if password.trim() != password {
        return Some("the password may not start or end with a space".into());
    }
    None
}

#[derive(Debug, Default)]
pub struct Tries {
    wrong: u32,
    locked_until: Option<Instant>,
}

impl Tries {
    pub fn may_try(&self, now: Instant) -> Result<(), Duration> {
        match self.locked_until {
            Some(t) if t > now => Err(t - now),
            _ => Ok(()),
        }
    }

    pub fn wrong(&mut self, now: Instant) {
        self.wrong += 1;
        if self.wrong >= FREE_TRIES {
            let doublings = (self.wrong - FREE_TRIES).min(10);
            let lock = (FIRST_LOCK * 2u32.pow(doublings)).min(LONGEST_LOCK);
            self.locked_until = Some(now + lock);
        }
    }

    pub fn right(&mut self) {
        *self = Self::default();
    }

    pub fn count(&self) -> u32 {
        self.wrong
    }
}

fn sha256_hex(b: &[u8]) -> String {
    use sha2::Digest as _;
    format!("{:x}", sha2::Sha256::digest(b))
}

pub fn token_key(token: &str) -> String {
    sha256_hex(token.as_bytes())
}

pub fn password_tie(hash: &str) -> String {
    sha256_hex(hash.as_bytes())[..16].to_string()
}

fn parse(t: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(t)
        .ok()
        .map(|t| t.with_timezone(&Utc))
}

#[derive(Debug)]
pub struct Sessions {
    floor: DateTime<Utc>,
    since: Instant,
    marked: std::sync::Mutex<DateTime<Utc>>,
}

const CLOCK_MARK: &str = "sessions_clock";
const CLOCK_EVERY: chrono::TimeDelta = chrono::TimeDelta::hours(1);

impl Sessions {
    pub fn open(store: &Store, wall: DateTime<Utc>) -> anyhow::Result<Self> {
        let seen = store.mark(CLOCK_MARK)?.as_deref().and_then(parse);
        let floor = seen.map_or(wall, |t| t.max(wall));
        let s = Self {
            floor,
            since: Instant::now(),
            marked: std::sync::Mutex::new(floor),
        };
        s.keep_clock(store, floor, true)?;
        let tie = store
            .screen_hash()?
            .map(|h| password_tie(&h))
            .unwrap_or_default();
        store.sessions_prune(&stamp(floor), &tie)?;
        Ok(s)
    }

    fn now(&self, wall: DateTime<Utc>) -> DateTime<Utc> {
        let run = chrono::Duration::from_std(self.since.elapsed()).unwrap_or_default();
        wall.max(self.floor + run)
    }

    fn keep_clock(&self, store: &Store, now: DateTime<Utc>, always: bool) -> anyhow::Result<()> {
        let mut m = self.marked.lock().unwrap_or_else(|p| p.into_inner());
        if always || now - *m >= CLOCK_EVERY {
            store.set_mark(CLOCK_MARK, Some(&stamp(now)))?;
            *m = now;
        }
        Ok(())
    }

    pub fn start(
        &self,
        store: &Store,
        wall: DateTime<Utc>,
        password_hash: &str,
    ) -> anyhow::Result<String> {
        let now = self.now(wall);
        let token = random_hex(32);
        let ends = now + chrono::Duration::from_std(SESSION_FOR)?;
        store.session_add(
            &SessionRow {
                key_hash: token_key(&token),
                started: stamp(now),
                ends: stamp(ends),
                password: password_tie(password_hash),
            },
            &stamp(now),
            MAX_SESSIONS,
        )?;
        self.keep_clock(store, now, true)?;
        Ok(token)
    }

    pub fn valid(
        &self,
        store: &Store,
        token: &str,
        wall: DateTime<Utc>,
        password_hash: &str,
    ) -> anyhow::Result<bool> {
        let key = token_key(token);
        let Some(row) = store.session(&key)? else {
            return Ok(false);
        };
        let now = self.now(wall);
        self.keep_clock(store, now, false)?;
        match (parse(&row.started), parse(&row.ends)) {
            (Some(started), Some(ends))
                if ends > now && row.password == password_tie(password_hash) =>
            {
                Ok(started <= now)
            }
            _ => {
                store.session_end(&key)?;
                Ok(false)
            }
        }
    }

    pub fn end(&self, store: &Store, token: &str) -> anyhow::Result<()> {
        store.session_end(&token_key(token))
    }

    pub fn end_all(&self, store: &Store) -> anyhow::Result<()> {
        store.sessions_end_all().map(|_| ())
    }
}

pub fn token_from_cookie(header: &str) -> Option<String> {
    header.split(';').find_map(|part| {
        let (k, v) = part.trim().split_once('=')?;
        (k == COOKIE && !v.is_empty()).then(|| v.to_string())
    })
}

pub fn session_cookie(token: &str) -> String {
    format!(
        "{COOKIE}={token}; Path=/; HttpOnly; Secure; SameSite=Strict; Max-Age={}",
        SESSION_FOR.as_secs()
    )
}

pub fn clear_cookie() -> String {
    format!("{COOKIE}=; Path=/; HttpOnly; Secure; SameSite=Strict; Max-Age=0")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hash_is_salted_and_checks_only_its_password() {
        let a = hash_password("correct horse battery").unwrap();
        let b = hash_password("correct horse battery").unwrap();
        assert_ne!(a, b, "two hashes of one password differ (salt)");
        assert!(a.starts_with("$argon2id$") && !a.contains("correct horse"));
        assert!(verify_password("correct horse battery", &a));
        assert!(!verify_password("correct horse batterY", &a));
        assert!(!verify_password("x", "not a hash"));
    }

    #[test]
    fn short_passwords_are_refused() {
        assert!(password_problem("short").is_some());
        assert!(password_problem(" twelve chars ").is_some());
        assert!(password_problem("twelve chars").is_none());
    }

    #[test]
    fn five_wrong_tries_lock_and_the_lock_doubles() {
        let now = Instant::now();
        let mut t = Tries::default();
        for _ in 0..4 {
            assert!(t.may_try(now).is_ok());
            t.wrong(now);
        }
        assert!(t.may_try(now).is_ok());
        t.wrong(now);
        let first = t.may_try(now).unwrap_err();
        assert_eq!(first, Duration::from_secs(60));
        assert!(t.may_try(now + Duration::from_secs(61)).is_ok());
        t.wrong(now);
        assert_eq!(t.may_try(now).unwrap_err(), Duration::from_secs(120));
        for _ in 0..20 {
            t.wrong(now);
        }
        assert_eq!(t.may_try(now).unwrap_err(), Duration::from_secs(3600));
        t.right();
        assert!(t.may_try(now).is_ok());
    }

    fn at(t: &str) -> DateTime<Utc> {
        parse(t).unwrap()
    }

    fn sessions(st: &Store, wall: DateTime<Utc>) -> Sessions {
        st.set_screen_hash_once("h", "t").unwrap();
        Sessions::open(st, wall).unwrap()
    }

    #[test]
    fn sessions_end_and_expire() {
        let st = Store::open_in_memory().unwrap();
        let now = at("2026-12-01T10:00:00Z");
        let s = sessions(&st, now);
        let tok = s.start(&st, now, "t1").unwrap();
        assert_eq!(tok.len(), 64);
        assert!(s.valid(&st, &tok, now, "t1").unwrap());
        assert!(
            !s.valid(&st, &tok, now, "t2").unwrap(),
            "a new password ends it"
        );
        let tok = s.start(&st, now, "t1").unwrap();
        let after = now + chrono::Duration::from_std(SESSION_FOR).unwrap();
        assert!(
            !s.valid(&st, &tok, after + chrono::Duration::seconds(1), "t1")
                .unwrap()
        );
        assert!(!s.valid(&st, "other", now, "t1").unwrap());
        let tok = s.start(&st, now, "t1").unwrap();
        s.end(&st, &tok).unwrap();
        assert!(!s.valid(&st, &tok, now, "t1").unwrap());
        assert_eq!(
            token_from_cookie(&format!("a=b; {COOKIE}={tok}")),
            None.or(Some(tok.clone()))
        );
        assert!(session_cookie(&tok).contains("HttpOnly; Secure; SameSite=Strict"));
    }

    #[test]
    fn a_session_survives_a_restart_on_the_same_store_and_an_ended_one_does_not() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("station.db");
        let t0 = at("2026-12-01T10:00:00Z");
        let (kept, ended) = {
            let st = Store::open(&path).unwrap();
            let s = sessions(&st, t0);
            let kept = s.start(&st, t0, "h").unwrap();
            let ended = s.start(&st, t0, "h").unwrap();
            s.end(&st, &ended).unwrap();
            (kept, ended)
        };
        let st = Store::open(&path).unwrap();
        let later = t0 + chrono::Duration::days(6);
        let s = sessions(&st, later);
        assert!(s.valid(&st, &kept, later, "h").unwrap());
        assert!(!s.valid(&st, &ended, later, "h").unwrap());
        let st = Store::open(&path).unwrap();
        let past = t0 + chrono::Duration::days(7) + chrono::Duration::seconds(1);
        let s = sessions(&st, past);
        assert!(!s.valid(&st, &kept, past, "h").unwrap());
        assert_eq!(st.session(&token_key(&kept)).unwrap(), None, "removed");
    }

    #[test]
    fn a_clock_set_back_does_not_revive_an_ended_session() {
        let st = Store::open_in_memory().unwrap();
        let t0 = at("2026-12-01T10:00:00Z");
        let s = sessions(&st, t0);
        let a = s.start(&st, t0, "h").unwrap();
        let b = s.start(&st, t0, "h").unwrap();
        let past = t0 + chrono::Duration::days(8);
        assert!(!s.valid(&st, &a, past, "h").unwrap());
        assert!(!s.valid(&st, &a, t0, "h").unwrap(), "its row is gone");
        let s = sessions(&st, t0);
        assert!(!s.valid(&st, &b, t0, "h").unwrap());
        assert_eq!(st.session(&token_key(&b)).unwrap(), None);
        let c = s.start(&st, t0, "h").unwrap();
        assert!(
            s.valid(&st, &c, t0 - chrono::Duration::days(30), "h")
                .unwrap()
        );
        let s2 = sessions(&st, past + chrono::Duration::days(8));
        assert!(!s2.valid(&st, &c, t0, "h").unwrap());
    }

    #[test]
    fn at_most_twenty_sessions_the_oldest_dropped() {
        let st = Store::open_in_memory().unwrap();
        let t0 = at("2026-12-01T10:00:00Z");
        let s = sessions(&st, t0);
        let toks: Vec<String> = (0..MAX_SESSIONS + 1)
            .map(|i| {
                s.start(&st, t0 + chrono::Duration::seconds(i as i64), "h")
                    .unwrap()
            })
            .collect();
        let now = t0 + chrono::Duration::minutes(1);
        assert!(!s.valid(&st, &toks[0], now, "h").unwrap());
        for t in &toks[1..] {
            assert!(s.valid(&st, t, now, "h").unwrap());
        }
        s.end_all(&st).unwrap();
        for t in &toks {
            assert!(!s.valid(&st, t, now, "h").unwrap());
        }
    }

    #[test]
    fn a_copy_of_the_store_holds_no_token() {
        let st = Store::open_in_memory().unwrap();
        let t0 = at("2026-12-01T10:00:00Z");
        let s = sessions(&st, t0);
        let tok = s.start(&st, t0, "$argon2id$v=19$whole").unwrap();
        let rows = st
            .query_json("SELECT key, value, created_at FROM screen_marks", &[])
            .unwrap();
        let all = format!("{rows:?}");
        assert!(all.contains(&token_key(&tok)));
        assert!(!all.contains(&tok), "the token is not kept");
        assert!(!all.contains("$argon2id$"), "nor the password's hash");
        assert!(
            !s.valid(&st, &token_key(&tok), t0, "$argon2id$v=19$whole")
                .unwrap()
        );
    }
}
