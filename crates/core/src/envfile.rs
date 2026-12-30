use std::io::Write as _;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, Result, bail};

pub const TEMP: &str = ".env.tmp-station";

/// One writer at a time, from reading .env to the rename: no change is
/// lost to a writer that read it before.
static WRITING: Mutex<()> = Mutex::new(());
static NEXT: AtomicU64 = AtomicU64::new(0);

pub const FIELDS: &[&str] = &[
    "TELEGRAM_BOT_TOKEN",
    "TELEGRAM_CHAT_ID",
    "BIGDATA_API_KEY",
    "BROWSERBASE_API_KEY",
    "BROWSERBASE_PROJECT_ID",
    "IBKR_PAPER_ACCOUNT",
    "FINNHUB_API_KEY",
    "WIREALPHA_API_KEY",
    "MARKETNEWSAPI_KEY",
    "ALPACA_KEY_ID",
    "ALPACA_SECRET_KEY",
    "ALPACA_LIVE_KEY_ID",
    "ALPACA_LIVE_SECRET_KEY",
    "WEBULL_APP_KEY",
    "WEBULL_APP_SECRET",
    "WEBULL_LIVE_APP_KEY",
    "WEBULL_LIVE_APP_SECRET",
];

pub const AI_FIELDS: &[&str] = &[
    "ANTHROPIC_API_KEY",
    "CLAUDE_MODEL",
    "OPENAI_API_KEY",
    "GEMINI_API_KEY",
    "VENICE_API_KEY",
    "VENICE_MODEL",
    "GROQ_API_KEY",
    "OLLAMA_BASE_URL",
    "OLLAMA_API_KEY",
    "OLLAMA_MODEL",
];

pub fn ai_key_ok(v: &str) -> bool {
    (8..=300).contains(&v.len())
        && v.chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-.:".contains(c))
}

pub fn ollama_url_ok(v: &str) -> bool {
    (v.starts_with("http://") || v.starts_with("https://"))
        && v.len() <= 240
        && v.chars()
            .all(|c| c.is_ascii_alphanumeric() || ":/.-_~".contains(c))
}

pub fn ai_model_ok(v: &str) -> bool {
    (2..=100).contains(&v.len())
        && v.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.:/".contains(c))
}

pub fn remove_ai_fields(root: &Path, fields: &[&str]) -> Result<()> {
    for k in fields {
        if !AI_FIELDS.contains(k) {
            bail!("the AI setup form cannot remove {k}");
        }
    }
    remove_fields_unchecked(root, fields)
}

pub fn set_ai_fields(root: &Path, fields: &[(&str, &str)]) -> Result<()> {
    for (k, v) in fields {
        if !AI_FIELDS.contains(k) {
            bail!("the AI setup form cannot write {k}");
        }
        let ok = match *k {
            "OLLAMA_BASE_URL" => ollama_url_ok(v),
            "CLAUDE_MODEL" | "OLLAMA_MODEL" | "VENICE_MODEL" => ai_model_ok(v),
            _ => ai_key_ok(v),
        };
        if !ok {
            bail!("{k} has an invalid shape");
        }
    }
    set_fields_unchecked(root, fields)
}

pub fn key_ok(v: &str) -> bool {
    (8..=200).contains(&v.len())
        && v.chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-.:".contains(c))
}

pub fn token_ok(v: &str) -> bool {
    let Some((id, rest)) = v.split_once(':') else {
        return false;
    };
    !id.is_empty()
        && id.len() <= 20
        && id.chars().all(|c| c.is_ascii_digit())
        && rest.len() >= 30
        && rest.len() <= 100
        && rest
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

pub fn chat_id_ok(v: &str) -> bool {
    let d = v.strip_prefix('-').unwrap_or(v);
    !d.is_empty() && d.len() <= 20 && d.chars().all(|c| c.is_ascii_digit())
}

pub fn remove_fields(root: &Path, fields: &[&str]) -> Result<()> {
    for k in fields {
        if !FIELDS.contains(k) {
            bail!("the setup form cannot write {k}");
        }
    }
    remove_fields_unchecked(root, fields)
}

fn remove_fields_unchecked(root: &Path, fields: &[&str]) -> Result<()> {
    let _one = WRITING.lock().unwrap_or_else(|p| p.into_inner());
    let path = root.join(".env");
    if !path.exists() {
        return Ok(());
    }
    let old = std::fs::read_to_string(&path).context("reading .env to keep its other lines")?;
    let mut out = String::with_capacity(old.len());
    for line in old.lines() {
        let key = line
            .trim_start()
            .strip_prefix("export ")
            .unwrap_or(line.trim_start())
            .split('=')
            .next()
            .unwrap_or("")
            .trim();
        if line.contains('=') && !line.trim_start().starts_with('#') && fields.contains(&key) {
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    write_env(root, &out)
}

pub fn remove_left_temps(root: &Path) -> LeftTemps {
    let _one = WRITING.lock().unwrap_or_else(|p| p.into_inner());
    let mut left = LeftTemps::default();
    let Ok(dir) = std::fs::read_dir(root) else {
        return left;
    };
    for f in dir.flatten() {
        let name = f.file_name();
        let Some(rest) = name.to_str().and_then(|n| n.strip_prefix(TEMP)) else {
            continue;
        };
        let parts: Vec<&str> = rest.split('.').collect();
        let named = parts.len() == 3
            && parts[0].is_empty()
            && parts[1..]
                .iter()
                .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
        if !named || live().contains(&f.path()) {
            continue;
        }
        let plain = std::fs::symlink_metadata(f.path()).is_ok_and(|m| m.file_type().is_file());
        if !plain {
            continue;
        }
        let name = name.to_string_lossy().into_owned();
        if std::fs::remove_file(f.path()).is_ok() {
            left.removed.push(name);
        } else {
            left.failed.push(name);
        }
    }
    left
}

#[derive(Debug, Default, PartialEq)]
pub struct LeftTemps {
    pub removed: Vec<String>,
    pub failed: Vec<String>,
}

impl LeftTemps {
    pub fn lines(&self) -> Vec<String> {
        let removed = self
            .removed
            .iter()
            .map(|n| format!("a copy of .env left by a stopped save was removed: {n}"));
        let failed = self
            .failed
            .iter()
            .map(|n| format!("a copy of .env left by a stopped save could not be removed: {n}"));
        removed.chain(failed).collect()
    }
}

static LIVE: Mutex<Vec<std::path::PathBuf>> = Mutex::new(Vec::new());

fn live() -> std::sync::MutexGuard<'static, Vec<std::path::PathBuf>> {
    LIVE.lock().unwrap_or_else(|p| p.into_inner())
}

fn write_env(root: &Path, out: &str) -> Result<()> {
    let path = root.join(".env");
    let tmp = root.join(format!(
        "{TEMP}.{}.{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    live().push(tmp.clone());
    let written = write_then_rename(&tmp, &path, out);
    live().retain(|p| p != &tmp);
    written
}

fn write_then_rename(tmp: &Path, path: &Path, out: &str) -> Result<()> {
    let written = (|| -> Result<()> {
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(tmp)
            .context("writing the new .env")?;
        f.write_all(out.as_bytes())
            .context("writing the new .env")?;
        f.sync_all().context("writing the new .env")?;
        std::fs::rename(tmp, path).context("putting the new .env in place")
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(tmp);
    }
    written
}

pub fn set_fields(root: &Path, fields: &[(&str, &str)]) -> Result<()> {
    for (k, v) in fields {
        if !FIELDS.contains(k) {
            bail!("the setup form cannot write {k}");
        }
        if v.is_empty()
            || v.chars()
                .any(|c| c.is_control() || c == ' ' || c == '"' || c == '\'')
        {
            bail!("{k} has characters it cannot have");
        }
    }
    set_fields_unchecked(root, fields)
}

fn set_fields_unchecked(root: &Path, fields: &[(&str, &str)]) -> Result<()> {
    let _one = WRITING.lock().unwrap_or_else(|p| p.into_inner());
    let path = root.join(".env");
    let old = if path.exists() {
        std::fs::read_to_string(&path).context("reading .env to keep its other lines")?
    } else {
        String::new()
    };
    let mut done = vec![false; fields.len()];
    let mut out = String::with_capacity(old.len() + 128);
    for line in old.lines() {
        let key = line
            .trim_start()
            .strip_prefix("export ")
            .unwrap_or(line.trim_start())
            .split('=')
            .next()
            .unwrap_or("")
            .trim();
        match fields.iter().position(|(k, _)| *k == key) {
            Some(i) if line.contains('=') && !line.trim_start().starts_with('#') => {
                if !done[i] {
                    out.push_str(&format!("{}={}\n", fields[i].0, fields[i].1));
                    done[i] = true;
                }
            }
            _ => {
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    for (i, (k, v)) in fields.iter().enumerate() {
        if !done[i] {
            out.push_str(&format!("{k}={v}\n"));
        }
    }
    write_env(root, &out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "123456789:AAH-abcdefghijklmnopqrstuvwxyz01234";

    #[test]
    fn shapes() {
        assert!(token_ok(TOKEN));
        assert!(!token_ok("123:short"));
        assert!(!token_ok("abc:AAH-abcdefghijklmnopqrstuvwxyz01234"));
        assert!(chat_id_ok("12345") && chat_id_ok("-100123"));
        assert!(!chat_id_ok("12a") && !chat_id_ok("-") && !chat_id_ok(""));
    }

    #[test]
    fn a_removed_field_goes_and_every_other_line_stays() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(".env"),
            "# notes\nIBKR_PAPER_ACCOUNT=DU1\nTELEGRAM_CHAT_ID=5\n",
        )
        .unwrap();
        remove_fields(dir.path(), &["IBKR_PAPER_ACCOUNT"]).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.path().join(".env")).unwrap(),
            "# notes\nTELEGRAM_CHAT_ID=5\n"
        );
        assert!(remove_fields(dir.path(), &["PATH"]).is_err());
    }

    #[test]
    fn keeps_other_lines_and_replaces_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let env = dir.path().join(".env");
        std::fs::write(
            &env,
            "# mine\nANTHROPIC_API_KEY=keep-me\nTELEGRAM_CHAT_ID=1\nOTHER=x\n",
        )
        .unwrap();
        set_fields(
            dir.path(),
            &[("TELEGRAM_BOT_TOKEN", TOKEN), ("TELEGRAM_CHAT_ID", "42")],
        )
        .unwrap();
        let text = std::fs::read_to_string(&env).unwrap();
        assert_eq!(
            text,
            format!(
                "# mine\nANTHROPIC_API_KEY=keep-me\nTELEGRAM_CHAT_ID=42\nOTHER=x\nTELEGRAM_BOT_TOKEN={TOKEN}\n"
            )
        );
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&env).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert!(!temp_left(dir.path()));
        let e = crate::secrets::Env::load(dir.path()).unwrap();
        assert!(e.is_set("TELEGRAM_BOT_TOKEN") && e.is_set("ANTHROPIC_API_KEY"));
    }

    #[test]
    fn two_writers_at_once_lose_no_line_and_never_leave_it_empty() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        std::fs::write(root.join(".env"), "ANTHROPIC_API_KEY=keep-me\n").unwrap();
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let reader = {
            let (root, done) = (root.clone(), done.clone());
            std::thread::spawn(move || {
                let mut reads = 0;
                while !done.load(Ordering::SeqCst) {
                    let text = std::fs::read_to_string(root.join(".env")).expect(".env is there");
                    assert!(text.contains("ANTHROPIC_API_KEY=keep-me\n"), "{text:?}");
                    reads += 1;
                }
                reads
            })
        };
        let writer = |fields: &'static [(&'static str, &'static str)]| {
            let root = root.clone();
            std::thread::spawn(move || {
                for i in 0..200 {
                    set_fields(&root, fields).unwrap();
                    if i < 199 {
                        let names: Vec<&str> = fields.iter().map(|(k, _)| *k).collect();
                        remove_fields(&root, &names).unwrap();
                    }
                }
            })
        };
        let a = writer(&[("TELEGRAM_BOT_TOKEN", TOKEN), ("TELEGRAM_CHAT_ID", "42")]);
        let b = writer(&[("BIGDATA_API_KEY", "made-up-key-1234")]);
        a.join().unwrap();
        b.join().unwrap();
        done.store(true, Ordering::SeqCst);
        assert!(reader.join().unwrap() > 0);
        let text = std::fs::read_to_string(root.join(".env")).unwrap();
        for line in [
            "ANTHROPIC_API_KEY=keep-me",
            &format!("TELEGRAM_BOT_TOKEN={TOKEN}"),
            "TELEGRAM_CHAT_ID=42",
            "BIGDATA_API_KEY=made-up-key-1234",
        ] {
            assert_eq!(text.lines().filter(|l| *l == line).count(), 1, "{line}");
        }
        assert_eq!(text.lines().count(), 4);
        assert!(!temp_left(&root));
    }

    fn temp_left(root: &Path) -> bool {
        std::fs::read_dir(root).unwrap().any(|f| {
            let name = f.unwrap().file_name();
            name.to_string_lossy().starts_with(TEMP)
        })
    }

    #[test]
    fn a_left_temp_copy_is_removed_and_nothing_else() {
        use std::io::Write as _;
        use std::os::unix::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let put = |name: &str| {
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(root.join(name))
                .unwrap()
                .write_all(b"K=made-up\n")
                .unwrap();
        };
        put(".env");
        put(&format!("{TEMP}.4242.0"));
        put(&format!("{TEMP}.4242.17"));
        let ours = format!("{TEMP}.{}.0", std::process::id());
        put(&ours);
        let writing = format!("{TEMP}.{}.999999", std::process::id());
        put(&writing);
        live().push(root.join(&writing));
        let kept = [
            format!("{TEMP}.4242"),
            format!("{TEMP}.4242.x"),
            format!("{TEMP}.4242.0.bak"),
            format!("{TEMP}-notes"),
            format!("{TEMP}.4242..1"),
            ".env.bak".to_string(),
        ];
        for k in &kept {
            put(k);
        }
        std::fs::create_dir(root.join(format!("{TEMP}.4243.0"))).unwrap();
        std::os::unix::fs::symlink(root.join(".env"), root.join(format!("{TEMP}.4244.0"))).unwrap();
        let mut done = remove_left_temps(root);
        live().retain(|p| p != &root.join(&writing));
        done.removed.sort();
        let mut want = vec![
            format!("{TEMP}.4242.0"),
            format!("{TEMP}.4242.17"),
            ours.clone(),
        ];
        want.sort();
        assert_eq!(done.removed, want);
        assert!(done.failed.is_empty());
        assert_eq!(done.lines().len(), 3);
        assert!(done.lines().iter().all(|l| {
            l.starts_with("a copy of .env left by a stopped save was removed: .env.tmp-station.")
        }));
        assert!(!root.join(format!("{TEMP}.4242.0")).exists());
        assert!(!root.join(format!("{TEMP}.4242.17")).exists());
        assert!(!root.join(&ours).exists());
        for k in kept.iter().chain([&writing, &".env".to_string()]) {
            assert!(root.join(k).exists(), "{k}");
        }
        assert!(root.join(format!("{TEMP}.4243.0")).is_dir());
        assert!(
            std::fs::symlink_metadata(root.join(format!("{TEMP}.4244.0")))
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(std::fs::read(root.join(".env")).unwrap(), b"K=made-up\n");
        assert_eq!(
            remove_left_temps(dir.path().join("missing").as_path()),
            LeftTemps::default()
        );
        let failed = LeftTemps {
            removed: vec![],
            failed: vec![format!("{TEMP}.1.0")],
        };
        assert_eq!(
            failed.lines(),
            vec![format!(
                "a copy of .env left by a stopped save could not be removed: {TEMP}.1.0"
            )]
        );
    }

    #[test]
    fn the_finnhub_key_leaves_every_other_byte_of_the_file_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let env = dir.path().join(".env");
        let before = format!(
            "# kept\nexport ANTHROPIC_API_KEY=keep-me\nTELEGRAM_BOT_TOKEN={TOKEN}\nTELEGRAM_CHAT_ID=-1001\n\nBIGDATA_API_KEY=made-up-bigdata-0001\nBROWSERBASE_API_KEY=made-up-bb-0001\nBROWSERBASE_PROJECT_ID=made-up-project-0001\nIBKR_PAPER_ACCOUNT=DU1234567\nOTHER = spaced\n"
        );
        std::fs::write(&env, &before).unwrap();
        let old = crate::secrets::Env::load(dir.path()).unwrap();
        assert!(!old.is_set("FINNHUB_API_KEY"));
        assert!(old.is_set("BIGDATA_API_KEY") && old.is_set("IBKR_PAPER_ACCOUNT"));
        set_fields(dir.path(), &[("FINNHUB_API_KEY", "made-up-finnhub-0001")]).unwrap();
        assert_eq!(
            std::fs::read_to_string(&env).unwrap(),
            format!("{before}FINNHUB_API_KEY=made-up-finnhub-0001\n")
        );
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&env).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let e = crate::secrets::Env::load(dir.path()).unwrap();
        assert!(e.is_set("FINNHUB_API_KEY") && e.is_set("BIGDATA_API_KEY"));
        remove_fields(dir.path(), &["FINNHUB_API_KEY"]).unwrap();
        assert_eq!(std::fs::read_to_string(&env).unwrap(), before);
        assert!(!temp_left(dir.path()));
        assert!(key_ok("made-up-finnhub-0001"));
        assert!(set_fields(dir.path(), &[("FINNHUB_API_KEY", "a b")]).is_err());
        assert_eq!(std::fs::read_to_string(&env).unwrap(), before);
    }

    #[test]
    fn writes_only_its_fields_and_errors_hold_no_value() {
        let dir = tempfile::tempdir().unwrap();
        let e = set_fields(dir.path(), &[("ANTHROPIC_API_KEY", "sk-secret")]).unwrap_err();
        assert!(!e.to_string().contains("sk-secret"));
        let e = set_fields(dir.path(), &[("TELEGRAM_BOT_TOKEN", "a b\nEVIL=1")]).unwrap_err();
        assert!(!e.to_string().contains("EVIL"));
        assert!(!dir.path().join(".env").exists());
        set_fields(dir.path(), &[("TELEGRAM_CHAT_ID", "7")]).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.path().join(".env")).unwrap(),
            "TELEGRAM_CHAT_ID=7\n"
        );
    }

    #[test]
    fn ai_fields_write_and_remove_safely_while_set_fields_still_refuses() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(".env"), "BIGDATA_API_KEY=keep-bd-01\n").unwrap();
        assert!(set_fields(dir.path(), &[("OPENAI_API_KEY", "sk-test-123456")]).is_err());
        assert!(set_fields(dir.path(), &[("ANTHROPIC_API_KEY", "sk-ant-123456")]).is_err());
        assert!(set_ai_fields(dir.path(), &[("BIGDATA_API_KEY", "sk-nope-12345")]).is_err());
        let bad = set_ai_fields(dir.path(), &[("OPENAI_API_KEY", "sk bad\nEVIL=1")]).unwrap_err();
        assert!(!bad.to_string().contains("EVIL"));
        assert!(
            set_ai_fields(dir.path(), &[("OLLAMA_BASE_URL", "ftp://localhost:11434")]).is_err()
        );

        set_ai_fields(
            dir.path(),
            &[
                ("ANTHROPIC_API_KEY", "sk-ant-api03-1234567890"),
                ("OPENAI_API_KEY", "sk-proj-1234567890"),
                ("GEMINI_API_KEY", "AIzaSy-1234567890"),
                ("GROQ_API_KEY", "gsk_1234567890"),
                ("OLLAMA_BASE_URL", "http://127.0.0.1:11434"),
                ("CLAUDE_MODEL", "claude-sonnet-5-5"),
            ],
        )
        .unwrap();
        let e = crate::secrets::Env::load(dir.path()).unwrap();
        assert!(e.is_set("BIGDATA_API_KEY"));
        assert!(e.is_set("ANTHROPIC_API_KEY"));
        assert!(e.is_set("OPENAI_API_KEY"));
        assert!(e.is_set("GEMINI_API_KEY"));
        assert!(e.is_set("GROQ_API_KEY"));
        assert_eq!(
            e.plain("OLLAMA_BASE_URL").as_deref(),
            Some("http://127.0.0.1:11434")
        );
        assert_eq!(
            e.plain("CLAUDE_MODEL").as_deref(),
            Some("claude-sonnet-5-5")
        );

        remove_ai_fields(dir.path(), &["GROQ_API_KEY", "OPENAI_API_KEY"]).unwrap();
        let e2 = crate::secrets::Env::load(dir.path()).unwrap();
        assert!(!e2.is_set("GROQ_API_KEY"));
        assert!(!e2.is_set("OPENAI_API_KEY"));
        assert!(e2.is_set("ANTHROPIC_API_KEY"));
        assert!(e2.is_set("BIGDATA_API_KEY"));
    }
}
