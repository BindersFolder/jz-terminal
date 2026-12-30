use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

pub const DIR: &str = "schwab";
const APP: &str = "app.key";
const TOKENS: &str = "tokens.key";
const CALLBACK: &str = "callback";
const MARKS: &str = "marks.json";
const TRADING_COUNT: &str = "trading.count";
const LIMITS_COUNT: &str = "limits.count";

pub const DEFAULT_CALLBACK: &str = "https://terminal.example.ts.net/schwab/callback";
pub const CALLBACKS: [&str; 2] = [DEFAULT_CALLBACK, "https://127.0.0.1"];

pub type Result<T> = std::result::Result<T, String>;

pub struct App {
    pub(crate) id: Zeroizing<String>,
    pub(crate) secret: Zeroizing<String>,
}

impl std::fmt::Debug for App {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("App")
    }
}

#[derive(Serialize, Deserialize)]
struct AppFile {
    client_id: String,
    client_secret: String,
}

#[derive(Clone)]
pub struct Tokens {
    pub(crate) access_token: String,
    pub(crate) refresh_token: String,
    pub access_until: DateTime<Utc>,
    pub refresh_until: DateTime<Utc>,
    pub signed_in_at: DateTime<Utc>,
}

#[derive(Serialize, Deserialize)]
struct TokensFile {
    access_token: String,
    refresh_token: String,
    access_until: DateTime<Utc>,
    refresh_until: DateTime<Utc>,
    signed_in_at: DateTime<Utc>,
}

impl Drop for TokensFile {
    fn drop(&mut self) {
        use zeroize::Zeroize as _;
        self.access_token.zeroize();
        self.refresh_token.zeroize();
    }
}

impl std::fmt::Debug for Tokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tokens")
            .field("access_until", &self.access_until)
            .field("refresh_until", &self.refresh_until)
            .finish()
    }
}

impl Drop for Tokens {
    fn drop(&mut self) {
        use zeroize::Zeroize as _;
        self.access_token.zeroize();
        self.refresh_token.zeroize();
    }
}

#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
pub struct Marks {
    #[serde(default)]
    pub renew_failed: Option<String>,
    #[serde(default)]
    pub renew_failed_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub renew_refused_since: Option<DateTime<Utc>>,
    #[serde(default)]
    pub renew_tried_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub renew_told: bool,
    #[serde(default)]
    pub ended_why: Option<String>,
    #[serde(default)]
    pub told_soon: Option<DateTime<Utc>>,
    #[serde(default)]
    pub told_ended: Option<DateTime<Utc>>,
    #[serde(default)]
    pub helper: Option<String>,
    #[serde(default)]
    pub helper_seen: Option<DateTime<Utc>>,
}

impl Marks {
    pub fn fresh(root: &Path) -> Self {
        Self {
            helper_seen: marks(root).helper_seen,
            ..Self::default()
        }
    }
}

fn dir(root: &Path) -> PathBuf {
    root.join(DIR)
}

pub fn clean(v: &str) -> Option<&str> {
    let v = v.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
    (!v.is_empty() && v.chars().all(|c| c.is_ascii_graphic())).then_some(v)
}

pub fn save_app(root: &Path, id: &str, secret: &str) -> Result<()> {
    let (Some(id), Some(secret)) = (clean(id), clean(secret)) else {
        return Err("the Client ID and the Client Secret are both needed, each without spaces inside; nothing was written".into());
    };
    let text = Zeroizing::new(
        serde_json::to_string(&AppFile {
            client_id: id.into(),
            client_secret: secret.into(),
        })
        .map_err(|_| "not written".to_string())?,
    );
    write_private(root, APP, &text)
}

const LOCK: &str = ".lock";

pub struct Held {
    _file: std::fs::File,
}

pub fn hold(root: &Path) -> Result<Held> {
    let d = private_dir(root)?;
    let mut o = std::fs::OpenOptions::new();
    o.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        o.mode(0o600);
    }
    let f = o
        .open(d.join(LOCK))
        .map_err(|_| format!("{DIR}/{LOCK} could not be opened"))?;
    f.lock()
        .map_err(|_| format!("{DIR}/{LOCK} could not be held"))?;
    Ok(Held { _file: f })
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Saved {
    Same,
    New,
    WouldEnd,
}

pub fn set_app(root: &Path, id: &str, secret: &str) -> Result<Saved> {
    save_pair(root, id, secret, true)
}

pub fn save_pair(root: &Path, id: &str, secret: &str, confirmed: bool) -> Result<Saved> {
    let _held = hold(root)?;
    if let (Some(i), Some(s), Some(old)) = (clean(id), clean(secret), app(root))
        && crate::auth::same(i.as_bytes(), old.id.as_bytes())
        && crate::auth::same(s.as_bytes(), old.secret.as_bytes())
    {
        crate::helper::fill_missing(root)?;
        return Ok(Saved::Same);
    }
    if !confirmed && clean(id).is_some() && clean(secret).is_some() && tokens(root).is_some() {
        return Ok(Saved::WouldEnd);
    }
    save_app(root, id, secret)?;
    forget_tokens(root).map_err(|e| {
        format!("the new Client ID and Secret were saved, but the old sign-in could not be forgotten ({e}): press Sign out on Setup")
    })?;
    let marks = Marks {
        helper: crate::helper::write_credentials(root).err(),
        ..Marks::fresh(root)
    };
    let _ = save_marks(root, &marks);
    Ok(Saved::New)
}

pub const KEYS_MAX: u64 = 8192;

pub fn keys_from(root: &Path, input: impl std::io::Read, terminal: bool) -> Result<()> {
    use std::io::Read as _;
    if terminal {
        return Err("refused: standard input is a terminal; pipe in two lines, the Client ID then the Client Secret; nothing was saved".into());
    }
    let mut buf = Zeroizing::new(Vec::new());
    input
        .take(KEYS_MAX + 1)
        .read_to_end(&mut buf)
        .map_err(|_| "standard input could not be read; nothing was saved".to_string())?;
    if buf.len() as u64 > KEYS_MAX {
        return Err("too much on standard input for two lines; nothing was saved".into());
    }
    let text = std::str::from_utf8(&buf)
        .map_err(|_| "standard input is not text; nothing was saved".to_string())?;
    let mut lines: Vec<&str> = text.lines().collect();
    while lines.last().is_some_and(|l| l.trim().is_empty()) {
        lines.pop();
    }
    if lines.len() != 2 {
        return Err(
            "expected exactly two lines, the Client ID then the Client Secret; nothing was saved"
                .into(),
        );
    }
    set_app(root, lines[0], lines[1]).map(|_| ())
}

pub fn app(root: &Path) -> Option<App> {
    let text = Zeroizing::new(read_private(root, APP)?);
    let f: AppFile = serde_json::from_str(&text).ok()?;
    let out = App {
        id: Zeroizing::new(f.client_id.clone()),
        secret: Zeroizing::new(f.client_secret.clone()),
    };
    let mut f = f;
    use zeroize::Zeroize as _;
    f.client_id.zeroize();
    f.client_secret.zeroize();
    Some(out)
}

pub fn app_saved(root: &Path) -> bool {
    dir(root).join(APP).exists()
}

pub fn save_tokens(root: &Path, t: &Tokens) -> Result<()> {
    let f = TokensFile {
        access_token: t.access_token.clone(),
        refresh_token: t.refresh_token.clone(),
        access_until: t.access_until,
        refresh_until: t.refresh_until,
        signed_in_at: t.signed_in_at,
    };
    let text = Zeroizing::new(serde_json::to_string(&f).map_err(|_| "not written".to_string())?);
    write_private(root, TOKENS, &text)
}

#[cfg(feature = "fake")]
pub fn save_fake_tokens(root: &Path) -> Result<()> {
    let now = Utc::now();
    save_tokens(
        root,
        &Tokens {
            access_token: "ACCESS-TOKEN-VALUE-0001".into(),
            refresh_token: "REFRESH-TOKEN-VALUE-0001".into(),
            access_until: now + chrono::Duration::seconds(1800),
            refresh_until: now + chrono::Duration::days(6),
            signed_in_at: now - chrono::Duration::days(1),
        },
    )
}

pub fn tokens(root: &Path) -> Option<Tokens> {
    let text = Zeroizing::new(read_private(root, TOKENS)?);
    let f: TokensFile = serde_json::from_str(&text).ok()?;
    Some(Tokens {
        access_token: f.access_token.clone(),
        refresh_token: f.refresh_token.clone(),
        access_until: f.access_until,
        refresh_until: f.refresh_until,
        signed_in_at: f.signed_in_at,
    })
}

pub fn forget_tokens(root: &Path) -> Result<()> {
    let helper = crate::helper::forget(root);
    match std::fs::remove_file(dir(root).join(TOKENS)) {
        Ok(()) => helper,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => helper,
        Err(_) => Err("the tokens could not be removed".into()),
    }
}

pub fn forget_app(root: &Path) -> Result<()> {
    let _held = hold(root)?;
    forget_tokens(root)?;
    match std::fs::remove_file(dir(root).join(APP)) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err(format!("{DIR}/{APP} could not be removed")),
    }
    crate::helper::forget_credentials(root)
}

pub fn callback(root: &Path) -> String {
    std::fs::read_to_string(dir(root).join(CALLBACK))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_CALLBACK.to_string())
}

/// A callback address: https, no spaces, no query or fragment, at most
/// 255 characters (Schwab's limit for all of an app's addresses).
pub fn callback_ok(v: &str) -> Option<&str> {
    let v = clean(v)?;
    (v.starts_with("https://") && v.len() > 8 && v.len() <= 255 && !v.contains(['?', '#']))
        .then_some(v)
}

pub fn save_callback(root: &Path, v: &str) -> Result<()> {
    let Some(v) = callback_ok(v) else {
        return Err("a callback address starts with https://, has no ? or #, and is exactly what is registered on the Schwab app; nothing was written".into());
    };
    write_private(root, CALLBACK, &format!("{v}\n"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Counted {
    Trading,
    Limits,
}

impl Counted {
    fn file(self) -> &'static str {
        match self {
            Counted::Trading => TRADING_COUNT,
            Counted::Limits => LIMITS_COUNT,
        }
    }
}

pub fn count(root: &Path, which: Counted) -> Option<i64> {
    if !dir(root).join(which.file()).exists() {
        return Some(0);
    }
    read_private(root, which.file())?
        .trim()
        .parse()
        .ok()
        .filter(|n| *n >= 0)
}

pub fn set_count(root: &Path, which: Counted, n: i64) -> Result<()> {
    write_private(root, which.file(), &format!("{n}\n"))
}

pub fn marks(root: &Path) -> Marks {
    read_private(root, MARKS)
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

pub fn save_marks(root: &Path, m: &Marks) -> Result<()> {
    write_private(
        root,
        MARKS,
        &serde_json::to_string(m).map_err(|_| "not written".to_string())?,
    )
}

fn read_private(root: &Path, name: &str) -> Option<String> {
    read_in(&dir(root), name)
}

pub(crate) fn read_in(d: &Path, name: &str) -> Option<String> {
    let p = d.join(name);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let m = std::fs::metadata(&p).ok()?.permissions().mode();
        if m & 0o077 != 0 {
            return None;
        }
    }
    std::fs::read_to_string(p).ok()
}

fn write_private(root: &Path, name: &str, text: &str) -> Result<()> {
    write_in(&private_dir(root)?, DIR, name, text)
}

pub(crate) fn private_dir(root: &Path) -> Result<PathBuf> {
    let d = dir(root);
    std::fs::create_dir_all(&d).map_err(|_| format!("{DIR}/ could not be made"))?;
    restrict(&d, 0o700)?;
    Ok(d)
}

pub(crate) fn write_in(d: &Path, shown: &str, name: &str, text: &str) -> Result<()> {
    use std::io::Write as _;
    std::fs::create_dir_all(d).map_err(|_| format!("{shown}/ could not be made"))?;
    restrict(d, 0o700)?;
    let tmp = d.join(temp_name(name));
    let _ = std::fs::remove_file(&tmp);
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        o.mode(0o600);
    }
    let written = (|| -> std::io::Result<()> {
        let mut f = o.open(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        drop(f);
        restrict(&tmp, 0o600).map_err(std::io::Error::other)?;
        std::fs::rename(&tmp, d.join(name))
    })();
    written.map_err(|_| {
        let _ = std::fs::remove_file(&tmp);
        format!("{shown}/{name} could not be written")
    })
}

/// The temporary file's name: a secret's still ends in `.key`, so the
/// build box's exclude list keeps it out too.
fn temp_name(name: &str) -> String {
    match name.strip_suffix(".key") {
        Some(stem) => format!("{stem}.new.key"),
        None => format!("{name}.new"),
    }
}

#[cfg(unix)]
fn restrict(p: &Path, mode: u32) -> Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode))
        .map_err(|_| "a mode could not be set".to_string())
}

#[cfg(not(unix))]
fn restrict(_: &Path, _: u32) -> Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_app_is_kept_owner_only_and_read_back() {
        let d = tempfile::tempdir().unwrap();
        assert!(app(d.path()).is_none());
        assert!(save_app(d.path(), "  ", "s").is_err());
        assert!(save_app(d.path(), "a b", "s").is_err());
        let long = "x".repeat(300);
        save_app(d.path(), &format!(" {long}\n"), "\tsecret-1\r\n").unwrap();
        let a = app(d.path()).unwrap();
        assert_eq!(a.id.as_str(), long);
        assert_eq!(a.secret.as_str(), "secret-1");
        for bad in ["ab\u{200b}cd", "ab\u{00a0}cd", "abé", "ab\u{feff}cd"] {
            assert!(clean(bad).is_none(), "{bad:?}");
        }
        assert_eq!(clean("\u{feff}abc "), Some("abc"));
        assert_eq!(format!("{a:?}"), "App");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let m = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(m(&d.path().join(DIR)), 0o700);
            assert_eq!(m(&d.path().join(DIR).join(APP)), 0o600);
            std::fs::set_permissions(
                d.path().join(DIR).join(APP),
                std::fs::Permissions::from_mode(0o644),
            )
            .unwrap();
            assert!(
                app(d.path()).is_none(),
                "a file others can read is not used"
            );
        }
    }

    #[test]
    fn forget_app_removes_the_pair_the_sign_in_and_the_helper_s_copies_and_nothing_else() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        save_app(root, "made-up-client-id-1", "made-up-client-secret-1").unwrap();
        let now = Utc::now();
        let t = Tokens {
            access_token: "made-up-access-1".into(),
            refresh_token: "made-up-refresh-1".into(),
            access_until: now,
            refresh_until: now,
            signed_in_at: now,
        };
        save_tokens(root, &t).unwrap();
        crate::helper::signed_in(root, &t, now).unwrap();
        save_callback(root, CALLBACKS[1]).unwrap();
        set_count(root, Counted::Trading, 7).unwrap();
        let kept = [
            dir(root).join(CALLBACK),
            dir(root).join(TRADING_COUNT),
            crate::helper::gate_dir(root).join(crate::helper::GATE_KEY),
        ];
        let before: Vec<Vec<u8>> = kept.iter().map(|p| std::fs::read(p).unwrap()).collect();
        forget_app(root).unwrap();
        for gone in [
            dir(root).join(APP),
            dir(root).join(TOKENS),
            crate::helper::dir(root).join(crate::helper::CREDENTIALS),
            crate::helper::dir(root).join(crate::helper::TOKEN),
        ] {
            assert!(!gone.exists(), "{gone:?} is gone");
        }
        let after: Vec<Vec<u8>> = kept.iter().map(|p| std::fs::read(p).unwrap()).collect();
        assert_eq!(
            before, after,
            "the callback, the count and the gate's key stay"
        );
        assert!(!app_saved(root));
        assert!(tokens(root).is_none());
        forget_app(root).unwrap();
    }

    #[test]
    fn a_secret_s_temporary_file_ends_in_key_and_a_failed_write_leaves_none() {
        assert_eq!(temp_name(APP), "app.new.key");
        assert_eq!(temp_name(TOKENS), "tokens.new.key");
        assert_eq!(temp_name(MARKS), "marks.json.new");
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join(DIR).join(APP).join("x")).unwrap();
        assert!(save_app(d.path(), "id", "secret").is_err());
        let left: Vec<String> = std::fs::read_dir(d.path().join(DIR))
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(left, vec![APP.to_string()], "no temporary file left");
    }

    #[test]
    fn two_lines_on_standard_input_save_the_pair_as_setup_does() {
        let (id, secret) = ("ID-FROM-STDIN-0001", "SECRET-FROM-STDIN-0001");
        let d = tempfile::tempdir().unwrap();
        let now = Utc::now();
        save_tokens(
            d.path(),
            &Tokens {
                access_token: "a".into(),
                refresh_token: "r".into(),
                access_until: now,
                refresh_until: now,
                signed_in_at: now,
            },
        )
        .unwrap();
        let input = format!("  {id} \r\n\t{secret}\n\n");
        keys_from(d.path(), input.as_bytes(), false).unwrap();
        let a = app(d.path()).unwrap();
        assert_eq!((a.id.as_str(), a.secret.as_str()), (id, secret));
        assert!(
            tokens(d.path()).is_none(),
            "the old sign-in is forgotten, as on Setup"
        );
        let e = tempfile::tempdir().unwrap();
        set_app(e.path(), id, secret).unwrap();
        assert_eq!(
            std::fs::read(d.path().join(DIR).join(APP)).unwrap(),
            std::fs::read(e.path().join(DIR).join(APP)).unwrap()
        );
    }

    #[test]
    fn a_terminal_or_the_wrong_number_of_lines_saves_nothing_and_says_no_value() {
        let (id, secret) = ("ID-FROM-STDIN-0002", "SECRET-FROM-STDIN-0002");
        for (input, terminal) in [
            (format!("{id}\n{secret}\n"), true),
            (format!("{id}\n"), false),
            (format!("{id}{secret}"), false),
            (format!("{id}\n{secret}\nthird\n"), false),
            (format!("{id}\n\n{secret}\n"), false),
            (format!("{id} x\n{secret}\n"), false),
            (String::new(), false),
            ("x\n".repeat(5000), false),
        ] {
            let d = tempfile::tempdir().unwrap();
            let e = keys_from(d.path(), input.as_bytes(), terminal).unwrap_err();
            assert!(!app_saved(d.path()), "{e}");
            for v in [id, secret, "18", "22", "x x"] {
                assert!(!e.contains(v), "{v} in {e}");
            }
        }
    }

    #[test]
    fn saving_the_same_pair_keeps_the_sign_in_and_a_different_one_asks_first() {
        let d = tempfile::tempdir().unwrap();
        save_app(d.path(), "ID-1", "S-1").unwrap();
        let now = Utc::now();
        save_tokens(
            d.path(),
            &Tokens {
                access_token: "a".into(),
                refresh_token: "r".into(),
                access_until: now,
                refresh_until: now + chrono::Duration::days(7),
                signed_in_at: now,
            },
        )
        .unwrap();
        assert_eq!(
            save_pair(d.path(), " ID-1\n", "S-1\r\n", false).unwrap(),
            Saved::Same
        );
        assert!(tokens(d.path()).is_some());
        assert!(
            crate::helper::dir(d.path())
                .join(crate::helper::CREDENTIALS)
                .exists()
        );
        assert_eq!(set_app(d.path(), "ID-1", "S-1").unwrap(), Saved::Same);
        assert!(tokens(d.path()).is_some());
        assert_eq!(
            save_pair(d.path(), "ID-1", "S-2", false).unwrap(),
            Saved::WouldEnd
        );
        assert_eq!(app(d.path()).unwrap().secret.as_str(), "S-1");
        assert!(tokens(d.path()).is_some());
        assert_eq!(
            save_pair(d.path(), "ID-1", "S-2", true).unwrap(),
            Saved::New
        );
        assert_eq!(app(d.path()).unwrap().secret.as_str(), "S-2");
        assert!(tokens(d.path()).is_none());
        assert_eq!(
            save_pair(d.path(), "ID-3", "S-3", false).unwrap(),
            Saved::New
        );
        assert!(save_pair(d.path(), "ID 3", "S-3", false).is_err());
    }

    #[test]
    fn a_new_pair_waits_for_a_renewal_in_flight() {
        let d = tempfile::tempdir().unwrap();
        save_app(d.path(), "ID-1", "S-1").unwrap();
        let held = hold(d.path()).unwrap();
        let root = d.path().to_path_buf();
        let (tx, rx) = std::sync::mpsc::channel();
        let t = std::thread::spawn(move || {
            set_app(&root, "ID-2", "S-2").unwrap();
            tx.send(()).unwrap();
        });
        let wait = std::time::Duration::from_millis(300);
        assert!(rx.recv_timeout(wait).is_err(), "it waits");
        drop(held);
        t.join().unwrap();
        assert!(rx.recv().is_ok());
        assert_eq!(app(d.path()).unwrap().id.as_str(), "ID-2");
    }

    #[test]
    fn the_callback_starts_at_the_terminal_s_own_address() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(callback(d.path()), DEFAULT_CALLBACK);
        assert!(save_callback(d.path(), "http://127.0.0.1").is_err());
        assert!(save_callback(d.path(), "https://127.0.0.1/?x").is_err());
        save_callback(d.path(), " https://127.0.0.1 ").unwrap();
        assert_eq!(callback(d.path()), "https://127.0.0.1");
    }

    #[test]
    fn signing_out_forgets_the_tokens_not_the_app() {
        let d = tempfile::tempdir().unwrap();
        save_app(d.path(), "id", "secret").unwrap();
        let now = Utc::now();
        save_tokens(
            d.path(),
            &Tokens {
                access_token: "a".into(),
                refresh_token: "r".into(),
                access_until: now,
                refresh_until: now,
                signed_in_at: now,
            },
        )
        .unwrap();
        assert!(tokens(d.path()).is_some());
        forget_tokens(d.path()).unwrap();
        assert!(tokens(d.path()).is_none());
        assert!(app(d.path()).is_some());
        assert!(
            !format!(
                "{:?}",
                Tokens {
                    access_token: "AAA".into(),
                    refresh_token: "RRR".into(),
                    access_until: now,
                    refresh_until: now,
                    signed_in_at: now,
                }
            )
            .contains("AAA")
        );
    }
}
