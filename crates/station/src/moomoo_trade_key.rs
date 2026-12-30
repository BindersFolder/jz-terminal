use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use moomoo_trade::Mode;
use moomoo_trade::keys::{self, Fence};
use station_core::settings::SystemSettings;

const MOST: u64 = 512;
const USAGE: &str = "usage: station moomoo-trade-key new paper|live [--replace] | id paper|live [--replace], the AppKey id on standard input; nothing was changed";

pub struct Run<'a> {
    pub root: &'a Path,
    pub args: &'a [String],
    pub terminal: bool,
    pub uid: u32,
    pub who: &'a str,
    pub base: Option<PathBuf>,
    pub data_key: Option<PathBuf>,
    pub today: String,
}

/// The trade key folder and the data key's folder, from the settings or the defaults.
pub fn folders(root: &Path) -> (Option<PathBuf>, Option<PathBuf>) {
    let sys = SystemSettings::read(root).ok();
    let base = sys
        .as_ref()
        .and_then(|s| s.moomoo_trade.as_ref())
        .and_then(|m| m.key_dir.clone())
        .or_else(keys::default_dir);
    let data = sys
        .as_ref()
        .and_then(|s| s.moomoo.as_ref())
        .and_then(|m| m.key_dir.clone())
        .or_else(moomoo::default_dir);
    (base, data)
}

pub fn run(r: &Run, input: impl Read, out: &mut impl Write, err: &mut impl Write) -> bool {
    match act(r, input) {
        Ok(Said { lines, warnings }) => {
            for l in lines {
                let _ = writeln!(out, "{l}");
            }
            for w in warnings {
                let _ = writeln!(err, "{w}");
            }
            true
        }
        Err(e) => {
            let _ = writeln!(err, "{e}");
            false
        }
    }
}

enum Verb {
    New,
    Id,
}

struct Said {
    lines: Vec<String>,
    warnings: Vec<String>,
}

fn record_warnings(warnings: &mut Vec<String>, errs: Vec<(&'static str, String)>) {
    for (what, msg) in errs {
        warnings.push(format!(
            "warning: {what} was not recorded in the store ({msg})"
        ));
    }
}

fn act(r: &Run, input: impl Read) -> Result<Said, String> {
    let mut verb = None;
    let mut mode = None;
    let mut replace = false;
    for a in r.args {
        match a.as_str() {
            "--replace" if !replace => replace = true,
            "new" if verb.is_none() => verb = Some(Verb::New),
            "id" if verb.is_none() => verb = Some(Verb::Id),
            "paper" if verb.is_some() && mode.is_none() => mode = Some(Mode::Paper),
            "live" if verb.is_some() && mode.is_none() => mode = Some(Mode::Live),
            _ => return Err(USAGE.into()),
        }
    }
    let (Some(verb), Some(mode)) = (verb, mode) else {
        return Err(USAGE.into());
    };
    if matches!(verb, Verb::Id) && r.terminal {
        return Err("refused: standard input is a terminal, where the id shows as it is typed; pipe it in; nothing was saved".into());
    }
    let db = r.root.join("data/station.db");
    if !db.exists() {
        return Err(format!(
            "no store at {}: run this in the project folder (where data/station.db is); nothing was changed",
            db.display()
        ));
    }
    if r.uid != owner_of(&db)? {
        return Err("refused: run this as the service's own user (the owner of data/station.db); nothing was changed".into());
    }
    let Some(base) = r.base.clone() else {
        return Err("no home folder: name the trade key folder in config/system.yaml (moomoo_trade: key_dir); nothing was changed".into());
    };
    let fence = Fence {
        repo: r.root,
        data_key: r.data_key.as_deref(),
    };
    let store = store::Store::open(&db)
        .map_err(|e| format!("the store could not be opened ({e:#}); nothing was changed"))?;
    let by = format!("station moomoo-trade-key (user {})", r.who);
    let m = mode.word();
    let (day_mark, test_mark) = keys::marks(mode);
    let mut warnings = vec![];
    match verb {
        Verb::New => {
            let (made, errs) = store.run_serialized_marks(
                || keys::new_key(&base, mode, &fence, replace),
                |made| {
                    let after = if made.old_id_removed {
                        format!(
                            "a new {m} trade key was made; the old one and its AppKey id were taken away, by the station command"
                        )
                    } else {
                        format!("a new {m} trade key was made, by the station command")
                    };
                    store::MarkUpdate {
                        change: Some(("moomoo_trade_key".into(), String::new(), after, by.clone())),
                        marks: vec![
                            ("the key's age", day_mark.into(), None),
                            ("the cleared Test", test_mark.into(), None),
                        ],
                    }
                },
            )?;
            record_warnings(&mut warnings, errs);
            let scopes = match mode {
                Mode::Paper => "trade read and trade write; the paper account only",
                Mode::Live => "Trade Query only for now; the live account only",
            };
            let mut lines = vec![
                format!(
                    "made a new {m} trade key in {} (the private half stays there, owner only)",
                    keys::mode_dir(&base, mode).display()
                ),
                format!(
                    "the public key, for Moomoo's AppKey page (Ed25519; {scopes}; no IP list):"
                ),
                made.public_pem.trim_end().to_string(),
                format!(
                    "then put the AppKey id Moomoo gives you in with: station moomoo-trade-key id {m} (the id on standard input)"
                ),
            ];
            if made.old_id_removed {
                lines.push(
                    "the old AppKey id was taken away: it names the old public key at Moomoo"
                        .into(),
                );
            }
            Ok(Said { lines, warnings })
        }
        Verb::Id => {
            let mut buf = Vec::new();
            input
                .take(MOST + 1)
                .read_to_end(&mut buf)
                .map_err(|_| "standard input could not be read; nothing was saved".to_string())?;
            let buf = zeroize::Zeroizing::new(buf);
            if buf.len() as u64 > MOST {
                return Err(
                    "too much on standard input for one AppKey id; nothing was saved".into(),
                );
            }
            let text = std::str::from_utf8(&buf)
                .map_err(|_| "standard input is not text; nothing was saved".to_string())?;
            let body = text.strip_suffix('\n').unwrap_or(text);
            let body = body.strip_suffix('\r').unwrap_or(body);
            if body.contains('\n') || body.contains('\r') {
                return Err(
                    "more than one line on standard input: the AppKey id only; nothing was saved"
                        .into(),
                );
            }
            let id = body.trim();
            if id.is_empty() {
                return Err("nothing on standard input; nothing was saved".into());
            }
            let (_, errs) = store.run_serialized_marks(
                || {
                    let had = keys::present(&base, mode);
                    keys::save_id(&base, mode, &fence, id, replace)?;
                    Ok::<_, String>(had)
                },
                |&had| {
                    let over = if had { ", over the one there" } else { "" };
                    store::MarkUpdate {
                        change: Some((
                            "moomoo_trade_key".into(),
                            String::new(),
                            format!(
                                "the {m} AppKey id was saved beside its key{over} (the value is kept only there), by the station command"
                            ),
                            by.clone(),
                        )),
                        marks: vec![
                            (
                                "the key's age (the day its 30 days count from)",
                                day_mark.into(),
                                Some(r.today.clone()),
                            ),
                            ("the cleared Test", test_mark.into(), None),
                        ],
                    }
                },
            )?;
            record_warnings(&mut warnings, errs);
            Ok(Said {
                lines: vec![format!(
                    "saved the {m} AppKey id (not tested); its 30 days count from {}: Test it on Setup, MOOMOO",
                    r.today
                )],
                warnings,
            })
        }
    }
}

fn owner_of(p: &Path) -> Result<u32, String> {
    use std::os::unix::fs::MetadataExt as _;
    std::fs::metadata(p)
        .map(|m| m.uid())
        .map_err(|_| format!("{} could not be read; nothing was changed", p.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use moomoo_trade::keys::{LIVE_DAY_MARK, LIVE_TEST_MARK, PAPER_DAY_MARK};

    struct W {
        _t: tempfile::TempDir,
        root: PathBuf,
        home: PathBuf,
        uid: u32,
    }

    fn w() -> W {
        use std::os::unix::fs::MetadataExt as _;
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join("home");
        let root = home.join("project");
        std::fs::create_dir_all(root.join("data")).unwrap();
        store::Store::open(&root.join("data/station.db")).unwrap();
        let uid = std::fs::metadata(root.join("data/station.db"))
            .unwrap()
            .uid();
        W {
            _t: t,
            root,
            home,
            uid,
        }
    }

    fn go(w: &W, args: &[&str], terminal: bool, input: &str) -> (bool, String, String) {
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let r = Run {
            root: &w.root,
            args: &args,
            terminal,
            uid: w.uid,
            who: "test",
            base: Some(w.home.join("moomoo-trade-key")),
            data_key: Some(w.home.join("moomoo-key")),
            today: "2026-01-02".into(),
        };
        let (mut out, mut err) = (vec![], vec![]);
        let ok = run(&r, input.as_bytes(), &mut out, &mut err);
        (
            ok,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        )
    }

    fn mark(w: &W, k: &str) -> Option<String> {
        store::Store::open(&w.root.join("data/station.db"))
            .unwrap()
            .mark(k)
            .unwrap()
    }

    #[test]
    fn new_prints_only_the_public_key_and_id_takes_standard_input_only() {
        let w = w();
        let (ok, out, err) = go(&w, &["new", "paper"], true, "");
        assert!(ok, "{err}");
        assert!(out.contains("-----BEGIN PUBLIC KEY-----"), "{out}");
        assert!(!out.contains("PRIVATE"), "{out}");
        let (ok, _, err) = go(&w, &["id", "paper"], true, "app-id-1\n");
        assert!(!ok && err.contains("terminal"), "{err}");
        let (ok, out, err) = go(&w, &["id", "paper"], false, "app-id-1\n");
        assert!(ok, "{err}");
        assert!(!out.contains("app-id-1"), "{out}");
        assert_eq!(mark(&w, PAPER_DAY_MARK).as_deref(), Some("2026-01-02"));
        let (ok, _, err) = go(&w, &["id", "paper"], false, "app-id-2\n");
        assert!(
            !ok && err.contains("--replace") && !err.contains("app-id"),
            "{err}"
        );
        let (ok, _, err) = go(&w, &["id", "paper", "--replace"], false, "app-id-2\r\n");
        assert!(ok, "{err}");
        let (ok, _, err) = go(&w, &["new", "paper"], false, "");
        assert!(!ok && err.contains("--replace"), "{err}");
        let (ok, out, err) = go(&w, &["new", "paper", "--replace"], false, "");
        assert!(ok && out.contains("old AppKey id was taken away"), "{err}");
        assert_eq!(mark(&w, PAPER_DAY_MARK), None);
        let changes = store::Store::open(&w.root.join("data/station.db"))
            .unwrap()
            .query_json(
                "SELECT before, after, by FROM changes WHERE what = 'moomoo_trade_key'",
                &[],
            )
            .unwrap();
        let text = serde_json::to_string(&changes).unwrap();
        assert!(text.contains("paper AppKey id was saved"), "{text}");
        assert!(!text.contains("app-id"), "{text}");
    }

    #[test]
    fn odd_input_and_another_user_are_refused_and_never_echoed() {
        let w = w();
        go(&w, &["new", "paper"], false, "");
        for (input, words) in [
            ("", "nothing on standard input"),
            ("a\nb\n", "more than one line"),
            ("bad id here\n", "shape"),
        ] {
            let (ok, _, err) = go(&w, &["id", "paper"], false, input);
            assert!(!ok && err.contains(words), "{input:?}: {err}");
            if !input.trim().is_empty() {
                assert!(!err.contains(input.trim()), "{err}");
            }
        }
        let (ok, _, err) = go(&w, &["id"], false, "x\n");
        assert!(!ok && err.starts_with("usage"), "{err}");
        let args: Vec<String> = ["new", "paper"].iter().map(|s| s.to_string()).collect();
        let r = Run {
            root: &w.root,
            args: &args,
            terminal: false,
            uid: w.uid + 1,
            who: "test",
            base: Some(w.home.join("moomoo-trade-key")),
            data_key: None,
            today: "2026-01-02".into(),
        };
        let (mut out, mut err) = (vec![], vec![]);
        assert!(!run(&r, &b""[..], &mut out, &mut err));
        assert!(String::from_utf8(err).unwrap().contains("own user"));
    }

    #[test]
    fn the_live_key_follows_the_same_rules_in_its_own_folder_and_marks() {
        let w = w();
        let (ok, out, err) = go(&w, &["new", "live"], true, "");
        assert!(ok, "{err}");
        assert!(out.contains("-----BEGIN PUBLIC KEY-----") && !out.contains("PRIVATE"));
        assert!(
            out.contains("Trade Query only") && out.contains("id live"),
            "{out}"
        );
        let live = w.home.join("moomoo-trade-key").join("live");
        assert!(live.join(keys::PEM_FILE).is_file());
        assert!(!w.home.join("moomoo-trade-key").join("paper").exists());
        let (ok, _, err) = go(&w, &["id", "live"], true, "live-id-1\n");
        assert!(!ok && err.contains("terminal"), "{err}");
        let (ok, out, err) = go(&w, &["id", "live"], false, "live-id-1\n");
        assert!(
            ok && !out.contains("live-id-1") && out.contains("live AppKey id"),
            "{err}"
        );
        assert_eq!(mark(&w, LIVE_DAY_MARK).as_deref(), Some("2026-01-02"));
        assert_eq!(mark(&w, PAPER_DAY_MARK), None);
        store::Store::open(&w.root.join("data/station.db"))
            .unwrap()
            .set_mark(LIVE_TEST_MARK, Some("{}"))
            .unwrap();
        let (ok, _, err) = go(&w, &["id", "live"], false, "live-id-2\n");
        assert!(
            !ok && err.contains("--replace") && !err.contains("live-id"),
            "{err}"
        );
        let (ok, _, err) = go(&w, &["id", "live", "--replace"], false, "live-id-2\n");
        assert!(ok, "{err}");
        assert_eq!(mark(&w, LIVE_TEST_MARK), None);
        let (ok, _, err) = go(&w, &["new", "live"], false, "");
        assert!(!ok && err.contains("--replace"), "{err}");
        let (ok, out, _) = go(&w, &["new", "live", "--replace"], false, "");
        assert!(ok && out.contains("old AppKey id was taken away"), "{out}");
        assert_eq!(mark(&w, LIVE_DAY_MARK), None);
        assert!(!live.join(keys::ID_FILE).exists());
    }

    #[test]
    fn a_folder_in_the_project_is_refused() {
        let w = w();
        let args: Vec<String> = ["new", "paper"].iter().map(|s| s.to_string()).collect();
        let r = Run {
            root: &w.root,
            args: &args,
            terminal: false,
            uid: w.uid,
            who: "test",
            base: Some(w.root.join("moomoo-trade-key")),
            data_key: None,
            today: "2026-01-02".into(),
        };
        let (mut out, mut err) = (vec![], vec![]);
        assert!(!run(&r, &b""[..], &mut out, &mut err));
        assert!(String::from_utf8(err).unwrap().contains("project"));
        assert!(!w.root.join("moomoo-trade-key").exists());
    }
}
