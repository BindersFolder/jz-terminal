use std::io::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

pub const DIR: &str = "gateway/live";
const USER: &str = "user.env";
const PASSWORD: &str = "password";

pub fn dir(root: &Path) -> PathBuf {
    root.join(DIR)
}

pub fn username_ok(v: &str) -> bool {
    (1..=64).contains(&v.len())
        && v.chars()
            .all(|c| c.is_ascii_alphanumeric() || "_.-@".contains(c))
}

pub fn password_ok(v: &str) -> bool {
    (1..=128).contains(&v.chars().count()) && v.chars().all(|c| !c.is_control())
}

pub fn is_set(root: &Path) -> bool {
    let d = dir(root);
    d.join(USER).is_file() && d.join(PASSWORD).is_file()
}

pub fn set(root: &Path, username: &str, password: &str) -> Result<()> {
    if !username_ok(username) {
        bail!("that is not an IBKR username's shape; nothing was kept");
    }
    if !password_ok(password) {
        bail!("that is not a password's shape (1 to 128 characters, one line); nothing was kept");
    }
    let d = dir(root);
    std::fs::create_dir_all(&d).context("making gateway/live")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700))
            .context("gateway/live: owner only")?;
    }
    write_private(&d, USER, &format!("TWS_USERID={username}\n"))?;
    write_private(&d, PASSWORD, password)?;
    settings_dir(root)?;
    Ok(())
}

pub fn settings_dir(root: &Path) -> Result<PathBuf> {
    let p = dir(root).join(SETTINGS);
    std::fs::create_dir_all(&p).context("making gateway/live/tws_settings")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o700))
            .context("gateway/live/tws_settings: owner only")?;
    }
    Ok(p)
}

const SETTINGS: &str = "tws_settings";
pub const COMPOSE: &str = "gateway/docker-compose.live.yml";
pub const IMAGE_UID: u32 = 1000;

pub fn preflight(root: &Path) -> Vec<(bool, String)> {
    let mut out = vec![];
    let mut say = |ok: bool, w: &str| out.push((ok, w.to_string()));
    let text = std::fs::read_to_string(root.join(COMPOSE));
    let doc: Option<serde_yaml::Value> = text.ok().and_then(|t| serde_yaml::from_str(&t).ok());
    match &doc {
        None => say(
            false,
            "gateway/docker-compose.live.yml is missing or not YAML",
        ),
        Some(d) => {
            let svc = &d["services"]["ib-gateway-live"];
            let env = &svc["environment"];
            let s = |v: &serde_yaml::Value| v.as_str().map(str::to_string);
            let want = [
                ("TRADING_MODE", "live"),
                ("TWS_PASSWORD_FILE", "/run/secrets/live_password"),
                ("READ_ONLY_API", "no"),
                ("EXISTING_SESSION_DETECTED_ACTION", "secondary"),
                ("TWOFA_TIMEOUT_ACTION", "exit"),
                ("RELOGIN_AFTER_TWOFA_TIMEOUT", "no"),
                ("TWS_SETTINGS_PATH", "/home/ibgateway/tws_settings"),
            ];
            let env_ok = want.iter().all(|(k, v)| s(&env[*k]).as_deref() == Some(*v));
            say(
                env_ok,
                "compose: live mode, the password read as a file, Read-Only API off, never takes a session over or logs in again by itself",
            );
            say(
                s(&svc["container_name"]).as_deref() == Some("ib-gateway-live")
                    && s(&svc["restart"]).as_deref() == Some("no"),
                "compose: container ib-gateway-live, never restarted by itself",
            );
            let list = |v: &serde_yaml::Value| -> Vec<String> {
                v.as_sequence()
                    .map(|q| {
                        q.iter()
                            .filter_map(|x| x.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default()
            };
            say(
                list(&svc["ports"]) == ["127.0.0.1:4001:4003"],
                "compose: the live API on port 4001 of this machine only, no paper port, no VNC",
            );
            say(
                list(&svc["env_file"]) == ["./live/user.env"]
                    && list(&svc["volumes"])
                        == ["./live/tws_settings:/home/ibgateway/tws_settings"]
                    && s(&d["secrets"]["live_password"]["file"]).as_deref()
                        == Some("./live/password")
                    && list(&svc["secrets"]) == ["live_password"],
                "compose: the login from gateway/live/ (username file, password as a secret file), settings in gateway/live/tws_settings",
            );
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let d = dir(root);
        let me = std::fs::metadata(root).map(|m| m.uid()).ok();
        let check = |p: &Path, mode: u32, what: &str| -> (bool, String) {
            match std::fs::metadata(p) {
                Ok(m) => (
                    m.permissions().mode() & 0o777 == mode && Some(m.uid()) == me,
                    format!("{what}: this user's, mode {mode:o}"),
                ),
                Err(_) => (false, format!("{what}: not there yet")),
            }
        };
        let (a, w) = check(&d, 0o700, "gateway/live");
        say(a, &w);
        let (a, w) = check(&d.join(USER), 0o600, "the username file");
        say(a, &w);
        let (a, w) = check(&d.join(PASSWORD), 0o600, "the password file");
        say(a, &w);
        let (a, w) = check(
            &d.join(SETTINGS),
            0o700,
            "gateway/live/tws_settings (made here, never by docker as root)",
        );
        say(a, &w);
        say(
            me == Some(IMAGE_UID),
            "this user's id is the image's (1000): the container can read the password file and write its settings",
        );
    }
    out
}

pub const UNPROVEN: &[&str] = &[
    "docker itself: that this user may start and stop the container (no docker call is made here)",
    "that the image reads the password file and logs in, and the phone approval",
    "that IBC switches Read-Only API off on a first login with empty settings (paper's first login did not: error 321 on every order)",
    "which account the login is for (checked at login against the one first seen)",
    "whether the live login takes the market data from the paper Gateway (error 162)",
    "what IBKR does when your own app takes the session",
];

fn write_private(d: &Path, name: &str, text: &str) -> Result<()> {
    let tmp = d.join(format!(".{name}.new"));
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let mut f = o
        .open(&tmp)
        .with_context(|| format!("writing gateway/live/{name}"))?;
    f.write_all(text.as_bytes())
        .and_then(|_| f.sync_all())
        .with_context(|| format!("writing gateway/live/{name}"))?;
    std::fs::rename(&tmp, d.join(name)).with_context(|| format!("placing gateway/live/{name}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_login_is_kept_owner_only_and_never_read_back() {
        let t = tempfile_dir();
        assert!(!is_set(&t));
        assert!(set(&t, "bad user!", "x").is_err());
        assert!(!dir(&t).exists(), "nothing written on a refusal");
        set(&t, "jeszie_test", "a secret pass 1").unwrap();
        assert!(is_set(&t));
        assert!(
            dir(&t).join(SETTINGS).is_dir(),
            "the settings folder is made here"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&dir(&t)), 0o700);
            assert_eq!(mode(&dir(&t).join(USER)), 0o600);
            assert_eq!(mode(&dir(&t).join(PASSWORD)), 0o600);
        }
        set(&t, "second_user", "another pass 2").unwrap();
        let names: Vec<String> = std::fs::read_dir(dir(&t))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names.len(), 3, "{names:?}");
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn the_live_start_is_checked_dry_with_no_login_and_no_docker() {
        let t = tempfile_dir();
        let here = Path::new(env!("CARGO_MANIFEST_DIR"));
        std::fs::create_dir_all(t.join("gateway")).unwrap();
        std::fs::copy(
            here.join("tests/data/docker-compose.live.yml"),
            t.join(COMPOSE),
        )
        .unwrap();
        if let Ok(real) = std::fs::read_to_string(here.join("../..").join(COMPOSE)) {
            assert_eq!(real, std::fs::read_to_string(t.join(COMPOSE)).unwrap());
        }
        let before = preflight(&t);
        assert!(before.iter().take(4).all(|l| l.0), "{before:?}");
        #[cfg(unix)]
        assert!(before.iter().any(|l| !l.0 && l.1.contains("not there yet")));
        set(&t, "jeszie_test", "a secret pass 1").unwrap();
        let after = preflight(&t);
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let mine = std::fs::metadata(&t).unwrap().uid() == IMAGE_UID;
            let bad: Vec<_> = after.iter().filter(|l| !l.0).collect();
            if mine {
                assert!(bad.is_empty(), "{bad:?}");
            } else {
                assert_eq!(bad.len(), 1, "{bad:?}");
            }
        }
        for (_, w) in &after {
            assert!(
                !w.contains("jeszie_test") && !w.contains("a secret pass"),
                "{w}"
            );
        }
        let c = std::fs::read_to_string(t.join(COMPOSE)).unwrap();
        std::fs::write(
            t.join(COMPOSE),
            c.replace("127.0.0.1:4001:4003", "4001:4003"),
        )
        .unwrap();
        assert!(preflight(&t).iter().any(|l| !l.0 && l.1.contains("4001")));
        let _ = std::fs::remove_dir_all(&t);
    }

    fn tempfile_dir() -> PathBuf {
        let p = std::env::temp_dir().join(format!(
            "ts-live-login-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&p).unwrap();
        p
    }
}
