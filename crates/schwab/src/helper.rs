use std::path::{Path, PathBuf};

use chrono::{DateTime, TimeZone as _, Utc};
use serde_json::{Value, json};
use zeroize::Zeroizing;

use crate::keep::{self, Tokens};

pub const DIR: &str = "mcp";
pub const CREDENTIALS: &str = "credentials.yaml";
pub const TOKEN: &str = "token.json";
pub const RESTART: &str = "restart";
pub const GATE_DIR: &str = "gate";
pub const GATE_KEY: &str = "key";
pub const MAX_AGE: chrono::Duration = chrono::Duration::days(5);

pub type Result<T> = std::result::Result<T, String>;

pub fn dir(root: &Path) -> PathBuf {
    root.join(keep::DIR).join(DIR)
}

pub fn gate_dir(root: &Path) -> PathBuf {
    root.join(keep::DIR).join(GATE_DIR)
}

pub fn ensure_gate_key(root: &Path) -> Result<()> {
    if gate_key(root).is_some() {
        return Ok(());
    }
    let mut b = [0u8; 32];
    getrandom::getrandom(&mut b).map_err(|_| "no random value could be made".to_string())?;
    let k = Zeroizing::new(b.iter().map(|x| format!("{x:02x}")).collect::<String>());
    keep::private_dir(root)?;
    keep::write_in(
        &gate_dir(root),
        &format!("{}/{GATE_DIR}", keep::DIR),
        GATE_KEY,
        &k,
    )
}

pub fn gate_key(root: &Path) -> Option<String> {
    let k = keep::read_in(&gate_dir(root), GATE_KEY)?;
    let k = k.trim();
    (k.len() == 64 && k.bytes().all(|b| b.is_ascii_hexdigit())).then(|| k.to_string())
}

fn shown() -> String {
    format!("{}/{DIR}", keep::DIR)
}

fn write(root: &Path, name: &str, text: &str) -> Result<()> {
    keep::private_dir(root)?;
    keep::write_in(&dir(root), &shown(), name, text)
}

fn quoted(v: &str) -> String {
    format!("'{}'", v.replace('\'', "''"))
}

pub fn write_credentials(root: &Path) -> Result<()> {
    credentials_file(root)?;
    mark_restart(root)
}

fn credentials_file(root: &Path) -> Result<()> {
    ensure_gate_key(root)?;
    credentials_only(root)
}

pub fn ensure_credentials(root: &Path) -> Result<bool> {
    if !keep::app_saved(root) {
        return Ok(false);
    }
    let _held = keep::hold(root)?;
    fill_missing(root)
}

pub(crate) fn fill_missing(root: &Path) -> Result<bool> {
    let creds = dir(root).join(CREDENTIALS).exists();
    let key = gate_dir(root).join(GATE_KEY).exists();
    if !key {
        ensure_gate_key(root)?;
    }
    if !creds {
        credentials_only(root)?;
    }
    Ok(!(creds && key))
}

fn credentials_only(root: &Path) -> Result<()> {
    let Some(app) = keep::app(root) else {
        return Err("the Client ID and Client Secret are not saved".into());
    };
    let text = Zeroizing::new(format!(
        "---\nclient_id: {}\nclient_secret: {}\n",
        quoted(&app.id),
        quoted(&app.secret)
    ));
    write(root, CREDENTIALS, &text)
}

pub fn write_token(root: &Path, t: &Tokens, now: DateTime<Utc>) -> Result<()> {
    let left = (t.access_until - now).num_seconds().max(0);
    let v = Zeroizing::new(
        json!({
            "creation_timestamp": t.signed_in_at.timestamp(),
            "token": {
                "access_token": t.access_token,
                "refresh_token": t.refresh_token,
                "token_type": "Bearer",
                "expires_in": left,
                "expires_at": t.access_until.timestamp(),
            },
        })
        .to_string(),
    );
    write(root, TOKEN, &v)
}

pub fn signed_in(root: &Path, t: &Tokens, now: DateTime<Utc>) -> Result<()> {
    credentials_file(root)?;
    write_token(root, t, now)?;
    mark_restart(root)
}

pub fn forget(root: &Path) -> Result<()> {
    match std::fs::remove_file(dir(root).join(TOKEN)) {
        Ok(()) => mark_restart(root),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(format!("{}/{TOKEN} could not be removed", shown())),
    }
}

pub fn forget_credentials(root: &Path) -> Result<()> {
    match std::fs::remove_file(dir(root).join(CREDENTIALS)) {
        Ok(()) => mark_restart(root),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(format!("{}/{CREDENTIALS} could not be removed", shown())),
    }
}

pub fn mark_restart(root: &Path) -> Result<()> {
    use std::io::Write as _;
    keep::private_dir(root)?;
    let d = dir(root);
    std::fs::create_dir_all(&d).map_err(|_| format!("{}/ could not be made", shown()))?;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        o.mode(0o600);
    }
    o.open(d.join(RESTART))
        .and_then(|mut f| writeln!(f, "{}", Utc::now().to_rfc3339()))
        .map_err(|_| format!("{}/{RESTART} could not be written", shown()))
}

struct Theirs {
    created: i64,
    access: Zeroizing<String>,
    refresh: Zeroizing<String>,
    access_until: DateTime<Utc>,
}

fn theirs(root: &Path) -> Option<Theirs> {
    let text = Zeroizing::new(keep::read_in(&dir(root), TOKEN)?);
    let v: Value = serde_json::from_str(&text).ok()?;
    let t = &v["token"];
    let until = t["expires_at"].as_f64()?;
    Some(Theirs {
        created: v["creation_timestamp"].as_i64()?,
        access: Zeroizing::new(t["access_token"].as_str()?.to_string()),
        refresh: Zeroizing::new(t["refresh_token"].as_str()?.to_string()),
        access_until: Utc.timestamp_opt(until as i64, 0).single()?,
    })
}

pub fn adopt(root: &Path) -> bool {
    let Ok(_held) = keep::hold(root) else {
        return false;
    };
    let (Some(ours), Some(t)) = (keep::tokens(root), theirs(root)) else {
        return false;
    };
    if t.created != ours.signed_in_at.timestamp() || t.access_until <= ours.access_until {
        return false;
    }
    if t.access.is_empty() || t.refresh.is_empty() {
        return false;
    }
    let mut n = ours.clone();
    n.access_token = t.access.to_string();
    n.refresh_token = t.refresh.to_string();
    n.access_until = t.access_until;
    keep::save_tokens(root, &n).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(at: DateTime<Utc>) -> Tokens {
        Tokens {
            access_token: "ACCESS-1".into(),
            refresh_token: "REFRESH-1".into(),
            access_until: at + chrono::Duration::minutes(30),
            refresh_until: at + chrono::Duration::days(7),
            signed_in_at: at,
        }
    }

    #[cfg(unix)]
    fn mode(p: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::metadata(p).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn the_two_files_are_in_the_helper_s_formats_and_owner_only() {
        let d = tempfile::tempdir().unwrap();
        keep::save_app(d.path(), "ID-1", "SE'CRET-1").unwrap();
        let now = Utc.with_ymd_and_hms(2026, 11, 30, 15, 0, 0).unwrap();
        signed_in(d.path(), &tokens(now), now).unwrap();
        let c = std::fs::read_to_string(dir(d.path()).join(CREDENTIALS)).unwrap();
        assert_eq!(c, "---\nclient_id: 'ID-1'\nclient_secret: 'SE''CRET-1'\n");
        let t: Value =
            serde_json::from_str(&std::fs::read_to_string(dir(d.path()).join(TOKEN)).unwrap())
                .unwrap();
        assert_eq!(t["creation_timestamp"], now.timestamp());
        assert_eq!(t["token"]["access_token"], "ACCESS-1");
        assert_eq!(t["token"]["refresh_token"], "REFRESH-1");
        assert_eq!(t["token"]["expires_at"], now.timestamp() + 1800);
        assert_eq!(t["token"]["expires_in"], 1800);
        assert_eq!(t["token"]["token_type"], "Bearer");
        assert!(dir(d.path()).join(RESTART).exists());
        #[cfg(unix)]
        {
            assert_eq!(mode(&d.path().join(keep::DIR)), 0o700);
            assert_eq!(mode(&dir(d.path())), 0o700);
            for f in [CREDENTIALS, TOKEN, RESTART] {
                assert_eq!(mode(&dir(d.path()).join(f)), 0o600, "{f}");
            }
        }
        let left: Vec<String> = std::fs::read_dir(dir(d.path()))
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        assert!(left.iter().all(|n| !n.contains(".new")), "{left:?}");
    }

    #[test]
    fn the_gate_key_is_made_once_owner_only_and_apart_from_the_helper_s_folder() {
        let d = tempfile::tempdir().unwrap();
        assert!(gate_key(d.path()).is_none());
        keep::save_app(d.path(), "ID-1", "S-1").unwrap();
        signed_in(d.path(), &tokens(Utc::now()), Utc::now()).unwrap();
        let k = gate_key(d.path()).unwrap();
        assert_eq!(k.len(), 64);
        ensure_gate_key(d.path()).unwrap();
        assert_eq!(gate_key(d.path()).unwrap(), k, "made once");
        assert!(!dir(d.path()).join(GATE_KEY).exists());
        assert!(!gate_dir(d.path()).starts_with(dir(d.path())));
        #[cfg(unix)]
        {
            assert_eq!(mode(&gate_dir(d.path())), 0o700);
            assert_eq!(mode(&gate_dir(d.path()).join(GATE_KEY)), 0o600);
        }
        keep::forget_tokens(d.path()).unwrap();
        assert_eq!(gate_key(d.path()).unwrap(), k);
    }

    #[test]
    fn at_start_a_missing_credentials_file_or_gate_key_is_written_from_the_saved_pair() {
        let d = tempfile::tempdir().unwrap();
        assert!(!ensure_credentials(d.path()).unwrap(), "nothing saved");
        keep::save_app(d.path(), "ID-1", "S-1").unwrap();
        assert!(ensure_credentials(d.path()).unwrap());
        let c = std::fs::read_to_string(dir(d.path()).join(CREDENTIALS)).unwrap();
        assert_eq!(c, "---\nclient_id: 'ID-1'\nclient_secret: 'S-1'\n");
        let k = gate_key(d.path()).unwrap();
        assert!(!ensure_credentials(d.path()).unwrap(), "both there");
        assert_eq!(gate_key(d.path()).unwrap(), k);
        std::fs::remove_file(dir(d.path()).join(CREDENTIALS)).unwrap();
        let kf = gate_dir(d.path()).join(GATE_KEY);
        std::fs::write(&kf, "not a key").unwrap();
        assert!(ensure_credentials(d.path()).unwrap());
        assert_eq!(std::fs::read_to_string(&kf).unwrap(), "not a key");
        assert!(dir(d.path()).join(CREDENTIALS).exists());
        #[cfg(unix)]
        assert_eq!(mode(&dir(d.path()).join(CREDENTIALS)), 0o600);
        assert!(!dir(d.path()).join(RESTART).exists());
    }

    #[test]
    fn saving_a_new_pair_writes_the_helper_s_credentials_and_forgets_its_token() {
        let d = tempfile::tempdir().unwrap();
        keep::save_app(d.path(), "ID-1", "S-1").unwrap();
        let now = Utc::now();
        keep::save_tokens(d.path(), &tokens(now)).unwrap();
        signed_in(d.path(), &tokens(now), now).unwrap();
        keep::set_app(d.path(), "ID-2", "S-2").unwrap();
        let c = std::fs::read_to_string(dir(d.path()).join(CREDENTIALS)).unwrap();
        assert!(c.contains("'ID-2'") && c.contains("'S-2'"), "{c}");
        assert!(!dir(d.path()).join(TOKEN).exists());
        assert_eq!(keep::marks(d.path()).helper, None);
    }

    #[test]
    fn signing_out_removes_the_helper_s_token_and_marks_a_restart() {
        let d = tempfile::tempdir().unwrap();
        keep::save_app(d.path(), "ID-1", "S-1").unwrap();
        let now = Utc::now();
        keep::save_tokens(d.path(), &tokens(now)).unwrap();
        signed_in(d.path(), &tokens(now), now).unwrap();
        std::fs::remove_file(dir(d.path()).join(RESTART)).unwrap();
        keep::forget_tokens(d.path()).unwrap();
        assert!(!dir(d.path()).join(TOKEN).exists());
        assert!(dir(d.path()).join(RESTART).exists());
        assert!(dir(d.path()).join(CREDENTIALS).exists());
    }

    #[test]
    fn the_helper_s_own_renewal_is_taken_only_for_the_same_sign_in() {
        let d = tempfile::tempdir().unwrap();
        let at = Utc.with_ymd_and_hms(2026, 11, 30, 15, 0, 0).unwrap();
        keep::save_tokens(d.path(), &tokens(at)).unwrap();
        let later = at + chrono::Duration::minutes(40);
        let mut renewed = tokens(at);
        renewed.access_token = "ACCESS-2".into();
        renewed.access_until = later + chrono::Duration::minutes(30);
        write_token(d.path(), &renewed, later).unwrap();
        assert!(adopt(d.path()));
        let t = keep::tokens(d.path()).unwrap();
        assert_eq!(t.access_token, "ACCESS-2");
        assert_eq!(t.access_until, renewed.access_until);
        assert_eq!(t.refresh_until, at + chrono::Duration::days(7));
        assert!(!adopt(d.path()), "nothing newer");
        let mut other = tokens(at + chrono::Duration::hours(1));
        other.access_until = later + chrono::Duration::hours(2);
        write_token(d.path(), &other, later).unwrap();
        assert!(!adopt(d.path()));
        std::fs::write(dir(d.path()).join(TOKEN), "{\"creation_tim").unwrap();
        assert!(!adopt(d.path()));
    }
}
