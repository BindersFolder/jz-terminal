use anyhow::{Result, bail};
use rusqlite::{OptionalExtension, params};

use super::{SESSION_LIKE, Store, insert_change_in, now, write_tx};

#[derive(Debug, Clone, PartialEq)]
pub struct SigninKey {
    pub id: i64,
    pub cred_id: String,
    pub kind: String,
    pub name: String,
    pub public_key: String,
    pub alg: i64,
    pub sign_count: i64,
    pub transports: String,
    pub verified_at_add: bool,
    pub touch_ok_signin: bool,
    pub touch_ok_approve: bool,
    pub added_at: String,
    pub last_used_at: Option<String>,
    pub sig: String,
}

const COLS: &str = "id, cred_id, kind, name, public_key, alg, sign_count, transports, \
     verified_at_add, touch_ok_signin, touch_ok_approve, added_at, last_used_at, sig";

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<SigninKey> {
    Ok(SigninKey {
        id: r.get(0)?,
        cred_id: r.get(1)?,
        kind: r.get(2)?,
        name: r.get(3)?,
        public_key: r.get(4)?,
        alg: r.get(5)?,
        sign_count: r.get(6)?,
        transports: r.get(7)?,
        verified_at_add: r.get::<_, i64>(8)? == 1,
        touch_ok_signin: r.get::<_, i64>(9)? == 1,
        touch_ok_approve: r.get::<_, i64>(10)? == 1,
        added_at: r.get(11)?,
        last_used_at: r.get(12)?,
        sig: r.get(13)?,
    })
}

impl Store {
    pub fn signin_keys(&self) -> Result<Vec<SigninKey>> {
        let c = self.conn();
        let mut st = c.prepare(&format!("SELECT {COLS} FROM signin_keys ORDER BY id"))?;
        Ok(st.query_map([], row)?.collect::<rusqlite::Result<_>>()?)
    }

    pub fn signin_key(&self, cred_id: &str) -> Result<Option<SigninKey>> {
        Ok(self
            .conn()
            .query_row(
                &format!("SELECT {COLS} FROM signin_keys WHERE cred_id = ?1"),
                params![cred_id],
                row,
            )
            .optional()?)
    }

    pub fn signin_key_add(&self, k: &SigninKey, max: usize, by: &str) -> Result<i64> {
        let mut c = self.conn();
        let tx = write_tx(&mut c)?;
        let n: i64 = tx.query_row("SELECT COUNT(*) FROM signin_keys", [], |r| r.get(0))?;
        if n as usize >= max {
            bail!("{max} keys are kept already: remove one first");
        }
        let dup: Option<i64> = tx
            .query_row(
                "SELECT id FROM signin_keys WHERE cred_id = ?1",
                params![k.cred_id],
                |r| r.get(0),
            )
            .optional()?;
        if dup.is_some() {
            bail!("this key is kept already");
        }
        tx.execute(
            "INSERT INTO signin_keys (cred_id, kind, name, public_key, alg, sign_count, transports, \
             verified_at_add, touch_ok_signin, touch_ok_approve, added_at, last_used_at, sig) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, NULL, ?12)",
            params![
                k.cred_id,
                k.kind,
                k.name,
                k.public_key,
                k.alg,
                k.sign_count,
                k.transports,
                k.verified_at_add as i64,
                k.touch_ok_signin as i64,
                k.touch_ok_approve as i64,
                k.added_at,
                k.sig
            ],
        )?;
        let id = tx.last_insert_rowid();
        insert_change_in(
            &tx,
            (
                "signin_key",
                "",
                &format!("added: {} ({})", k.name, k.kind),
                by,
            ),
        )?;
        tx.commit()?;
        Ok(id)
    }

    pub fn signin_key_used(&self, id: i64, from: i64, to: i64) -> Result<bool> {
        let n = self.conn().execute(
            "UPDATE signin_keys SET sign_count = ?3, last_used_at = ?4 WHERE id = ?1 AND sign_count = ?2",
            params![id, from, to, now()],
        )?;
        Ok(n == 1)
    }

    pub fn signin_key_switches(
        &self,
        id: i64,
        signin: bool,
        approve: bool,
        sig: &str,
        by: &str,
    ) -> Result<()> {
        let mut c = self.conn();
        let tx = write_tx(&mut c)?;
        let name: Option<String> = tx
            .query_row(
                "SELECT name FROM signin_keys WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .optional()?;
        let Some(name) = name else {
            bail!("no such key");
        };
        tx.execute(
            "UPDATE signin_keys SET touch_ok_signin = ?2, touch_ok_approve = ?3, sig = ?4 WHERE id = ?1",
            params![id, signin as i64, approve as i64, sig],
        )?;
        let word = |b: bool| {
            if b {
                "a touch is enough"
            } else {
                "PIN or fingerprint"
            }
        };
        insert_change_in(
            &tx,
            (
                "signin_key",
                "",
                &format!(
                    "{name}: to sign in, {}; to approve, {}",
                    word(signin),
                    word(approve)
                ),
                by,
            ),
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn signin_key_remove(&self, id: i64, by: &str) -> Result<Option<String>> {
        let mut c = self.conn();
        let tx = write_tx(&mut c)?;
        let name: Option<String> = tx
            .query_row(
                "SELECT name FROM signin_keys WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(n) = &name {
            tx.execute("DELETE FROM signin_keys WHERE id = ?1", params![id])?;
            insert_change_in(&tx, ("signin_key", "", &format!("removed: {n}"), by))?;
        }
        tx.commit()?;
        Ok(name)
    }

    pub fn signin_keys_forget_all(&self, how: &str, by: &str) -> Result<usize> {
        let mut c = self.conn();
        let tx = write_tx(&mut c)?;
        let n = tx.execute("DELETE FROM signin_keys", [])?;
        tx.execute(
            "DELETE FROM screen_marks WHERE key LIKE ?1",
            params![SESSION_LIKE],
        )?;
        insert_change_in(
            &tx,
            (
                "signin_key",
                "",
                &format!("every key removed ({n}) and every login ended: {how}"),
                by,
            ),
        )?;
        tx.commit()?;
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(cred: &str) -> SigninKey {
        SigninKey {
            id: 0,
            cred_id: cred.into(),
            kind: "device".into(),
            name: format!("key {cred}"),
            public_key: "BPUB".into(),
            alg: -7,
            sign_count: 0,
            transports: "internal".into(),
            verified_at_add: true,
            touch_ok_signin: false,
            touch_ok_approve: false,
            added_at: now(),
            last_used_at: None,
            sig: "s".into(),
        }
    }

    #[test]
    fn keys_are_kept_capped_used_switched_removed_and_forgotten() {
        let s = Store::open_in_memory().unwrap();
        let id = s.signin_key_add(&key("a"), 2, "t").unwrap();
        assert!(
            s.signin_key_add(&key("a"), 2, "t").is_err(),
            "the same key twice"
        );
        s.signin_key_add(&key("b"), 2, "t").unwrap();
        assert!(s.signin_key_add(&key("c"), 2, "t").is_err(), "the cap");
        assert_eq!(s.signin_keys().unwrap().len(), 2);
        let k = s.signin_key("a").unwrap().unwrap();
        assert_eq!((k.id, k.sign_count, k.last_used_at.clone()), (id, 0, None));
        assert!(s.signin_key_used(id, 0, 5).unwrap());
        assert!(!s.signin_key_used(id, 0, 6).unwrap(), "a stale counter");
        let k = s.signin_key("a").unwrap().unwrap();
        assert_eq!(k.sign_count, 5);
        assert!(k.last_used_at.is_some());
        s.signin_key_switches(id, true, false, "s2", "t").unwrap();
        let k = s.signin_key("a").unwrap().unwrap();
        assert!(k.touch_ok_signin && !k.touch_ok_approve && k.sig == "s2");
        assert_eq!(
            s.signin_key_remove(id, "t").unwrap().as_deref(),
            Some("key a")
        );
        assert_eq!(s.signin_key_remove(id, "t").unwrap(), None);
        s.set_screen_hash_once("h", "t").unwrap();
        s.session_add(
            &crate::SessionRow {
                key_hash: "k".into(),
                started: now(),
                ends: "2999-01-01T00:00:00.000Z".into(),
                password: "p".into(),
            },
            &now(),
            20,
        )
        .unwrap();
        assert_eq!(s.signin_keys_forget_all("the reset", "t").unwrap(), 1);
        assert!(s.signin_keys().unwrap().is_empty());
        assert_eq!(s.session("k").unwrap(), None, "every login ended");
        let ch = s
            .query_json(
                "SELECT after FROM changes WHERE what = 'signin_key' ORDER BY id",
                &[],
            )
            .unwrap();
        assert_eq!(ch.len(), 5, "{ch:?}");
    }
}
