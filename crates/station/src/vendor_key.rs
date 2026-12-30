use std::io::{Read, Write};
use std::path::Path;

use station_core::envfile;

const VENDORS: &[&str] = &[
    "bigdata",
    "browserbase",
    "finnhub",
    "wirealpha",
    "marketnews",
    "alpaca",
    "alpaca-live",
    "webull",
    "webull-live",
];
const MOST: u64 = 4096;

pub struct Run<'a> {
    pub root: &'a Path,
    pub args: &'a [String],
    pub terminal: bool,
    pub uid: u32,
    pub who: &'a str,
}

pub fn run(r: &Run, input: impl Read, out: &mut impl Write, err: &mut impl Write) -> bool {
    match save(r, input) {
        Ok(line) => {
            let _ = writeln!(out, "{line}");
            true
        }
        Err(e) => {
            let _ = writeln!(err, "{e}");
            false
        }
    }
}

fn save(r: &Run, input: impl Read) -> Result<String, String> {
    let mut vendor = None;
    let mut replace = false;
    for a in r.args {
        match a.as_str() {
            "--replace" if !replace => replace = true,
            v if vendor.is_none() && !v.starts_with('-') => vendor = Some(v),
            _ => {
                return Err(
                    "usage: station vendor-key bigdata|browserbase|finnhub|wirealpha|marketnews|alpaca|alpaca-live|webull|webull-live [--replace], the key on standard input (alpaca and alpaca-live: the Key ID, then the Secret; webull and webull-live: the App Key, then the App Secret, on two lines); nothing was saved"
                        .into(),
                );
            }
        }
    }
    let Some(vendor) = vendor.filter(|v| VENDORS.contains(v)) else {
        return Err(
            "the vendor is bigdata, browserbase, finnhub, wirealpha, marketnews, alpaca, alpaca-live, webull or webull-live; nothing was saved"
                .into(),
        );
    };
    if r.terminal {
        return Err("refused: standard input is a terminal, where a key shows as it is typed; pipe it in; nothing was saved".into());
    }
    let db = r.root.join("data/station.db");
    if !db.exists() {
        return Err(format!(
            "no store at {}: run this in the project folder (where data/station.db is); nothing was saved",
            db.display()
        ));
    }
    let owner = owner_of(&db)?;
    if r.uid != owner {
        return Err("refused: run this as the service's own user (the owner of data/station.db); nothing was saved".into());
    }
    if r.root.join(".env").exists() && owner_of(&r.root.join(".env"))? != owner {
        return Err(
            "refused: .env belongs to another user than data/station.db; nothing was saved".into(),
        );
    }
    let mut buf = Vec::new();
    input
        .take(MOST + 1)
        .read_to_end(&mut buf)
        .map_err(|_| "standard input could not be read; nothing was saved".to_string())?;
    if buf.len() as u64 > MOST {
        return Err("too much on standard input for one key; nothing was saved".into());
    }
    let text = String::from_utf8(buf)
        .map_err(|_| "standard input is not text; nothing was saved".to_string())?;
    let body = text
        .strip_suffix('\n')
        .map(|t| t.strip_suffix('\r').unwrap_or(t))
        .unwrap_or(text.as_str());
    let lines: Vec<&str> = body
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();
    let webull = vendor == "webull" || vendor == "webull-live";
    let two = vendor == "alpaca" || vendor == "alpaca-live" || webull;
    if lines.iter().any(|l| l.contains('\r')) || lines.len() > if two { 2 } else { 1 } {
        return Err(if webull {
            "more than two lines on standard input: the App Key, then the App Secret; nothing was saved"
        } else if two {
            "more than two lines on standard input: the Key ID, then the Secret; nothing was saved"
        } else {
            "more than one line on standard input: one key only; nothing was saved"
        }
        .into());
    }
    let key = lines[0].trim();
    if key.is_empty() {
        return Err("nothing on standard input; nothing was saved".into());
    }
    let second = lines.get(1).map(|s| s.trim());
    if two && second.is_none_or(str::is_empty) {
        return Err(if webull {
            "Webull takes two lines: the App Key, then the App Secret; nothing was saved"
        } else {
            "Alpaca takes two lines: the Key ID, then the Secret; nothing was saved"
        }
        .into());
    }
    let store = store::Store::open(&db)
        .map_err(|e| format!("the store could not be opened ({e:#}); nothing was saved"))?;
    let fields = match web::vendor_fields(vendor, key, second) {
        Ok(f) => f,
        Err(e) => {
            if e == web::NOT_A_KEY {
                log(r.root, "refused: not a key's shape");
            }
            return Err(e.to_string());
        }
    };
    let title = web::logins::title(vendor);
    let connected = web::logins::env_login_connected(r.root, &store, vendor);
    if connected && !replace {
        return Err(format!(
            "{title} is connected: add --replace to save over it, or disconnect it on Setup first; nothing was written"
        ));
    }
    let names = fields.iter().map(|f| f.0).collect::<Vec<_>>().join(" and ");
    let by = format!("station vendor-key (user {})", r.who);
    let over = if connected {
        ", over a connected key"
    } else {
        ""
    };
    store
        .insert_change(
            "vendor_key",
            "",
            &format!("{names} written to .env (the values are kept only there), by the station command{over}"),
            &by,
        )
        .map_err(|e| format!("Changes could not take the row ({e:#}); nothing was written"))?;
    if let Err(e) = envfile::set_fields(r.root, &fields) {
        let _ = store.insert_change(
            "vendor_key",
            "",
            &format!(
                "not written: .env could not be saved; {names} as they were, by the station command"
            ),
            &by,
        );
        return Err(format!(
            "not written: .env could not be saved ({e:#}); {names} as they were"
        ));
    }
    let _ = store.set_setup_test(vendor, None);
    log(
        r.root,
        &format!("{names} written to .env by the station command{over}"),
    );
    Ok(format!("saved {names} (not tested)"))
}

fn owner_of(p: &Path) -> Result<u32, String> {
    use std::os::unix::fs::MetadataExt as _;
    std::fs::metadata(p)
        .map(|m| m.uid())
        .map_err(|_| format!("{} could not be read; nothing was saved", p.display()))
}

fn log(root: &Path, outcome: &str) {
    let line = serde_json::json!({
        "at": chrono::Utc::now().to_rfc3339(),
        "path": "station vendor-key",
        "from": "server shell",
        "outcome": outcome,
    });
    let file = root.join("logs/paper/screen_log.jsonl");
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&file)
    {
        let _ = writeln!(f, "{line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "Zq7fhK3yW9x-0001-Pq4L";
    const OTHER: &str = "# my notes\nexport ANTHROPIC_API_KEY=keep-me-0001\n\nBIGDATA_API_KEY=bd-made-up-0001\nTELEGRAM_CHAT_ID=55\nFINNHUB_API_KEY=old-made-up-0001\nOTHER = spaced # with a hash\n";

    fn env_of(dir: &Path) -> String {
        std::fs::read_to_string(dir.join(".env")).unwrap()
    }

    fn me() -> u32 {
        owner_of(Path::new("/proc/self")).unwrap()
    }

    fn project() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("data")).unwrap();
        store::Store::open(&d.path().join("data/station.db")).unwrap();
        std::fs::write(d.path().join(".env"), OTHER).unwrap();
        d
    }

    fn go(dir: &Path, args: &[&str], input: &str, terminal: bool, uid: u32) -> (bool, String) {
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let r = Run {
            root: dir,
            args: &args,
            terminal,
            uid,
            who: "tester",
        };
        let ok = run(&r, input.as_bytes(), &mut out, &mut err);
        let text = format!(
            "{}{}",
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap()
        );
        (ok, text)
    }

    fn everything_but_env(dir: &Path) -> String {
        fn walk(d: &Path, out: &mut String) {
            for e in std::fs::read_dir(d).unwrap().flatten() {
                let p = e.path();
                let name = p.file_name().unwrap().to_string_lossy().to_string();
                if name == ".env" || name.starts_with("station.db") {
                    continue;
                }
                if p.is_dir() {
                    walk(&p, out);
                } else if let Ok(b) = std::fs::read(&p) {
                    out.push_str(&String::from_utf8_lossy(&b));
                }
            }
        }
        let mut out = String::new();
        walk(dir, &mut out);
        let st = store::Store::open(&dir.join("data/station.db")).unwrap();
        let tables = st
            .query_json("SELECT name FROM sqlite_master WHERE type = 'table'", &[])
            .unwrap();
        for t in tables {
            let t = t["name"].as_str().unwrap().to_string();
            for row in st.query_json(&format!("SELECT * FROM {t}"), &[]).unwrap() {
                out.push_str(&serde_json::Value::Object(row).to_string());
            }
        }
        out
    }

    fn no_key_in(text: &str, key: &str) {
        for v in [key, &key[..8], &key[key.len() - 8..]] {
            assert!(!text.contains(v), "{v} in {text}");
        }
        assert!(!text.contains(&format!(" {} ", key.len())), "{text}");
    }

    #[test]
    fn one_line_is_saved_as_setups_box_saves_it_and_every_other_byte_stays() {
        let d = project();
        let (ok, text) = go(d.path(), &["finnhub"], &format!("{KEY}\n"), false, me());
        assert!(ok, "{text}");
        assert_eq!(text, "saved FINNHUB_API_KEY (not tested)\n");
        let after = std::fs::read_to_string(d.path().join(".env")).unwrap();
        assert_eq!(after, OTHER.replace("old-made-up-0001", KEY));
        let e = tempfile::tempdir().unwrap();
        std::fs::write(e.path().join(".env"), OTHER).unwrap();
        envfile::set_fields(e.path(), &[("FINNHUB_API_KEY", KEY)]).unwrap();
        assert_eq!(
            std::fs::read(e.path().join(".env")).unwrap(),
            after.as_bytes()
        );
        {
            use std::os::unix::fs::PermissionsExt as _;
            let m = std::fs::metadata(d.path().join(".env")).unwrap();
            assert_eq!(m.permissions().mode() & 0o777, 0o600);
        }
        let rest = everything_but_env(d.path());
        no_key_in(&rest, KEY);
        no_key_in(&text, KEY);
        assert!(rest.contains("FINNHUB_API_KEY written to .env (the values are kept only there), by the station command"), "{rest}");
        assert!(rest.contains("station vendor-key (user tester)"), "{rest}");
        assert!(
            rest.contains("FINNHUB_API_KEY written to .env by the station command"),
            "{rest}"
        );
        let left: Vec<_> = std::fs::read_dir(d.path())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with(envfile::TEMP))
            .collect();
        assert!(left.is_empty());
    }

    #[test]
    fn saved_it_reads_saved_and_not_tested_and_an_old_mark_is_forgotten() {
        let d = project();
        let st = store::Store::open(&d.path().join("data/station.db")).unwrap();
        st.set_setup_test(
            "finnhub",
            Some(r#"{"state":"failed","why":"HTTP 401","stamp":"x"}"#),
        )
        .unwrap();
        st.set_setup_test("bigdata", Some(r#"{"state":"ok","stamp":"y"}"#))
            .unwrap();
        let (ok, text) = go(d.path(), &["finnhub"], KEY, false, me());
        assert!(ok, "{text}");
        assert_eq!(st.setup_test("finnhub").unwrap(), None);
        assert!(!web::logins::env_login_connected(d.path(), &st, "finnhub"));
        assert!(web::logins::env_stamp(d.path(), "finnhub").is_some());
        assert_eq!(
            st.setup_test("bigdata").unwrap().as_deref(),
            Some(r#"{"state":"ok","stamp":"y"}"#)
        );
    }

    #[test]
    fn each_vendor_writes_only_its_own_field() {
        for (vendor, field) in [
            ("bigdata", "BIGDATA_API_KEY"),
            ("browserbase", "BROWSERBASE_API_KEY"),
            ("finnhub", "FINNHUB_API_KEY"),
            ("wirealpha", "WIREALPHA_API_KEY"),
            ("marketnews", "MARKETNEWSAPI_KEY"),
        ] {
            let d = project();
            let (ok, text) = go(d.path(), &[vendor], &format!("{KEY}\r\n"), false, me());
            assert!(ok, "{text}");
            assert_eq!(text, format!("saved {field} (not tested)\n"));
            let e = tempfile::tempdir().unwrap();
            std::fs::write(e.path().join(".env"), OTHER).unwrap();
            envfile::set_fields(e.path(), &[(field, KEY)]).unwrap();
            assert_eq!(
                std::fs::read(d.path().join(".env")).unwrap(),
                std::fs::read(e.path().join(".env")).unwrap()
            );
        }
    }

    #[test]
    fn alpaca_takes_its_key_id_then_its_secret() {
        const ID: &str = "PKMADEUPKEYID00000001";
        const SECRET: &str = "made-up-alpaca-secret-000000000001";
        let d = project();
        let (ok, text) = go(
            d.path(),
            &["alpaca"],
            &format!("{ID}\n{SECRET}\n"),
            false,
            me(),
        );
        assert!(ok, "{text}");
        assert_eq!(
            text,
            "saved ALPACA_KEY_ID and ALPACA_SECRET_KEY (not tested)\n"
        );
        let e = tempfile::tempdir().unwrap();
        std::fs::write(e.path().join(".env"), OTHER).unwrap();
        envfile::set_fields(
            e.path(),
            &[("ALPACA_KEY_ID", ID), ("ALPACA_SECRET_KEY", SECRET)],
        )
        .unwrap();
        assert_eq!(
            std::fs::read(d.path().join(".env")).unwrap(),
            std::fs::read(e.path().join(".env")).unwrap()
        );
        for (input, words) in [
            (format!("{ID}\n"), "two lines"),
            (format!("{ID}\n\n"), "two lines"),
            (format!("{ID}\n{SECRET}\n{SECRET}\n"), "more than two lines"),
            (format!("{ID}\n{ID}\n"), "not the same"),
            (format!("{ID}\r\n{SECRET}\r\n"), ""),
        ] {
            let d = project();
            let before = std::fs::read(d.path().join(".env")).unwrap_or_default();
            let (ok, text) = go(d.path(), &["alpaca"], &input, false, me());
            assert!(!text.contains(ID) && !text.contains(SECRET), "{text}");
            if words.is_empty() {
                assert!(ok, "{text}");
                continue;
            }
            assert!(!ok && text.contains(words), "{text}");
            assert_eq!(
                std::fs::read(d.path().join(".env")).unwrap_or_default(),
                before
            );
        }
    }

    #[test]
    fn alpaca_live_keeps_its_own_fields_apart_from_the_paper_pair() {
        const PID: &str = "PKMADEUPPAPERID00001";
        const PSECRET: &str = "made-up-paper-secret-000000000001";
        const LID: &str = "AKMADEUPLIVEID000001";
        const LSECRET: &str = "made-up-live-secret-0000000000001";
        let d = project();
        let (ok, text) = go(
            d.path(),
            &["alpaca"],
            &format!("{PID}\n{PSECRET}\n"),
            false,
            me(),
        );
        assert!(ok, "{text}");
        let (ok, text) = go(
            d.path(),
            &["alpaca-live"],
            &format!("{LID}\n{LSECRET}\n"),
            false,
            me(),
        );
        assert!(ok, "{text}");
        assert_eq!(
            text,
            "saved ALPACA_LIVE_KEY_ID and ALPACA_LIVE_SECRET_KEY (not tested)\n"
        );
        let env = std::fs::read_to_string(d.path().join(".env")).unwrap();
        for (name, value) in [
            ("ALPACA_KEY_ID", PID),
            ("ALPACA_SECRET_KEY", PSECRET),
            ("ALPACA_LIVE_KEY_ID", LID),
            ("ALPACA_LIVE_SECRET_KEY", LSECRET),
        ] {
            assert!(env.contains(&format!("{name}={value}")), "{name}");
        }
        let (ok, text) = go(
            d.path(),
            &["alpaca-live", "--replace"],
            "AKOTHERLIVEID000002\nother-live-secret-0000000000002\n",
            false,
            me(),
        );
        assert!(ok, "{text}");
        let env = std::fs::read_to_string(d.path().join(".env")).unwrap();
        assert!(env.contains(&format!("ALPACA_KEY_ID={PID}")));
        assert!(env.contains(&format!("ALPACA_SECRET_KEY={PSECRET}")));
        assert!(!env.contains(LID));
        let (ok, text) = go(
            d.path(),
            &["alpaca-live", "--replace"],
            "AKONLYONEID000003\n",
            false,
            me(),
        );
        assert!(!ok && text.contains("two lines"), "{text}");
        assert!(!text.contains("AKONLYONEID"), "{text}");
    }

    #[test]
    fn webull_live_keeps_its_own_fields_apart_from_the_sandbox_pair() {
        const SKEY: &str = "WBSANDBOXKEY00000001";
        const SSECRET: &str = "made-up-sandbox-secret-0000000001";
        const LKEY: &str = "WBLIVEAPPKEY00000001";
        const LSECRET: &str = "made-up-live-webull-secret-000001";
        let d = project();
        let (ok, text) = go(
            d.path(),
            &["webull"],
            &format!("{SKEY}\n{SSECRET}\n"),
            false,
            me(),
        );
        assert!(ok, "{text}");
        let (ok, text) = go(
            d.path(),
            &["webull-live"],
            &format!("{LKEY}\n{LSECRET}\n"),
            false,
            me(),
        );
        assert!(ok, "{text}");
        assert_eq!(
            text,
            "saved WEBULL_LIVE_APP_KEY and WEBULL_LIVE_APP_SECRET (not tested)\n"
        );
        let env = std::fs::read_to_string(d.path().join(".env")).unwrap();
        for (name, value) in [
            ("WEBULL_APP_KEY", SKEY),
            ("WEBULL_APP_SECRET", SSECRET),
            ("WEBULL_LIVE_APP_KEY", LKEY),
            ("WEBULL_LIVE_APP_SECRET", LSECRET),
        ] {
            assert!(env.contains(&format!("{name}={value}")), "{name}");
        }
        let (ok, text) = go(
            d.path(),
            &["webull-live", "--replace"],
            "WBOTHERLIVEKEY000002\nother-live-webull-secret-00000002\n",
            false,
            me(),
        );
        assert!(ok, "{text}");
        let env = std::fs::read_to_string(d.path().join(".env")).unwrap();
        assert!(env.contains(&format!("WEBULL_APP_KEY={SKEY}")));
        assert!(!env.contains(LKEY));
        let (ok, text) = go(
            d.path(),
            &["webull-live", "--replace"],
            "WBONLYONEKEY000003\n",
            false,
            me(),
        );
        assert!(!ok && text.contains("two lines"), "{text}");
        assert!(!text.contains("WBONLYONE"), "{text}");
    }

    #[test]
    fn webull_takes_its_app_key_then_its_secret() {
        const APP_KEY: &str = "WBAPPKEYMADEUP000001";
        const APP_SECRET: &str = "made-up-webull-app-secret-000001";
        let d = project();
        let (ok, text) = go(
            d.path(),
            &["webull"],
            &format!("{APP_KEY}\n{APP_SECRET}\n"),
            false,
            me(),
        );
        assert!(ok, "{text}");
        assert_eq!(
            text,
            "saved WEBULL_APP_KEY and WEBULL_APP_SECRET (not tested)\n"
        );
        let e = tempfile::tempdir().unwrap();
        std::fs::write(e.path().join(".env"), OTHER).unwrap();
        envfile::set_fields(
            e.path(),
            &[
                ("WEBULL_APP_KEY", APP_KEY),
                ("WEBULL_APP_SECRET", APP_SECRET),
            ],
        )
        .unwrap();
        assert_eq!(
            std::fs::read(d.path().join(".env")).unwrap(),
            std::fs::read(e.path().join(".env")).unwrap()
        );
        let rest = everything_but_env(d.path());
        no_key_in(&rest, APP_KEY);
        no_key_in(&rest, APP_SECRET);
        no_key_in(&text, APP_KEY);
        no_key_in(&text, APP_SECRET);
        for (input, words) in [
            (format!("{APP_KEY}\n"), "two lines"),
            (format!("{APP_KEY}\n\n"), "two lines"),
            (
                format!("{APP_KEY}\n{APP_SECRET}\n{APP_SECRET}\n"),
                "more than two lines",
            ),
            (format!("{APP_KEY}\n{APP_KEY}\n"), "not the same"),
            (format!("{APP_KEY}\r\n{APP_SECRET}\r\n"), ""),
        ] {
            let d = project();
            let before = std::fs::read(d.path().join(".env")).unwrap_or_default();
            let (ok, text) = go(d.path(), &["webull"], &input, false, me());
            assert!(
                !text.contains(APP_KEY) && !text.contains(APP_SECRET),
                "{text}"
            );
            if words.is_empty() {
                assert!(ok, "{text}");
                continue;
            }
            assert!(!ok && text.contains(words), "{text}");
            assert_eq!(
                std::fs::read(d.path().join(".env")).unwrap_or_default(),
                before
            );
        }
    }

    #[test]
    fn every_refusal_writes_nothing_and_says_why_without_the_key() {
        const F: &[&str] = &["finnhub"];
        const EMPTY: &str = "nothing on standard input";
        const TWO: &str = "more than one line";
        const SHAPE: &str = "not a key's shape";
        const WHICH: &str = "the vendor is bigdata, browserbase, finnhub, wirealpha, marketnews, alpaca, alpaca-live, webull or webull-live";
        let cases: &[(&[&str], String, bool, &str)] = &[
            (F, String::new(), false, EMPTY),
            (F, "\n".into(), false, EMPTY),
            (F, format!("{KEY}\n{KEY}\n"), false, TWO),
            (F, format!("{KEY}\n\n"), false, TWO),
            (F, format!("{KEY}\rmore"), false, TWO),
            (F, format!("{KEY}#x"), false, SHAPE),
            (F, format!("{KEY}$x"), false, SHAPE),
            (F, format!("{KEY}\"x"), false, SHAPE),
            (F, format!("{KEY}'x"), false, SHAPE),
            (F, format!("{KEY} x"), false, SHAPE),
            (F, format!("{KEY}=x"), false, SHAPE),
            (F, "short".into(), false, SHAPE),
            (F, "x".repeat(5000), false, "too much"),
            (F, KEY.into(), true, "standard input is a terminal"),
            (&["tiingo"], KEY.into(), false, WHICH),
            (&[], KEY.into(), false, WHICH),
            (&["finnhub", KEY], KEY.into(), false, "usage"),
            (&["finnhub", "--other"], KEY.into(), false, "usage"),
            (&["finnhub", "bigdata"], KEY.into(), false, "usage"),
        ];
        for (args, input, terminal, words) in cases {
            let d = project();
            let (ok, text) = go(d.path(), args, input, *terminal, me());
            assert!(!ok, "{args:?} {text}");
            assert!(text.contains(words), "{args:?}: {text}");
            assert!(text.contains("nothing was"), "{args:?}: {text}");
            assert_eq!(text.lines().count(), 1, "{text}");
            no_key_in(&text, KEY);
            assert_eq!(env_of(d.path()), OTHER);
            let rest = everything_but_env(d.path());
            no_key_in(&rest, KEY);
            assert!(!rest.contains("written to .env"), "{rest}");
        }
    }

    #[test]
    fn a_shape_refused_is_said_in_the_screen_log_as_the_box_says_it() {
        let d = project();
        let (ok, _) = go(d.path(), &["finnhub"], "not$a$key$at$all", false, me());
        assert!(!ok);
        let log = std::fs::read_to_string(d.path().join("logs/paper/screen_log.jsonl")).unwrap();
        assert!(log.contains("refused: not a key's shape"), "{log}");
        assert!(!log.contains("not$a$key"), "{log}");
    }

    #[test]
    fn another_user_no_store_or_an_env_of_another_owner_is_refused() {
        let d = project();
        let (ok, text) = go(d.path(), &["finnhub"], KEY, false, me().wrapping_add(1));
        assert!(!ok && text.contains("the service's own user"), "{text}");
        assert_eq!(env_of(d.path()), OTHER);
        let e = tempfile::tempdir().unwrap();
        let (ok, text) = go(e.path(), &["finnhub"], KEY, false, me());
        assert!(!ok && text.contains("no store at"), "{text}");
        assert!(!e.path().join(".env").exists());
    }

    #[test]
    fn only_the_server_shell_reaches_it() {
        fn walk(d: &Path, out: &mut Vec<std::path::PathBuf>) {
            for e in std::fs::read_dir(d).unwrap().flatten() {
                let p = e.path();
                let n = e.file_name().to_string_lossy().to_string();
                if p.is_dir() {
                    if n != "target" && !n.starts_with('.') && n != "node_modules" {
                        walk(&p, out);
                    }
                } else if n.ends_with(".rs") {
                    out.push(p);
                }
            }
        }
        let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut files = vec![];
        walk(&crates, &mut files);
        assert!(files.len() > 50);
        let mut naming = vec![];
        for f in &files {
            let rel = f
                .strip_prefix(&crates)
                .unwrap()
                .to_string_lossy()
                .to_string();
            let text = std::fs::read_to_string(f).unwrap();
            if rel == "station/src/vendor_key.rs" {
                continue;
            }
            let names = [
                "vendor_key::run",
                "vendor_key::Run",
                "mod vendor_key",
                "\"vendor-key\" =>",
            ];
            if names.iter().any(|n| text.contains(n)) {
                naming.push(rel.clone());
            }
            for piece in text.split("Command::new(").skip(1) {
                let head: String = piece.chars().take(60).collect();
                assert!(!head.contains("station"), "{rel}: {head}");
            }
        }
        assert_eq!(naming, vec!["station/src/main.rs".to_string()]);
        let main = std::fs::read_to_string(crates.join("station/src/main.rs")).unwrap();
        let arm = main.find("\"vendor-key\" =>").unwrap();
        let end = arm + main[arm..].find("std::process::exit(1)").unwrap();
        let calls: Vec<usize> = main.match_indices("vendor_key::").map(|(i, _)| i).collect();
        assert_eq!(calls.len(), 2);
        assert!(calls.iter().all(|i| (arm..end).contains(i)), "{calls:?}");
        assert_eq!(main.matches("\"vendor-key\" =>").count(), 1);
    }

    #[test]
    fn no_script_or_schedule_starts_it() {
        fn walk(d: &Path, out: &mut Vec<std::path::PathBuf>) {
            let Ok(list) = std::fs::read_dir(d) else {
                return;
            };
            for e in list.flatten() {
                let n = e.file_name().to_string_lossy().to_string();
                if e.path().is_dir() {
                    if !n.starts_with('.') && n != "node_modules" {
                        walk(&e.path(), out);
                    }
                } else {
                    out.push(e.path());
                }
            }
        }
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut files = vec![];
        for d in ["tools", "gateway/systemd", "sidecar", "config"] {
            walk(&repo.join(d), &mut files);
        }
        assert!(files.iter().any(|f| f.ends_with("tools/install.sh")));
        let kinds = [
            "sh", "service", "timer", "py", "yaml", "yml", "json", "toml",
        ];
        let mut read = 0;
        for f in &files {
            let kind = f.extension().map(|x| x.to_string_lossy().to_string());
            if !kind.is_some_and(|k| kinds.contains(&k.as_str())) {
                continue;
            }
            let text = std::fs::read_to_string(f).unwrap_or_default();
            assert!(!text.contains("vendor-key"), "{}", f.display());
            read += 1;
        }
        assert!(read > 5);
    }

    #[test]
    fn a_connected_key_is_kept_unless_replace_is_given() {
        let d = project();
        let st = store::Store::open(&d.path().join("data/station.db")).unwrap();
        let stamp = web::logins::env_stamp(d.path(), "finnhub").unwrap();
        let mark = serde_json::json!({"state": "ok", "stamp": stamp}).to_string();
        st.set_setup_test("finnhub", Some(&mark)).unwrap();
        assert!(web::logins::env_login_connected(d.path(), &st, "finnhub"));
        let (ok, text) = go(d.path(), &["finnhub"], KEY, false, me());
        assert!(!ok, "{text}");
        assert_eq!(
            text,
            "Finnhub is connected: add --replace to save over it, or disconnect it on Setup first; nothing was written\n"
        );
        assert_eq!(env_of(d.path()), OTHER);
        assert!(web::logins::env_login_connected(d.path(), &st, "finnhub"));
        let (ok, text) = go(d.path(), &["bigdata"], KEY, false, me());
        assert!(ok, "{text}");
        let (ok, text) = go(d.path(), &["--replace", "finnhub"], KEY, false, me());
        assert!(ok, "{text}");
        assert_eq!(text, "saved FINNHUB_API_KEY (not tested)\n");
        assert!(!web::logins::env_login_connected(d.path(), &st, "finnhub"));
        let rest = everything_but_env(d.path());
        let over = "by the station command, over a connected key";
        assert!(rest.contains(over), "{rest}");
        no_key_in(&rest, KEY);
    }
}
