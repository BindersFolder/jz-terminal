use std::collections::BTreeMap;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde_json::{Value, json};
use zeroize::Zeroizing;

pub mod chart;
pub mod demo_check;
pub mod door;
#[cfg(test)]
mod door_tests;
#[cfg(any(test, feature = "fake"))]
pub mod fake;
pub mod feed;
pub mod limits;
pub mod market;
pub mod names;
pub mod pace;
pub mod perps;
pub mod reader;
pub mod state;
pub mod stops;

pub const DIR: &str = "kalshi";
const PREFIX: &str = "/trade-api/v2";
const SITE_MARK: &str = "kalshi_site";
const TEST_MARK: &str = "kalshi_test";

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Site {
    Demo,
    Live,
}

#[cfg(all(feature = "fake", not(debug_assertions)))]
compile_error!("the fake feature is for tests: a release build must reach Kalshi");

impl Site {
    #[cfg(not(any(test, feature = "fake")))]
    fn base_at(self, _root: &Path) -> String {
        match self {
            Site::Demo => "https://external-api.demo.kalshi.co/trade-api/v2",
            Site::Live => "https://api.elections.kalshi.com/trade-api/v2",
        }
        .into()
    }
    #[cfg(any(test, feature = "fake"))]
    fn base_at(self, root: &Path) -> String {
        fake::base_at(root)
    }
    #[cfg(not(any(test, feature = "fake")))]
    fn margin_base_at(self, root: &Path) -> String {
        match self {
            Site::Demo => self.base_at(root),
            Site::Live => "https://external-api.kalshi.com/trade-api/v2".into(),
        }
    }
    #[cfg(any(test, feature = "fake"))]
    fn margin_base_at(self, root: &Path) -> String {
        fake::base_at(root)
    }
    pub fn word(self) -> &'static str {
        match self {
            Site::Demo => "Demo",
            Site::Live => "Live",
        }
    }
    pub fn dir(self) -> &'static str {
        match self {
            Site::Demo => "demo",
            Site::Live => "live",
        }
    }
    pub fn parse(s: &str) -> Option<Site> {
        match s.trim().to_ascii_lowercase().as_str() {
            "demo" => Some(Site::Demo),
            "live" => Some(Site::Live),
            _ => None,
        }
    }
}

fn id_path(root: &Path, site: Site) -> PathBuf {
    root.join(DIR).join(site.dir()).join("key_id")
}

fn pem_path(root: &Path, site: Site) -> PathBuf {
    root.join(DIR).join(site.dir()).join("private_key.pem")
}

pub fn is_set(root: &Path, site: Site) -> bool {
    id_path(root, site).is_file() && pem_path(root, site).is_file()
}

pub fn forget_key(root: &Path, site: Site) -> Result<()> {
    for p in [id_path(root, site), pem_path(root, site)] {
        for q in [p.with_extension("new"), p.with_extension("old"), p] {
            match std::fs::remove_file(&q) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => {
                    let name = q.file_name().map(|n| n.to_string_lossy().to_string());
                    return Err(format!(
                        "{} could not be removed",
                        rel(site, &name.unwrap_or_default())
                    ));
                }
            }
        }
    }
    Ok(())
}

pub fn site_in_use(st: &store::Store) -> Site {
    match st
        .mark(SITE_MARK)
        .ok()
        .flatten()
        .and_then(|s| Site::parse(&s))
    {
        Some(c) => c,
        None => {
            let _ = st.set_mark(SITE_MARK, Some(Site::Demo.dir()));
            Site::Demo
        }
    }
}

pub fn site_ready(root: &Path, st: &store::Store) -> Result<Site> {
    let site = site_in_use(st);
    if is_set(root, site) {
        Ok(site)
    } else {
        Err(format!(
            "no Kalshi key for the {} site, the site in use: set it on Setup (the other site is not used instead)",
            site.word()
        ))
    }
}

pub fn choose_site(st: &store::Store, site: Site) -> Result<()> {
    st.set_mark(SITE_MARK, Some(site.dir()))
        .map_err(|_| "the store could not take the choice".to_string())
}

pub type Result<T> = std::result::Result<T, String>;

pub(crate) fn kept<T, E: std::fmt::Display>(
    what: &'static str,
    r: std::result::Result<T, E>,
) -> Result<T> {
    #[cfg(test)]
    if UNREADABLE.with(|u| u.borrow().contains(&what)) {
        return Err(format!("the store could not be read ({what})"));
    }
    r.map_err(|e| format!("the store could not be read ({what}: {e:#})"))
}

#[cfg(test)]
thread_local! {
    pub(crate) static UNREADABLE: std::cell::RefCell<Vec<&'static str>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

enum Signer {
    Ed(Box<ed25519_dalek::SigningKey>),
    Rsa(Box<rsa::pss::SigningKey<sha2::Sha256>>),
}

impl Signer {
    fn from_pem(text: &str) -> Result<Signer> {
        use ed25519_dalek::pkcs8::DecodePrivateKey as _;
        use rsa::pkcs1::DecodeRsaPrivateKey as _;
        let bad = || {
            "the private key is not one Kalshi issues (an Ed25519 or RSA private key in PEM)"
                .to_string()
        };
        let start = text.find("-----BEGIN").ok_or_else(bad)?;
        let pem = text[start..].trim();
        if pem.starts_with("-----BEGIN RSA PRIVATE KEY-----") {
            let k = rsa::RsaPrivateKey::from_pkcs1_pem(pem).map_err(|_| bad())?;
            return Ok(Signer::Rsa(Box::new(rsa::pss::SigningKey::new(k))));
        }
        if !pem.starts_with("-----BEGIN PRIVATE KEY-----") {
            return Err(bad());
        }
        if let Ok(k) = ed25519_dalek::SigningKey::from_pkcs8_pem(pem) {
            return Ok(Signer::Ed(Box::new(k)));
        }
        let k = <rsa::RsaPrivateKey as rsa::pkcs8::DecodePrivateKey>::from_pkcs8_pem(pem)
            .map_err(|_| bad())?;
        Ok(Signer::Rsa(Box::new(rsa::pss::SigningKey::new(k))))
    }

    fn sign(&self, text: &str) -> String {
        use rsa::signature::{RandomizedSigner as _, SignatureEncoding as _};
        let bytes = match self {
            Signer::Ed(k) => {
                use ed25519_dalek::Signer as _;
                k.sign(text.as_bytes()).to_bytes().to_vec()
            }
            Signer::Rsa(k) => k
                .sign_with_rng(&mut rand_core::OsRng, text.as_bytes())
                .to_vec(),
        };
        base64::engine::general_purpose::STANDARD.encode(bytes)
    }
}

pub fn sign_text(ts_ms: i64, method: &str, full_path: &str) -> String {
    let path = full_path.split('?').next().unwrap_or(full_path);
    format!("{ts_ms}{method}{path}")
}

fn id_ok(id: &str) -> bool {
    (8..=100).contains(&id.len()) && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

struct Key {
    id: String,
    signer: Signer,
}

#[cfg(unix)]
fn mode_of(p: &Path) -> Option<u32> {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::metadata(p)
        .ok()
        .map(|m| m.permissions().mode() & 0o777)
}

#[cfg(not(unix))]
fn mode_of(_: &Path) -> Option<u32> {
    Some(0o600)
}

fn rel(site: Site, file: &str) -> String {
    format!("{DIR}/{}/{file}", site.dir())
}

impl Key {
    fn load(root: &Path, site: Site) -> Result<Key> {
        if !is_set(root, site) {
            return Err(format!(
                "no Kalshi key for the {} site ({} and {} are not both there)",
                site.word(),
                rel(site, "key_id"),
                rel(site, "private_key.pem")
            ));
        }
        for (p, f) in [
            (id_path(root, site), "key_id"),
            (pem_path(root, site), "private_key.pem"),
        ] {
            if let Some(m) = mode_of(&p)
                && m & 0o077 != 0
            {
                return Err(format!(
                    "{} can be read by others on this machine (mode {m:o}); it must be 600",
                    rel(site, f)
                ));
            }
        }
        let id = std::fs::read_to_string(id_path(root, site))
            .map_err(|_| format!("{} could not be read", rel(site, "key_id")))?
            .trim()
            .to_string();
        if !id_ok(&id) {
            return Err(format!(
                "{} does not hold a key ID (letters, digits and dashes)",
                rel(site, "key_id")
            ));
        }
        let pem = Zeroizing::new(
            std::fs::read_to_string(pem_path(root, site))
                .map_err(|_| format!("{} could not be read", rel(site, "private_key.pem")))?,
        );
        let signer = Signer::from_pem(&pem)?;
        Ok(Key { id, signer })
    }
}

pub fn save_key(root: &Path, site: Site, key_id: &str, pem: &str) -> Result<()> {
    let id = key_id.trim();
    if !id_ok(id) {
        return Err(
            "that is not a key ID's shape (letters, digits and dashes); nothing was written".into(),
        );
    }
    Signer::from_pem(pem).map_err(|e| format!("{e}; nothing was written"))?;
    let top = root.join(DIR);
    let dir = top.join(site.dir());
    for d in [&top, &dir] {
        std::fs::create_dir_all(d).map_err(|_| format!("{DIR}/ could not be made"))?;
        restrict(d, 0o700)?;
    }
    let start = pem.find("-----BEGIN").unwrap_or(0);
    let body = Zeroizing::new(format!("{}\n", pem[start..].trim()));
    let (idp, pemp) = (id_path(root, site), pem_path(root, site));
    let (id_new, pem_new) = (idp.with_extension("new"), pemp.with_extension("new"));
    let clean = |paths: &[&PathBuf]| {
        for p in paths {
            let _ = std::fs::remove_file(p);
        }
    };
    if let Err(e) =
        write_private(&id_new, &format!("{id}\n")).and_then(|_| write_private(&pem_new, &body))
    {
        clean(&[&id_new, &pem_new]);
        return Err(format!("{e}; the key in use is unchanged"));
    }
    let (id_old, pem_old) = (idp.with_extension("old"), pemp.with_extension("old"));
    clean(&[&id_old, &pem_old]);
    let had = (idp.exists(), pemp.exists());
    let mut done = 0;
    let step = (|| -> std::io::Result<()> {
        if had.0 {
            std::fs::rename(&idp, &id_old)?;
        }
        done = 1;
        if had.1 {
            std::fs::rename(&pemp, &pem_old)?;
        }
        done = 2;
        std::fs::rename(&id_new, &idp)?;
        done = 3;
        std::fs::rename(&pem_new, &pemp)
    })();
    if step.is_err() {
        if done >= 3 {
            let _ = std::fs::remove_file(&idp);
        }
        if done >= 2 && had.1 {
            let _ = std::fs::rename(&pem_old, &pemp);
        }
        if done >= 1 && had.0 {
            let _ = std::fs::rename(&id_old, &idp);
        }
        clean(&[&id_new, &pem_new]);
        return Err("the key could not be written; the key in use is unchanged".into());
    }
    clean(&[&id_old, &pem_old]);
    Ok(())
}

#[cfg(unix)]
fn restrict(p: &Path, mode: u32) -> Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode))
        .map_err(|_| format!("the mode of {} could not be set", p.display()))
}

#[cfg(not(unix))]
fn restrict(_: &Path, _: u32) -> Result<()> {
    Ok(())
}

fn write_private(p: &Path, text: &str) -> Result<()> {
    use std::io::Write as _;
    let _ = std::fs::remove_file(p);
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        o.mode(0o600);
    }
    let fail = || "the key could not be written".to_string();
    let mut f = o.open(p).map_err(|_| fail())?;
    f.write_all(text.as_bytes()).map_err(|_| fail())?;
    f.sync_all().map_err(|_| fail())?;
    drop(f);
    restrict(p, 0o600)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Method {
    Get,
    Post,
    Delete,
}

impl Method {
    fn as_str(self) -> &'static str {
        match self {
            Method::Get => "GET",
            Method::Post => "POST",
            Method::Delete => "DELETE",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Fail {
    No {
        status: u16,
        code: String,
        words: String,
    },
    Unclear(String),
}

impl Fail {
    pub fn words(&self) -> String {
        match self {
            Fail::No { words, .. } | Fail::Unclear(words) => words.clone(),
        }
    }
}

pub struct Client {
    site: Site,
    base: String,
    margin_base: String,
    key: Key,
    agent: ureq::Agent,
    waits: Vec<Duration>,
    balance_gap: Duration,
    until: std::cell::Cell<Option<Instant>>,
    ends: Ends,
    paced: Option<std::sync::Arc<pace::Pace>>,
    gives_way: Option<std::sync::Arc<pace::GiveWay>>,
    too_many: std::cell::Cell<Option<Duration>>,
}

pub const GAVE_WAY: &str =
    "gave way to a look at the stops waiting for its turn; nothing more was read";

pub const TIMEOUT: Duration = Duration::from_secs(15);

pub const WAITS: [Duration; 4] = [
    Duration::from_millis(300),
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
];
fn waits() -> Vec<Duration> {
    if cfg!(any(test, feature = "fake")) {
        vec![Duration::from_millis(5); WAITS.len()]
    } else {
        WAITS.to_vec()
    }
}

const BALANCE_GAP: Duration = Duration::from_millis(1100);

pub const NOT_SEEN: &str = "not seen yet";

thread_local! {
    static UNTIL: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
}

pub fn until<T>(deadline: Instant, f: impl FnOnce() -> T) -> T {
    struct Back(Option<Instant>);
    impl Drop for Back {
        fn drop(&mut self) {
            UNTIL.with(|u| u.set(self.0));
        }
    }
    let _back = Back(UNTIL.with(|u| u.replace(Some(deadline))));
    f()
}

type Ends = std::sync::Arc<std::sync::Mutex<Option<Instant>>>;

fn lookup(
    until: Ends,
) -> impl Fn(&str) -> std::io::Result<Vec<std::net::SocketAddr>> + Send + Sync {
    move |name: &str| {
        let until = *until.lock().unwrap_or_else(|p| p.into_inner());
        let wait = until.map_or(TIMEOUT, |u| {
            u.saturating_duration_since(Instant::now()).min(TIMEOUT)
        });
        lookup_within(wait, name, |n| {
            use std::net::ToSocketAddrs as _;
            n.to_socket_addrs().map(|a| a.collect())
        })
    }
}

fn lookup_within(
    wait: Duration,
    name: &str,
    find: impl FnOnce(&str) -> std::io::Result<Vec<std::net::SocketAddr>> + Send + 'static,
) -> std::io::Result<Vec<std::net::SocketAddr>> {
    let (tx, rx) = std::sync::mpsc::channel();
    let name = name.to_string();
    std::thread::spawn(move || {
        let _ = std::sync::mpsc::Sender::send(&tx, find(&name));
    });
    rx.recv_timeout(wait).unwrap_or_else(|_| {
        Err(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "the name lookup did not answer in time",
        ))
    })
}

#[derive(Clone, Debug, PartialEq)]
pub enum Seen<T> {
    Yes(T),
    NotYet(std::result::Result<T, String>),
}

impl Client {
    pub fn open(root: &Path, site: Site) -> Result<Client> {
        let ends: Ends = std::sync::Arc::new(std::sync::Mutex::new(UNTIL.with(|u| u.get())));
        Ok(Client {
            site,
            base: site.base_at(root),
            margin_base: site.margin_base_at(root),
            key: Key::load(root, site)?,
            agent: ureq::AgentBuilder::new()
                .timeout(TIMEOUT)
                .redirects(0)
                .resolver(lookup(ends.clone()))
                .build(),
            waits: waits(),
            balance_gap: if cfg!(any(test, feature = "fake")) {
                Duration::ZERO
            } else {
                BALANCE_GAP
            },
            until: std::cell::Cell::new(UNTIL.with(|u| u.get())),
            ends,
            paced: pace::current(),
            gives_way: pace::gives_way(),
            too_many: Default::default(),
        })
    }

    fn left(&self) -> Option<Duration> {
        self.until
            .get()
            .map(|u| u.saturating_duration_since(Instant::now()))
    }

    pub(crate) fn within<T>(&self, end: Instant, f: impl FnOnce() -> T) -> T {
        let old = self.until.get();
        let now = Some(old.map_or(end, |o| o.min(end)));
        self.until.set(now);
        self.set_ends(now);
        let out = f();
        self.until.set(old);
        self.set_ends(old);
        out
    }

    fn set_ends(&self, to: Option<Instant>) {
        *self.ends.lock().unwrap_or_else(|p| p.into_inner()) = to;
    }

    fn pause(&self, d: Duration) -> bool {
        if self.left().is_some_and(|l| l <= d) || self.gives_way.as_ref().is_some_and(|g| g.now()) {
            return false;
        }
        std::thread::sleep(d);
        true
    }

    pub fn confirm<T>(&self, read: impl Fn() -> Result<T>, seen: impl Fn(&T) -> bool) -> Seen<T> {
        self.confirm_every(Duration::ZERO, read, seen)
    }

    fn confirm_every<T>(
        &self,
        gap: Duration,
        read: impl Fn() -> Result<T>,
        seen: impl Fn(&T) -> bool,
    ) -> Seen<T> {
        let mut last = read();
        for w in &self.waits {
            if last.as_ref().is_ok_and(&seen) {
                break;
            }
            if !self.pause((*w).max(gap)) {
                break;
            }
            last = read();
        }
        match last {
            Ok(v) if seen(&v) => Seen::Yes(v),
            other => Seen::NotYet(other),
        }
    }

    pub(crate) fn confirm_slow<T>(
        &self,
        read: impl Fn() -> Result<T>,
        seen: impl Fn(&T) -> bool,
    ) -> Seen<T> {
        self.confirm_every(self.balance_gap, read, seen)
    }

    /// Whether Kalshi said "too many requests" to this client, and the longest wait it asked for
    /// (none when it did not say).
    pub(crate) fn too_many(&self) -> Option<Duration> {
        self.too_many.get()
    }

    /// Whether Kalshi's exchange takes orders now.
    pub(crate) fn trading_on(&self) -> Result<bool> {
        let v = self.get("/exchange/status")?;
        Ok(v["exchange_active"] != false && v["trading_active"] != false)
    }

    pub fn site(&self) -> Site {
        self.site
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    #[cfg(test)]
    fn at(mut self, base: &str) -> Client {
        self.base = base.to_string();
        self.margin_base = base.to_string();
        self
    }

    #[cfg(test)]
    pub(crate) fn fake(root: &Path, site: Site, base: &str) -> Client {
        let mut c = Client::open(root, site).unwrap().at(base);
        c.agent = ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(3))
            .redirects(0)
            .build();
        c
    }

    fn send(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> std::result::Result<Value, Fail> {
        let resp = self.sent(method, path, body)?;
        let mut text = String::new();
        resp.into_reader()
            .take(4 << 20)
            .read_to_string(&mut text)
            .map_err(|_| Fail::Unclear("Kalshi's answer could not be read".into()))?;
        if text.trim().is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_str(&text)
            .map_err(|_| Fail::Unclear("Kalshi's answer was not what it should be".into()))
    }

    pub(crate) fn read_large<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        most: u64,
    ) -> std::result::Result<T, Fail> {
        let resp = self.sent(Method::Get, path, None)?;
        serde_json::from_reader(resp.into_reader().take(most))
            .map_err(|_| Fail::Unclear("Kalshi's answer could not be read".into()))
    }

    fn sent(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> std::result::Result<ureq::Response, Fail> {
        if self
            .paced
            .as_ref()
            .is_some_and(|p| !p.wait(self.until.get()))
        {
            return Err(Fail::No {
                status: 0,
                code: "not_sent".into(),
                words: "held back while the stops' look, a Send or a cancel went first, until this read's time was up; nothing was sent".into(),
            });
        }
        if method == Method::Get && self.gives_way.as_ref().is_some_and(|g| g.now()) {
            return Err(Fail::No {
                status: 0,
                code: "not_sent".into(),
                words: GAVE_WAY.into(),
            });
        }
        let left = self.left();
        if left.is_some_and(|l| l.is_zero()) {
            return Err(Fail::No {
                status: 0,
                code: "not_sent".into(),
                words: "this Kalshi job's time was up, so nothing more was sent".into(),
            });
        }
        let ts = chrono::Utc::now().timestamp_millis();
        let full = format!("{PREFIX}{path}");
        let sig = self.key.signer.sign(&sign_text(ts, method.as_str(), &full));
        let req = self
            .agent
            .request(
                method.as_str(),
                &format!(
                    "{}{path}",
                    if path.starts_with("/margin/") {
                        &self.margin_base
                    } else {
                        &self.base
                    }
                ),
            )
            .timeout(left.map_or(TIMEOUT, |l| l.min(TIMEOUT)))
            .set("KALSHI-ACCESS-KEY", &self.key.id)
            .set("KALSHI-ACCESS-SIGNATURE", &sig)
            .set("KALSHI-ACCESS-TIMESTAMP", &ts.to_string())
            .set("Accept", "application/json");
        let r = match body {
            Some(b) => req
                .set("Content-Type", "application/json")
                .send_string(&b.to_string()),
            None => req.call(),
        };
        match r {
            Ok(resp) => Ok(resp),
            Err(ureq::Error::Status(code, resp)) => {
                if code == 429 {
                    let said = resp
                        .header("retry-after")
                        .and_then(|t| t.trim().parse::<u64>().ok())
                        .unwrap_or(0);
                    let said = Duration::from_secs(said.min(86_400));
                    self.too_many
                        .set(Some(self.too_many.get().unwrap_or_default().max(said)));
                }
                let mut text = String::new();
                let _ = resp.into_reader().take(64 << 10).read_to_string(&mut text);
                let body: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
                let words = refusal(code, &body, self.site);
                let margin = path.starts_with("/margin/");
                if (code == 401 || code == 403) && !margin {
                    note_refused(self.site, &words);
                }
                if code >= 500 || code == 408 {
                    Err(Fail::Unclear(words))
                } else {
                    Err(Fail::No {
                        status: code,
                        code: if margin && code == 403 && perps::says_not_enabled(&text) {
                            perps::NOT_ENABLED.into()
                        } else {
                            error_code(&body)
                        },
                        words,
                    })
                }
            }
            Err(ureq::Error::Transport(t)) => {
                let words = format!(
                    "Kalshi's {} site did not answer ({})",
                    self.site.word(),
                    t.kind()
                );
                match t.kind() {
                    ureq::ErrorKind::Dns
                    | ureq::ErrorKind::ConnectionFailed
                    | ureq::ErrorKind::InvalidUrl
                    | ureq::ErrorKind::UnknownScheme => Err(Fail::No {
                        status: 0,
                        code: "not_sent".into(),
                        words,
                    }),
                    _ => Err(Fail::Unclear(words)),
                }
            }
        }
    }

    pub(crate) fn get(&self, path: &str) -> Result<Value> {
        self.read(path).map_err(|f| f.words())
    }

    pub(crate) fn read(&self, path: &str) -> std::result::Result<Value, Fail> {
        self.send(Method::Get, path, None)
    }

    pub fn balance(&self) -> Result<Balance> {
        let v = self.get("/portfolio/balance")?;
        let b = Balance::from_json(&v)?;
        RECENT
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(self.base.clone(), (Instant::now(), b.clone()));
        Ok(b)
    }

    fn user_mark(&self) -> Option<String> {
        let v = self.get("/portfolio/orders?limit=1").ok()?;
        let id = list(&v, "orders").first()?["user_id"].as_str()?;
        (!id.trim().is_empty()).then(|| format!("user:{}", short_hash(id)))
    }

    pub fn balance_recent(&self) -> Result<Balance> {
        if let Some((at, b)) = RECENT
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&self.base)
            && at.elapsed() < BALANCE_FOR
        {
            return Ok(b.clone());
        }
        self.balance()
    }

    pub fn positions(&self) -> Result<(Vec<Value>, bool)> {
        let v = self.get(
            "/portfolio/positions?limit=200&count_filter=position&settlement_status=unsettled",
        )?;
        let rows = list(&v, "market_positions")
            .iter()
            .map(|p| {
                json!({
                    "ticker": p["ticker"],
                    "position": p["position_fp"],
                    "exposure": p["market_exposure_dollars"],
                    "realized_pnl": p["realized_pnl_dollars"],
                    "fees": p["fees_paid_dollars"],
                })
            })
            .collect();
        Ok((rows, more(&v)))
    }

    pub fn resting_orders(&self) -> Result<(Vec<Value>, bool)> {
        let v = self.get("/portfolio/orders?status=resting&limit=200")?;
        let rows = list(&v, "orders")
            .iter()
            .map(|o| {
                let pick = |a: &str, b: &str| {
                    if o[a].is_null() {
                        o[b].clone()
                    } else {
                        o[a].clone()
                    }
                };
                json!({
                    "ticker": o["ticker"],
                    "side": pick("outcome_side", "side"),
                    "book_side": pick("book_side", "action"),
                    "yes_price": o["yes_price_dollars"],
                    "no_price": o["no_price_dollars"],
                    "remaining": o["remaining_count_fp"],
                    "created": o["created_time"],
                })
            })
            .collect();
        Ok((rows, more(&v)))
    }
}

fn list<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v[key].as_array().map(Vec::as_slice).unwrap_or(&[])
}

fn more(v: &Value) -> bool {
    v["cursor"].as_str().is_some_and(|c| !c.is_empty())
}

static RECENT: Mutex<BTreeMap<String, (Instant, Balance)>> = Mutex::new(BTreeMap::new());
const BALANCE_FOR: Duration = Duration::from_secs(3);

pub fn forget_balance() {
    RECENT.lock().unwrap_or_else(|p| p.into_inner()).clear();
}

pub const NO_CASH: &str = "No cash on this market's exchange: move some";

#[derive(Clone, Debug, PartialEq)]
pub struct Balance {
    pub cents: i64,
    pub portfolio_cents: Option<i64>,
    pub by_index: Option<Vec<(i64, i64)>>,
}

impl Balance {
    fn from_json(v: &Value) -> Result<Balance> {
        let cents = v["balance"]
            .as_i64()
            .or_else(|| {
                v["balance_dollars"]
                    .as_str()
                    .and_then(|s| s.parse::<f64>().ok())
                    .map(|d| (d * 100.0).round() as i64)
            })
            .ok_or_else(|| "Kalshi's answer held no balance".to_string())?;
        Ok(Balance {
            cents,
            portfolio_cents: v["portfolio_value"].as_i64(),
            by_index: breakdown(v, cents),
        })
    }

    pub fn cash_on(&self, index: i64) -> Option<i64> {
        self.by_index
            .as_ref()?
            .iter()
            .find(|x| x.0 == index)
            .map(|x| x.1)
    }

    pub fn by_index_json(&self) -> Value {
        match &self.by_index {
            Some(b) => b
                .iter()
                .map(|(i, c)| json!({"index": i, "cash": dollars(*c), "cents": c}))
                .collect(),
            None => Value::Null,
        }
    }
}

fn breakdown(v: &Value, total: i64) -> Option<Vec<(i64, i64)>> {
    let rows = v["balance_breakdown"].as_array()?;
    let read = |number_is_dollars: bool| -> Option<Vec<(i64, i64)>> {
        let mut out: Vec<(i64, i64)> = rows
            .iter()
            .map(|r| {
                let c = match &r["balance"] {
                    Value::String(s) => (s.trim().parse::<f64>().ok()? * 100.0).round() as i64,
                    Value::Number(n) if number_is_dollars => (n.as_f64()? * 100.0).round() as i64,
                    Value::Number(n) => n.as_f64()?.round() as i64,
                    _ => return None,
                };
                Some((r["exchange_index"].as_i64()?, c))
            })
            .collect::<Option<_>>()?;
        out.sort();
        Some(out)
    };
    [true, false]
        .into_iter()
        .filter_map(read)
        .find(|b| (b.iter().map(|x| x.1).sum::<i64>() - total).abs() <= b.len() as i64)
}

pub fn dollars(cents: i64) -> String {
    let neg = cents < 0;
    let c = cents.unsigned_abs();
    let whole = (c / 100).to_string();
    let mut grouped = String::new();
    for (i, ch) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(ch);
    }
    format!("{}${grouped}.{:02}", if neg { "-" } else { "" }, c % 100)
}

pub fn refusal(code: u16, body: &Value, site: Site) -> String {
    let e = if body["error"].is_object() {
        &body["error"]
    } else {
        body
    };
    let word = |k: &str| {
        e[k].as_str()
            .unwrap_or("")
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || "_:-".contains(*c))
            .take(60)
            .collect::<String>()
    };
    let (kind, details) = (word("code"), word("details"));
    let said = [kind.as_str(), details.as_str()]
        .iter()
        .filter(|s| !s.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(", ");
    let has = |w: &str| details.contains(w) || kind.contains(w);
    match code {
        _ if has("insufficient_shard_balance") => NO_CASH.into(),
        401 if has("INCORRECT_API_KEY_SIGNATURE") => {
            "Kalshi knows this key ID but the private key does not match it".into()
        }
        401 if has("NOT_FOUND") => format!(
            "Kalshi does not know this key ID on the {} site",
            site.word()
        ),
        401 if has("INVALID_PARAMETER") => "Kalshi says this is not a valid key ID".into(),
        401 if has("PERMISSION_DENIED") => {
            "Kalshi refused this key from this machine's address (the key's IP allowlist)".into()
        }
        401 if has("header_timestamp_expired") => {
            "Kalshi says the request's time is more than 30 seconds off: check this machine's clock"
                .into()
        }
        401 => format!(
            "Kalshi refused the key (401{})",
            if said.is_empty() {
                String::new()
            } else {
                format!(": {said}")
            }
        ),
        403 if has("insufficient_scope") => {
            "Kalshi says this key may not trade (it lacks Kalshi's write permission)".into()
        }
        409 if has("order_already_exists") => {
            "Kalshi already has an order with this client order id".into()
        }
        403 => format!(
            "Kalshi refused this key (403{})",
            if said.is_empty() {
                String::new()
            } else {
                format!(": {said}")
            }
        ),
        429 => "Kalshi says too many requests; try again in a minute".into(),
        500..=599 => {
            format!("Kalshi had a problem on its side (HTTP {code}); try again later")
        }
        _ => format!(
            "Kalshi answered HTTP {code}{}",
            if said.is_empty() {
                String::new()
            } else {
                format!(" ({said})")
            }
        ),
    }
}

pub fn error_code(body: &Value) -> String {
    let e = if body["error"].is_object() {
        &body["error"]
    } else {
        body
    };
    e["code"]
        .as_str()
        .unwrap_or("")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || "_:-".contains(*c))
        .take(60)
        .collect()
}

fn short_hash(text: &str) -> String {
    use sha2::Digest as _;
    sha2::Sha256::digest(text.trim().as_bytes())
        .iter()
        .take(8)
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn account_of(root: &Path, site: Site) -> Result<String> {
    let id = std::fs::read_to_string(id_path(root, site))
        .map_err(|_| format!("{} could not be read", rel(site, "key_id")))?;
    Ok(format!("key:{}", short_hash(&id)))
}

#[derive(Clone, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
struct Known {
    account: String,
    key: String,
    user: Option<String>,
    proven: bool,
}

fn account_mark(site: Site) -> String {
    format!("kalshi_account.{}", site.dir())
}

fn known(st: &store::Store, site: Site) -> Option<Known> {
    serde_json::from_str(&st.mark(&account_mark(site)).ok().flatten()?).ok()
}

fn keep_known(st: &store::Store, site: Site, k: &Known) -> bool {
    st.set_mark(
        &account_mark(site),
        Some(&serde_json::to_string(k).unwrap_or_default()),
    )
    .is_ok()
}

pub fn account(root: &Path, st: &store::Store, site: Site) -> Result<String> {
    match (known(st, site), account_of(root, site)) {
        (Some(k), Ok(key)) if k.key == key => Ok(k.account),
        (Some(mut k), Ok(key)) => {
            k.key = key;
            k.proven = false;
            keep_known(st, site, &k);
            Ok(k.account)
        }
        (Some(k), Err(_)) => Ok(k.account),
        (None, Ok(key)) => {
            keep_known(
                st,
                site,
                &Known {
                    account: key.clone(),
                    key: key.clone(),
                    user: None,
                    proven: false,
                },
            );
            Ok(key)
        }
        (None, Err(e)) => Err(e),
    }
}

pub(crate) fn account_proven(root: &Path, st: &store::Store, c: &Client) -> Result<String> {
    let site = c.site();
    let account = account(root, st, site)?;
    let Some(mut k) = known(st, site).filter(|k| !k.proven) else {
        return Ok(account);
    };
    let Some(user) = c.user_mark() else {
        return Ok(account);
    };
    if k.user.as_ref().is_none_or(|u| *u == user) {
        if k.account != user
            && st
                .kalshi_rename_account(site.dir(), &k.account, &user)
                .is_err()
        {
            return Ok(account);
        }
    } else {
        let _ = st.insert_change(
            &format!("Kalshi account ({})", site.word()),
            &k.account,
            &user,
            "the program: this key's orders carry another Kalshi user id",
        );
    }
    k.account = user.clone();
    k.user = Some(user);
    k.proven = true;
    keep_known(st, site, &k);
    Ok(k.account)
}

pub fn cents(v: &Value) -> Option<f64> {
    let d = match v {
        Value::String(s) => s.trim().parse::<f64>().ok()?,
        Value::Number(n) => n.as_f64()?,
        _ => return None,
    };
    Some((d * 10_000.0).round() / 100.0)
}

pub fn count(v: &Value) -> f64 {
    match v {
        Value::String(s) => s.trim().parse().unwrap_or(0.0),
        Value::Number(n) => n.as_f64().unwrap_or(0.0),
        _ => 0.0,
    }
}

pub fn cents_word(c: f64) -> String {
    if c.fract().abs() < 1e-9 {
        format!("{}¢", c as i64)
    } else {
        format!("{c:.2}¢")
    }
}

pub struct Tested {
    pub ok: bool,
    pub site: Site,
    pub detail: String,
    pub stamp: String,
}

pub fn key_stamp(root: &Path, site: Site) -> String {
    [id_path(root, site), pem_path(root, site)]
        .iter()
        .map(|p| match std::fs::metadata(p) {
            Ok(m) => format!(
                "{}:{}",
                m.len(),
                m.modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            ),
            Err(_) => "none".into(),
        })
        .collect::<Vec<_>>()
        .join("/")
}

pub fn test(root: &Path, site: Site) -> Tested {
    let stamp = key_stamp(root, site);
    let r = Client::open(root, site).and_then(|c| c.balance());
    say(site, r, stamp)
}

fn say(site: Site, r: Result<Balance>, stamp: String) -> Tested {
    match r {
        Ok(b) => Tested {
            ok: true,
            site,
            detail: format!("It works. Balance {} ({})", dollars(b.cents), site.word()),
            stamp,
        },
        Err(e) => Tested {
            ok: false,
            site,
            detail: format!("It did not work ({}): {e}.", site.word()),
            stamp,
        },
    }
}

pub fn test_and_keep(root: &Path, st: &store::Store) -> Tested {
    let site = site_in_use(st);
    let t = test(root, site);
    keep(root, st, &t);
    t
}

pub fn keep(root: &Path, st: &store::Store, t: &Tested) -> bool {
    if key_stamp(root, t.site) != t.stamp {
        return false;
    }
    let v = json!({
        "ok": t.ok,
        "site": t.site.dir(),
        "detail": t.detail,
        "at": chrono::Utc::now().to_rfc3339(),
        "stamp": t.stamp,
    });
    st.set_mark(TEST_MARK, Some(&v.to_string())).is_ok()
}

pub fn forget_test(st: &store::Store) {
    let _ = st.set_mark(TEST_MARK, None);
}

static REFUSED: Mutex<Vec<(Site, String)>> = Mutex::new(Vec::new());
#[cfg(test)]
pub(crate) static REFUSED_TESTS: Mutex<()> = Mutex::new(());

fn note_refused(site: Site, words: &str) {
    REFUSED
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .push((site, words.to_string()));
}

pub fn mark_refusals(root: &Path, st: &store::Store) -> Option<String> {
    let seen: Vec<(Site, String)> =
        std::mem::take(&mut *REFUSED.lock().unwrap_or_else(|p| p.into_inner()));
    let (site, words) = seen.last()?.clone();
    keep(
        root,
        st,
        &Tested {
            ok: false,
            site,
            detail: format!("It did not work ({}): {words}.", site.word()),
            stamp: key_stamp(root, site),
        },
    );
    Some(words)
}

pub fn status(root: &Path, st: &store::Store) -> Value {
    let site = site_in_use(st);
    let set = is_set(root, site);
    let stamp = key_stamp(root, site);
    let last: Value = st
        .mark(TEST_MARK)
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str(&s).ok())
        .filter(|v: &Value| v["site"].as_str() == Some(site.dir()))
        .filter(|v: &Value| v["stamp"].as_str() == Some(stamp.as_str()))
        .unwrap_or(Value::Null);
    let state = match (set, last["ok"].as_bool()) {
        (false, _) => "off",
        (true, Some(true)) => "ok",
        (true, Some(false)) => "failed",
        (true, None) => "untested",
    };
    let reason = last["detail"]
        .as_str()
        .map(|d| {
            d.split_once("): ")
                .map(|x| x.1)
                .unwrap_or(d)
                .trim_start_matches("It did not work: ")
                .trim_end_matches('.')
                .to_string()
        })
        .filter(|_| state == "failed");
    json!({
        "site": site.dir(),
        "set": set,
        "demo_set": is_set(root, Site::Demo),
        "live_set": is_set(root, Site::Live),
        "state": state,
        "reason": reason,
        "detail": last["detail"],
        "tested_at": last["at"],
        "src": format!("{DIR}/{}/ (names only) and the last Test (screen mark {TEST_MARK})", site.dir()),
    })
}

pub fn view(root: &Path, site: Site) -> Result<Value> {
    let c = Client::open(root, site)?;
    let b = c.balance()?;
    let (positions, more_p) = c.positions()?;
    let (orders, more_o) = c.resting_orders()?;
    let src = |p: &str| format!("Kalshi {} site, GET {PREFIX}{p}", site.word());
    Ok(json!({
        "site": site.dir(),
        "balance": dollars(b.cents),
        "portfolio_value": b.portfolio_cents.map(dollars),
        "balance_src": src("/portfolio/balance"),
        "positions": positions,
        "positions_more": more_p,
        "positions_src": src("/portfolio/positions"),
        "orders": orders,
        "orders_more": more_o,
        "orders_src": src("/portfolio/orders?status=resting"),
        "read_at": chrono::Utc::now().to_rfc3339(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead as _, BufReader, Write as _};
    use std::net::TcpListener;

    fn ed_pem() -> String {
        use ed25519_dalek::pkcs8::EncodePrivateKey as _;
        ed25519_dalek::SigningKey::from_bytes(&[7; 32])
            .to_pkcs8_pem(Default::default())
            .unwrap()
            .to_string()
    }

    fn rsa_key() -> rsa::RsaPrivateKey {
        rsa::RsaPrivateKey::new(&mut rand_core::OsRng, 1024).unwrap()
    }

    #[test]
    fn forget_key_removes_one_site_s_files_and_leaves_the_other_and_the_site() {
        let d = tempfile::tempdir().unwrap();
        let st = store::Store::open_in_memory().unwrap();
        save_key(d.path(), Site::Demo, "made-up-demo-id-1", &ed_pem()).unwrap();
        save_key(d.path(), Site::Live, "made-up-live-id-1", &ed_pem()).unwrap();
        choose_site(&st, Site::Live).unwrap();
        std::fs::write(pem_path(d.path(), Site::Demo).with_extension("old"), "x").unwrap();
        let live: Vec<Vec<u8>> = [
            id_path(d.path(), Site::Live),
            pem_path(d.path(), Site::Live),
        ]
        .iter()
        .map(|p| std::fs::read(p).unwrap())
        .collect();
        forget_key(d.path(), Site::Demo).unwrap();
        assert!(!is_set(d.path(), Site::Demo));
        let left: Vec<_> = std::fs::read_dir(d.path().join(DIR).join("demo"))
            .unwrap()
            .collect();
        assert!(left.is_empty(), "nothing of Demo's key is left");
        let after: Vec<Vec<u8>> = [
            id_path(d.path(), Site::Live),
            pem_path(d.path(), Site::Live),
        ]
        .iter()
        .map(|p| std::fs::read(p).unwrap())
        .collect();
        assert_eq!(live, after);
        assert_eq!(site_in_use(&st), Site::Live);
        forget_key(d.path(), Site::Demo).unwrap();
    }

    const ID: &str = "0b5d3c1e-1111-4222-8333-444455556666";

    #[test]
    fn the_signed_text_is_time_method_and_path_without_its_query() {
        assert_eq!(
            sign_text(
                1700000000123,
                "GET",
                "/trade-api/v2/portfolio/orders?status=resting"
            ),
            "1700000000123GET/trade-api/v2/portfolio/orders"
        );
    }

    #[test]
    fn an_ed25519_key_signs_that_text_and_verifies() {
        use ed25519_dalek::Verifier as _;
        let s = Signer::from_pem(&ed_pem()).unwrap();
        assert!(matches!(s, Signer::Ed(_)));
        let text = sign_text(5, "GET", "/trade-api/v2/portfolio/balance");
        let sig = base64::engine::general_purpose::STANDARD
            .decode(s.sign(&text))
            .unwrap();
        let vk = ed25519_dalek::SigningKey::from_bytes(&[7; 32]).verifying_key();
        let sig = ed25519_dalek::Signature::from_slice(&sig).unwrap();
        assert!(vk.verify(text.as_bytes(), &sig).is_ok());
    }

    #[test]
    fn rsa_keys_in_either_pem_sign_with_pss_sha256() {
        use rsa::pkcs1::EncodeRsaPrivateKey as _;
        use rsa::pkcs8::EncodePrivateKey as _;
        use rsa::signature::Verifier as _;
        let k = rsa_key();
        let vk = rsa::pss::VerifyingKey::<sha2::Sha256>::new(k.to_public_key());
        let text = sign_text(9, "GET", "/trade-api/v2/portfolio/balance");
        for pem in [
            k.to_pkcs1_pem(Default::default()).unwrap().to_string(),
            k.to_pkcs8_pem(Default::default()).unwrap().to_string(),
        ] {
            let s = Signer::from_pem(&pem).unwrap();
            assert!(matches!(s, Signer::Rsa(_)));
            let raw = base64::engine::general_purpose::STANDARD
                .decode(s.sign(&text))
                .unwrap();
            let sig = rsa::pss::Signature::try_from(raw.as_slice()).unwrap();
            assert!(vk.verify(text.as_bytes(), &sig).is_ok());
        }
    }

    #[test]
    fn a_wrong_pem_is_refused_without_saying_what_it_held() {
        let e =
            Signer::from_pem("-----BEGIN PRIVATE KEY-----\nc2VjcmV0\n-----END PRIVATE KEY-----")
                .err()
                .unwrap();
        assert!(!e.contains("c2VjcmV0"));
        assert!(Signer::from_pem("hello").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn save_writes_the_fixed_layout_owner_only_and_nothing_when_wrong() {
        let d = tempfile::tempdir().unwrap();
        assert!(save_key(d.path(), Site::Demo, "not an id!", &ed_pem()).is_err());
        assert!(save_key(d.path(), Site::Demo, ID, "nope").is_err());
        assert!(!d.path().join("kalshi/demo/key_id").exists());
        save_key(d.path(), Site::Demo, ID, &format!("  {}  ", ed_pem())).unwrap();
        for (p, m) in [
            ("kalshi", 0o700),
            ("kalshi/demo", 0o700),
            ("kalshi/demo/key_id", 0o600),
            ("kalshi/demo/private_key.pem", 0o600),
        ] {
            assert_eq!(mode_of(&d.path().join(p)), Some(m), "{p}");
        }
        assert!(is_set(d.path(), Site::Demo));
        assert!(!is_set(d.path(), Site::Live));
        assert!(Key::load(d.path(), Site::Demo).is_ok());
        restrict(&d.path().join("kalshi/demo/private_key.pem"), 0o644).unwrap();
        let e = Key::load(d.path(), Site::Demo).err().unwrap();
        assert!(
            e.contains("kalshi/demo/private_key.pem") && e.contains("644"),
            "{e}"
        );
        assert!(!e.contains("BEGIN"));
    }

    #[test]
    fn the_site_in_use_is_only_what_was_chosen_never_the_files() {
        let d = tempfile::tempdir().unwrap();
        let st = store::Store::open(&d.path().join("s.db")).unwrap();
        assert_eq!(site_in_use(&st), Site::Demo);
        assert_eq!(st.mark(SITE_MARK).unwrap().as_deref(), Some("demo"));
        save_key(d.path(), Site::Live, ID, &ed_pem()).unwrap();
        assert_eq!(site_in_use(&st), Site::Demo);
        let e = site_ready(d.path(), &st).err().unwrap();
        assert!(
            e.contains("Demo site") && e.contains("not used instead"),
            "{e}"
        );
        choose_site(&st, Site::Live).unwrap();
        std::fs::remove_file(d.path().join("kalshi/live/key_id")).unwrap();
        save_key(d.path(), Site::Demo, ID, &ed_pem()).unwrap();
        assert_eq!(site_in_use(&st), Site::Live);
        assert!(site_ready(d.path(), &st).is_err());
        choose_site(&st, Site::Demo).unwrap();
        assert_eq!(site_ready(d.path(), &st), Ok(Site::Demo));
    }

    #[cfg(unix)]
    #[test]
    fn a_key_save_that_fails_leaves_the_old_pair() {
        let d = tempfile::tempdir().unwrap();
        save_key(d.path(), Site::Demo, ID, &ed_pem()).unwrap();
        let before = key_stamp(d.path(), Site::Demo);
        let dir = d.path().join("kalshi/demo");
        std::fs::create_dir(dir.join("private_key.new")).unwrap();
        let e = save_key(d.path(), Site::Demo, "1111-2222-3333-4444", &ed_pem())
            .err()
            .unwrap();
        std::fs::remove_dir(dir.join("private_key.new")).unwrap();
        assert!(e.contains("unchanged"), "{e}");
        assert_eq!(key_stamp(d.path(), Site::Demo), before);
        assert_eq!(
            std::fs::read_to_string(dir.join("key_id")).unwrap().trim(),
            ID
        );
        let names: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(names.len(), 2, "{names:?}");
        std::thread::sleep(std::time::Duration::from_millis(20));
        save_key(d.path(), Site::Demo, "1111-2222-3333-4444", &ed_pem()).unwrap();
        assert_ne!(key_stamp(d.path(), Site::Demo), before);
    }

    #[test]
    fn kalshis_refusals_are_said_in_plain_words() {
        let r = |details: &str| {
            refusal(
                401,
                &json!({"error": {"code": "authentication_error", "message": "We could not authenticate your request", "details": details}}),
                Site::Demo,
            )
        };
        assert_eq!(
            r("INCORRECT_API_KEY_SIGNATURE"),
            "Kalshi knows this key ID but the private key does not match it"
        );
        assert_eq!(
            r("NOT_FOUND"),
            "Kalshi does not know this key ID on the Demo site"
        );
        assert_eq!(
            refusal(
                401,
                &json!({"code": "authentication_error", "details": "NOT_FOUND"}),
                Site::Live
            ),
            "Kalshi does not know this key ID on the Live site"
        );
        assert!(
            refusal(
                401,
                &json!({"code": "header_timestamp_expired"}),
                Site::Demo
            )
            .contains("clock")
        );
        assert!(refusal(503, &Value::Null, Site::Demo).contains("503"));
        assert!(refusal(429, &Value::Null, Site::Demo).contains("too many"));
    }

    #[test]
    fn cash_reads_per_exchange_index_only_when_it_adds_up() {
        let b = Balance::from_json(&json!({"balance": 12345, "portfolio_value": 0, "balance_breakdown": [
            {"exchange_index": 2, "balance": "0.0000"}, {"exchange_index": 0, "balance": "123.4500"},
            {"exchange_index": 1, "balance": "0.0000"}, {"exchange_index": 3, "balance": "0.0000"}]}))
        .unwrap();
        assert_eq!(b.by_index, Some(vec![(0, 12345), (1, 0), (2, 0), (3, 0)]));
        assert_eq!(
            (b.cash_on(0), b.cash_on(3), b.cash_on(7)),
            (Some(12345), Some(0), None)
        );
        let cents = json!({"balance": 500, "balance_breakdown": [{"exchange_index": 0, "balance": 500}, {"exchange_index": 1, "balance": 0}]});
        assert_eq!(Balance::from_json(&cents).unwrap().cash_on(0), Some(500));
        let off = json!({"balance": 500, "balance_breakdown": [{"exchange_index": 0, "balance": "1.0000"}]});
        assert_eq!(Balance::from_json(&off).unwrap().by_index, None);
        assert_eq!(
            Balance::from_json(&json!({"balance": 5})).unwrap().by_index,
            None
        );
        assert_eq!(
            refusal(
                404,
                &json!({"error": {"code": "insufficient_shard_balance", "message": "This account has no balance on the exchange index shard this market trades on"}}),
                Site::Demo
            ),
            NO_CASH
        );
    }

    #[test]
    fn a_test_build_has_no_address_of_kalshis() {
        let d = tempfile::tempdir().unwrap();
        save_key(d.path(), Site::Live, ID, &ed_pem()).unwrap();
        let c = Client::open(d.path(), Site::Live).unwrap();
        assert_eq!(c.base(), "http://127.0.0.1:9/trade-api/v2");
        assert!(c.balance().is_err());
        assert!(feed::ws_at(d.path(), Site::Live).starts_with("ws://127.0.0.1:9/"));
        fake::point(d.path(), "http://127.0.0.1:1/trade-api/v2");
        assert_eq!(
            Client::open(d.path(), Site::Live).unwrap().base(),
            "http://127.0.0.1:1/trade-api/v2"
        );
    }

    #[test]
    fn a_name_lookup_that_hangs_is_given_up_at_its_time() {
        let began = Instant::now();
        let e = lookup_within(Duration::from_millis(50), "kalshi.example:443", |_| {
            std::thread::sleep(Duration::from_secs(3));
            Ok(vec![])
        })
        .err()
        .unwrap();
        assert_eq!(e.kind(), std::io::ErrorKind::TimedOut);
        assert!(began.elapsed() < Duration::from_secs(1));
        let found = lookup(Ends::default())("127.0.0.1:9").unwrap();
        assert_eq!(found[0].port(), 9);
        let slow = lookup_within(Duration::ZERO, "x:1", |_| {
            std::thread::sleep(Duration::from_millis(300));
            Ok(vec![])
        });
        assert!(slow.is_err());
    }

    #[test]
    fn a_shorter_end_for_one_stretch_of_work_holds_the_name_lookups_too() {
        let d = tempfile::tempdir().unwrap();
        save_key(d.path(), Site::Demo, ID, &ed_pem()).unwrap();
        let c = until(Instant::now() + Duration::from_secs(60), || {
            Client::open(d.path(), Site::Demo).unwrap()
        });
        let end = Instant::now() + Duration::from_millis(5);
        let inside = c.within(end, || *c.ends.lock().unwrap());
        assert_eq!(inside, Some(end));
        let after = *c.ends.lock().unwrap();
        assert!(after.is_some_and(|a| a > end + Duration::from_secs(50)));
        let held = Ends::new(std::sync::Mutex::new(Some(Instant::now())));
        let gone = lookup(held)("kalshi.example:443");
        assert!(gone.is_err());
    }

    #[test]
    fn dollars_read_plainly() {
        assert_eq!(dollars(0), "$0.00");
        assert_eq!(dollars(123456789), "$1,234,567.89");
        assert_eq!(dollars(-50), "-$0.50");
    }

    fn stand_in(status: &str, body: &str) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let (status, body) = (status.to_string(), body.to_string());
        let h = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut lines = vec![];
            let mut r = BufReader::new(s.try_clone().unwrap());
            loop {
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                if line.trim().is_empty() {
                    break;
                }
                lines.push(line.trim().to_string());
            }
            write!(
                s,
                "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
            lines
        });
        (format!("http://{addr}/trade-api/v2"), h)
    }

    #[test]
    fn the_test_is_one_signed_get_for_the_balance() {
        let d = tempfile::tempdir().unwrap();
        save_key(d.path(), Site::Demo, ID, &ed_pem()).unwrap();
        let (base, h) = stand_in(
            "200 OK",
            r#"{"balance": 123456, "balance_dollars": "1234.5600", "portfolio_value": 0, "updated_ts": 1}"#,
        );
        let c = Client::open(d.path(), Site::Demo).unwrap().at(&base);
        let t = say(Site::Demo, c.balance(), String::new());
        assert!(t.ok);
        assert_eq!(t.detail, "It works. Balance $1,234.56 (Demo)");
        let lines = h.join().unwrap();
        assert_eq!(lines[0], "GET /trade-api/v2/portfolio/balance HTTP/1.1");
        let header = |n: &str| {
            lines
                .iter()
                .find_map(|l| {
                    l.split_once(':')
                        .filter(|(k, _)| k.eq_ignore_ascii_case(n))
                        .map(|(_, v)| v.trim().to_string())
                })
                .unwrap_or_default()
        };
        assert_eq!(header("KALSHI-ACCESS-KEY"), ID);
        let ts: i64 = header("KALSHI-ACCESS-TIMESTAMP").parse().unwrap();
        use ed25519_dalek::Verifier as _;
        let sig = base64::engine::general_purpose::STANDARD
            .decode(header("KALSHI-ACCESS-SIGNATURE"))
            .unwrap();
        let vk = ed25519_dalek::SigningKey::from_bytes(&[7; 32]).verifying_key();
        assert!(
            vk.verify(
                sign_text(ts, "GET", "/trade-api/v2/portfolio/balance").as_bytes(),
                &ed25519_dalek::Signature::from_slice(&sig).unwrap()
            )
            .is_ok()
        );
    }

    #[test]
    fn a_401_comes_back_as_its_reason_and_never_the_key() {
        let d = tempfile::tempdir().unwrap();
        save_key(d.path(), Site::Demo, ID, &ed_pem()).unwrap();
        let (base, h) = stand_in(
            "401 Unauthorized",
            r#"{"error":{"code":"authentication_error","message":"We could not authenticate your request","details":"INCORRECT_API_KEY_SIGNATURE"}}"#,
        );
        let c = Client::open(d.path(), Site::Demo).unwrap().at(&base);
        let t = say(Site::Demo, c.balance(), String::new());
        h.join().unwrap();
        assert!(!t.ok);
        assert_eq!(
            t.detail,
            "It did not work (Demo): Kalshi knows this key ID but the private key does not match it."
        );
        assert!(!t.detail.contains(ID));
    }

    #[test]
    fn the_last_test_shows_for_its_site_and_key_and_real_refusals_mark_it() {
        let _one = REFUSED_TESTS.lock().unwrap_or_else(|p| p.into_inner());
        let d = tempfile::tempdir().unwrap();
        let st = store::Store::open(&d.path().join("s.db")).unwrap();
        assert_eq!(status(d.path(), &st)["state"], "off");
        save_key(d.path(), Site::Demo, ID, &ed_pem()).unwrap();
        assert_eq!(status(d.path(), &st)["state"], "untested");
        let stamp = || key_stamp(d.path(), Site::Demo);
        assert!(keep(
            d.path(),
            &st,
            &say(
                Site::Demo,
                Err("Kalshi does not know this key ID on the Demo site".into()),
                stamp()
            ),
        ));
        let s = status(d.path(), &st);
        assert_eq!(s["state"], "failed");
        assert_eq!(
            s["reason"],
            "Kalshi does not know this key ID on the Demo site"
        );
        assert!(s["detail"].as_str().unwrap().contains("(Demo)"));
        assert!(s["tested_at"].is_string());
        let ok = say(
            Site::Demo,
            Ok(Balance {
                cents: 500,
                portfolio_cents: None,
                by_index: None,
            }),
            stamp(),
        );
        assert!(keep(d.path(), &st, &ok));
        assert_eq!(status(d.path(), &st)["state"], "ok");
        note_refused(Site::Demo, "Kalshi refused the key (401)");
        assert!(mark_refusals(d.path(), &st).is_some());
        assert_eq!(status(d.path(), &st)["state"], "failed");
        assert!(mark_refusals(d.path(), &st).is_none());
        let old = stamp();
        std::thread::sleep(std::time::Duration::from_millis(20));
        save_key(d.path(), Site::Demo, ID, &ed_pem()).unwrap();
        assert_eq!(status(d.path(), &st)["state"], "untested");
        assert!(!keep(
            d.path(),
            &st,
            &say(
                Site::Demo,
                Ok(Balance {
                    cents: 1,
                    portfolio_cents: None,
                    by_index: None,
                }),
                old
            )
        ));
        assert_eq!(status(d.path(), &st)["state"], "untested");
        save_key(d.path(), Site::Live, ID, &ed_pem()).unwrap();
        choose_site(&st, Site::Live).unwrap();
        assert_eq!(status(d.path(), &st)["state"], "untested");
        let text = status(d.path(), &st).to_string();
        assert!(!text.contains(ID) && !text.contains("BEGIN"));
    }
}
