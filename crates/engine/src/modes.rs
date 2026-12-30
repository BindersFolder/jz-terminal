use std::collections::BTreeMap;
use std::path::Path;

use anyhow::Result;
use station_core::{Autonomy, Mode};
use store::Store;

use crate::seal;

#[derive(Debug, Clone, PartialEq)]
pub struct ModeRow {
    pub mode: Mode,
    pub live_autonomy: Autonomy,
    pub set_by: String,
    pub set_at: String,
}

fn text(strategy: &str, mode: &str, live_autonomy: &str, set_at: &str) -> String {
    format!("strategy_mode|{strategy}|{mode}|{live_autonomy}|{set_at}")
}

pub fn sign(
    root: &Path,
    strategy: &str,
    mode: Mode,
    live_autonomy: Autonomy,
    set_at: &str,
) -> Result<String> {
    let (k, _) = seal::key(root)?;
    Ok(seal::hmac_hex(
        &k,
        text(strategy, mode.as_str(), live_autonomy.as_str(), set_at).as_bytes(),
    ))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    Unsigned,
    Older,
}

pub fn mark_path(root: &Path) -> std::path::PathBuf {
    root.join("gateway/live_modes")
}

pub fn copy_path(root: &Path) -> std::path::PathBuf {
    root.join("gateway/live_modes.copy")
}

#[derive(Debug, Clone, PartialEq)]
enum MarkFile {
    Missing,
    Bad,
    Good(BTreeMap<String, String>),
}

fn sum(text: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn read_marks(p: &Path) -> MarkFile {
    let Ok(t) = std::fs::read_to_string(p) else {
        return MarkFile::Missing;
    };
    let t = t.trim_end_matches('\n');
    let (body, last) = match t.rsplit_once('\n') {
        Some((b, l)) => (format!("{b}\n"), l),
        None => (String::new(), t),
    };
    if last.strip_prefix("sum ") != Some(sum(&body).as_str()) {
        return older_marks(t).map_or(MarkFile::Bad, MarkFile::Good);
    }
    MarkFile::Good(
        body.lines()
            .filter_map(|l| {
                let (a, b) = l.split_once(' ')?;
                Some((a.to_string(), b.trim().to_string()))
            })
            .collect(),
    )
}

fn older_marks(t: &str) -> Option<BTreeMap<String, String>> {
    let mut m = BTreeMap::new();
    for l in t.lines() {
        let (a, b) = l.split_once(' ')?;
        let name_ok = !a.is_empty()
            && a != "sum"
            && a.chars()
                .all(|c| c.is_ascii_alphanumeric() || "_:.-".contains(c));
        let sig_ok = b.len() == 64 && b.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f'));
        if !name_ok || !sig_ok {
            return None;
        }
        m.insert(a.to_string(), b.to_string());
    }
    (!m.is_empty()).then_some(m)
}

pub fn upgrade_marks(root: &Path) -> Result<bool> {
    let Ok(t) = std::fs::read_to_string(mark_path(root)) else {
        return Ok(false);
    };
    if copy_path(root).exists() {
        return Ok(false);
    }
    let Some(m) = older_marks(t.trim_end_matches('\n')) else {
        return Ok(false);
    };
    write_marks(root, &m)?;
    Ok(true)
}

fn marks(root: &Path) -> BTreeMap<String, String> {
    match (read_marks(&mark_path(root)), read_marks(&copy_path(root))) {
        (MarkFile::Good(a), MarkFile::Good(b)) => {
            a.into_iter().filter(|(k, v)| b.get(k) == Some(v)).collect()
        }
        (MarkFile::Good(a), _) | (_, MarkFile::Good(a)) => a,
        _ => BTreeMap::new(),
    }
}

pub fn marks_problem(root: &Path, store: &Store) -> Option<String> {
    let needed = store
        .strategy_mode_rows()
        .unwrap_or_default()
        .iter()
        .any(|r| r.1 == "live" || r.2 != "alerts")
        || !store.mode_switch_rows().unwrap_or_default().is_empty();
    let (a, b) = (read_marks(&mark_path(root)), read_marks(&copy_path(root)));
    match (&a, &b) {
        (MarkFile::Good(x), MarkFile::Good(y)) if x == y => None,
        (MarkFile::Missing, MarkFile::Missing) if !needed => None,
        (MarkFile::Good(_), MarkFile::Good(_)) => Some(
            "gateway/live_modes and its checked copy do not match: a strategy they disagree on reads paper and alerts until you set it again on Strategies".into(),
        ),
        (MarkFile::Good(_), _) => Some(format!(
            "gateway/live_modes' checked copy is {}: the program puts it back from gateway/live_modes",
            if b == MarkFile::Missing { "missing" } else { "damaged" }
        )),
        (_, MarkFile::Good(_)) => Some(format!(
            "gateway/live_modes is {}: the program puts it back from its checked copy",
            if a == MarkFile::Missing { "missing" } else { "damaged" }
        )),
        _ => Some(
            "gateway/live_modes and its checked copy are both missing or damaged: every live strategy reads PAPER and alerts until you set it again on Strategies (look at its live book first)".into(),
        ),
    }
}

pub fn repair_marks(root: &Path) -> Result<Option<String>> {
    match (read_marks(&mark_path(root)), read_marks(&copy_path(root))) {
        (MarkFile::Good(a), MarkFile::Good(b)) if a != b => Ok(None),
        (MarkFile::Good(_), MarkFile::Good(_)) => Ok(None),
        (MarkFile::Good(a), _) | (_, MarkFile::Good(a)) => {
            write_marks(root, &a)?;
            Ok(Some("put back from the other, checked copy".into()))
        }
        _ => Ok(None),
    }
}

pub fn mark(root: &Path, strategy: &str, sig: &str) -> Result<()> {
    let mut m = marks(root);
    m.insert(strategy.to_string(), sig.to_string());
    write_marks(root, &m)
}

fn write_marks(root: &Path, m: &BTreeMap<String, String>) -> Result<()> {
    let body: String = m.iter().map(|(a, b)| format!("{a} {b}\n")).collect();
    let text = format!("{body}sum {}\n", sum(&body));
    for p in [copy_path(root), mark_path(root)] {
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d)?;
        }
        let tmp = std::path::PathBuf::from(format!("{}.new", p.display()));
        std::fs::write(&tmp, &text)?;
        std::fs::rename(&tmp, &p)?;
    }
    Ok(())
}

pub type Rows = (BTreeMap<String, ModeRow>, Vec<(String, Why)>);

pub fn read(root: &Path, store: &Store) -> Result<Rows> {
    let rows = store.strategy_mode_rows()?;
    let mut ok = BTreeMap::new();
    let mut bad = vec![];
    let Some(k) = seal::key_if_present(root) else {
        bad.extend(rows.into_iter().map(|r| (r.0, Why::Unsigned)));
        return Ok((ok, bad));
    };
    let marked = marks(root);
    for (strategy, mode, aut, sig, by, at) in rows {
        let want = seal::hmac_hex(&k, text(&strategy, &mode, &aut, &at).as_bytes());
        let parsed = (
            match mode.as_str() {
                "paper" => Some(Mode::Paper),
                "live" => Some(Mode::Live),
                _ => None,
            },
            match aut.as_str() {
                "alerts" => Some(Autonomy::Alerts),
                "approve" => Some(Autonomy::Approve),
                "auto" => Some(Autonomy::Auto),
                _ => None,
            },
        );
        match parsed {
            (Some(m), Some(a))
                if want == sig
                    && (m == Mode::Live || a != Autonomy::Alerts)
                    && marked.get(&strategy) != Some(&sig) =>
            {
                bad.push((strategy, Why::Older))
            }
            (Some(m), Some(a)) if want == sig => {
                ok.insert(
                    strategy,
                    ModeRow {
                        mode: m,
                        live_autonomy: a,
                        set_by: by,
                        set_at: at,
                    },
                );
            }
            _ => bad.push((strategy, Why::Unsigned)),
        }
    }
    Ok((ok, bad))
}

#[derive(Debug, Clone, PartialEq)]
pub struct Waiting {
    pub to: Mode,
    pub set_by: String,
    pub set_at: String,
    pub why: String,
}

fn switch_text(strategy: &str, to: &str, set_at: &str) -> String {
    format!("mode_switch|{strategy}|{to}|{set_at}")
}

pub fn switch_key(strategy: &str) -> String {
    format!("switch:{strategy}")
}

pub fn sign_switch(root: &Path, strategy: &str, to: Mode, set_at: &str) -> Result<String> {
    let (k, _) = seal::key(root)?;
    Ok(seal::hmac_hex(
        &k,
        switch_text(strategy, to.as_str(), set_at).as_bytes(),
    ))
}

pub fn unmark(root: &Path, key: &str) -> Result<()> {
    let mut m = marks(root);
    if m.remove(key).is_none() {
        return Ok(());
    }
    write_marks(root, &m)
}

pub fn read_switches(
    root: &Path,
    store: &Store,
) -> Result<(BTreeMap<String, Waiting>, Vec<String>)> {
    let rows = store.mode_switch_rows()?;
    let mut ok = BTreeMap::new();
    let mut bad = vec![];
    let Some(k) = seal::key_if_present(root) else {
        bad.extend(rows.into_iter().map(|r| r.0));
        return Ok((ok, bad));
    };
    let marked = marks(root);
    for (strategy, to, sig, by, at, why) in rows {
        let want = seal::hmac_hex(&k, switch_text(&strategy, &to, &at).as_bytes());
        let to = match to.as_str() {
            "paper" => Some(Mode::Paper),
            "live" => Some(Mode::Live),
            _ => None,
        };
        match to {
            Some(to) if want == sig && marked.get(&switch_key(&strategy)) == Some(&sig) => {
                ok.insert(
                    strategy,
                    Waiting {
                        to,
                        set_by: by,
                        set_at: at,
                        why,
                    },
                );
            }
            _ => bad.push(strategy),
        }
    }
    Ok((ok, bad))
}

pub fn mode_of(rows: &BTreeMap<String, ModeRow>, strategy: &str) -> Mode {
    rows.get(strategy).map(|r| r.mode).unwrap_or(Mode::Paper)
}

pub fn live_autonomy_of(rows: &BTreeMap<String, ModeRow>, strategy: &str) -> Autonomy {
    rows.get(strategy)
        .map(|r| r.live_autonomy)
        .unwrap_or(Autonomy::Alerts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_signed_row_makes_a_strategy_live() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let store = Store::open_in_memory().unwrap();
        let at = "2026-11-28T12:00:00.000Z";
        assert!(read(root, &store).unwrap().0.is_empty());
        assert!(!root.join("data/seal.key").exists());
        let good = sign(root, "bot1", Mode::Live, Autonomy::Auto, at).unwrap();
        store
            .set_mode_row(
                "bot1",
                Mode::Live,
                "auto",
                &good,
                at,
                "t",
                "mode.bot1",
                "",
                "",
            )
            .unwrap();
        mark(root, "bot1", &good).unwrap();
        let (ok, bad) = read(root, &store).unwrap();
        assert_eq!(mode_of(&ok, "bot1"), Mode::Live);
        assert_eq!(live_autonomy_of(&ok, "bot1"), Autonomy::Auto);
        assert!(bad.is_empty());
        store
            .set_mode_row(
                "bot1_ai",
                Mode::Live,
                "auto",
                &good,
                at,
                "t",
                "mode.bot1_ai",
                "",
                "",
            )
            .unwrap();
        store
            .set_mode_row("me", Mode::Live, "auto", "00", at, "t", "mode.me", "", "")
            .unwrap();
        let (ok, bad) = read(root, &store).unwrap();
        assert_eq!(mode_of(&ok, "bot1_ai"), Mode::Paper);
        assert_eq!(mode_of(&ok, "me"), Mode::Paper);
        assert_eq!(live_autonomy_of(&ok, "me"), Autonomy::Alerts);
        assert_eq!(
            bad,
            vec![
                ("bot1_ai".to_string(), Why::Unsigned),
                ("me".to_string(), Why::Unsigned)
            ]
        );
        std::fs::remove_file(root.join("data/seal.key")).unwrap();
        let (ok, _) = read(root, &store).unwrap();
        assert_eq!(mode_of(&ok, "bot1"), Mode::Paper);
    }

    #[test]
    fn an_old_copy_of_the_store_put_back_brings_no_live_back() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let db = root.join("station.db");
        let store = Store::open(&db).unwrap();
        let set = |st: &Store, m: Mode, a: Autonomy, at: &str| {
            let sig = sign(root, "bot1", m, a, at).unwrap();
            st.set_mode_row("bot1", m, a.as_str(), &sig, at, "t", "mode.bot1", "", "")
                .unwrap();
            mark(root, "bot1", &sig).unwrap();
        };
        set(
            &store,
            Mode::Live,
            Autonomy::Auto,
            "2026-11-28T12:00:00.000Z",
        );
        assert_eq!(mode_of(&read(root, &store).unwrap().0, "bot1"), Mode::Live);
        drop(store);
        let copy = root.join("copy.db");
        std::fs::copy(&db, &copy).unwrap();
        let store = Store::open(&db).unwrap();
        set(
            &store,
            Mode::Paper,
            Autonomy::Alerts,
            "2026-11-29T12:00:00.000Z",
        );
        assert_eq!(mode_of(&read(root, &store).unwrap().0, "bot1"), Mode::Paper);
        drop(store);
        for side in ["station.db-wal", "station.db-shm"] {
            let _ = std::fs::remove_file(root.join(side));
        }
        std::fs::copy(&copy, &db).unwrap();
        let store = Store::open(&db).unwrap();
        let (ok, bad) = read(root, &store).unwrap();
        assert_eq!(mode_of(&ok, "bot1"), Mode::Paper);
        assert_eq!(live_autonomy_of(&ok, "bot1"), Autonomy::Alerts);
        assert_eq!(bad, vec![("bot1".to_string(), Why::Older)]);
        set(
            &store,
            Mode::Live,
            Autonomy::Alerts,
            "2026-11-30T12:00:00.000Z",
        );
        assert_eq!(mode_of(&read(root, &store).unwrap().0, "bot1"), Mode::Live);
    }

    #[test]
    fn live_modes_is_kept_with_a_checked_copy_and_never_heals_toward_live() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let store = Store::open_in_memory().unwrap();
        let at = "2026-11-28T12:00:00.000Z";
        let sig = sign(root, "bot1", Mode::Live, Autonomy::Alerts, at).unwrap();
        store
            .set_mode_row(
                "bot1",
                Mode::Live,
                "alerts",
                &sig,
                at,
                "t",
                "mode.bot1",
                "",
                "",
            )
            .unwrap();
        mark(root, "bot1", &sig).unwrap();
        let live = |st: &Store| mode_of(&read(root, st).unwrap().0, "bot1");
        assert_eq!(live(&store), Mode::Live);
        assert!(marks_problem(root, &store).is_none());
        let main = std::fs::read_to_string(mark_path(root)).unwrap();
        assert_eq!(main, std::fs::read_to_string(copy_path(root)).unwrap());
        assert!(main.lines().last().unwrap().starts_with("sum "), "{main}");
        std::fs::remove_file(mark_path(root)).unwrap();
        assert_eq!(live(&store), Mode::Live);
        assert!(marks_problem(root, &store).unwrap().contains("is missing"));
        assert!(repair_marks(root).unwrap().is_some());
        assert!(marks_problem(root, &store).is_none());
        assert_eq!(std::fs::read_to_string(mark_path(root)).unwrap(), main);
        std::fs::write(copy_path(root), main.replace("bot1", "bot2")).unwrap();
        assert_eq!(live(&store), Mode::Live);
        assert!(marks_problem(root, &store).unwrap().contains("damaged"));
        repair_marks(root).unwrap();
        assert!(marks_problem(root, &store).is_none());
        write_marks(root, &BTreeMap::new()).unwrap();
        std::fs::write(copy_path(root), &main).unwrap();
        assert_eq!(live(&store), Mode::Paper, "never healed toward live");
        assert!(
            marks_problem(root, &store)
                .unwrap()
                .contains("do not match")
        );
        assert!(repair_marks(root).unwrap().is_none());
        assert_eq!(std::fs::read_to_string(copy_path(root)).unwrap(), main);
        std::fs::remove_file(mark_path(root)).unwrap();
        std::fs::remove_file(copy_path(root)).unwrap();
        assert_eq!(live(&store), Mode::Paper);
        assert!(
            marks_problem(root, &store)
                .unwrap()
                .contains("both missing")
        );
        let empty = Store::open_in_memory().unwrap();
        assert!(marks_problem(root, &empty).is_none());
    }

    #[test]
    fn a_marks_file_from_an_older_build_reads_as_it_did() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let store = Store::open_in_memory().unwrap();
        let at = "2026-11-28T12:00:00.000Z";
        let sig = sign(root, "bot1", Mode::Live, Autonomy::Auto, at).unwrap();
        store
            .set_mode_row(
                "bot1",
                Mode::Live,
                "auto",
                &sig,
                at,
                "t",
                "mode.bot1",
                "",
                "",
            )
            .unwrap();
        std::fs::create_dir_all(root.join("gateway")).unwrap();
        std::fs::write(mark_path(root), format!("bot1 {sig}\n")).unwrap();
        let (ok, bad) = read(root, &store).unwrap();
        assert_eq!(mode_of(&ok, "bot1"), Mode::Live);
        assert_eq!(live_autonomy_of(&ok, "bot1"), Autonomy::Auto);
        assert!(bad.is_empty());
        assert!(upgrade_marks(root).unwrap());
        assert!(marks_problem(root, &store).is_none());
        let main = std::fs::read_to_string(mark_path(root)).unwrap();
        assert!(main.lines().last().unwrap().starts_with("sum "), "{main}");
        assert_eq!(main, std::fs::read_to_string(copy_path(root)).unwrap());
        assert_eq!(mode_of(&read(root, &store).unwrap().0, "bot1"), Mode::Live);
        assert!(!upgrade_marks(root).unwrap(), "once");
        std::fs::remove_file(copy_path(root)).unwrap();
        std::fs::write(mark_path(root), format!("bot1 {sig} x\n")).unwrap();
        assert!(!upgrade_marks(root).unwrap());
        assert!(marks_problem(root, &store).unwrap().contains("damaged"));
        assert_eq!(mode_of(&read(root, &store).unwrap().0, "bot1"), Mode::Paper);
    }
}
