use anyhow::{Result, bail};
use rusqlite::{OptionalExtension, params};

use super::{Store, now, write_tx};

#[derive(Debug, Clone, PartialEq)]
pub struct LayoutRow {
    pub id: i64,
    pub name: String,
    pub version: i64,
    pub body: String,
    pub created_at: String,
    pub updated_at: String,
}

const COLS: &str = "id, name, version, body, created_at, updated_at";

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<LayoutRow> {
    Ok(LayoutRow {
        id: r.get(0)?,
        name: r.get(1)?,
        version: r.get(2)?,
        body: r.get(3)?,
        created_at: r.get(4)?,
        updated_at: r.get(5)?,
    })
}

impl Store {
    pub fn layouts(&self) -> Result<Vec<LayoutRow>> {
        let c = self.conn();
        let mut st = c.prepare(&format!(
            "SELECT {COLS} FROM layouts WHERE deleted_at IS NULL ORDER BY name COLLATE NOCASE"
        ))?;
        Ok(st.query_map([], row)?.collect::<rusqlite::Result<_>>()?)
    }

    pub fn layout(&self, name: &str) -> Result<Option<LayoutRow>> {
        Ok(self
            .conn()
            .query_row(
                &format!(
                    "SELECT {COLS} FROM layouts WHERE deleted_at IS NULL AND name = ?1 COLLATE NOCASE"
                ),
                params![name],
                row,
            )
            .optional()?)
    }

    pub fn layout_save(
        &self,
        name: &str,
        version: i64,
        body: &str,
        cap: usize,
    ) -> Result<LayoutRow> {
        let mut c = self.conn();
        let tx = write_tx(&mut c)?;
        let t = now();
        let had: Option<i64> = tx
            .query_row(
                "SELECT id FROM layouts WHERE deleted_at IS NULL AND name = ?1 COLLATE NOCASE",
                params![name],
                |r| r.get(0),
            )
            .optional()?;
        let id = match had {
            Some(id) => {
                tx.execute(
                    "UPDATE layouts SET name = ?1, version = ?2, body = ?3, updated_at = ?4 WHERE id = ?5",
                    params![name, version, body, t, id],
                )?;
                id
            }
            None => {
                let n: i64 = tx.query_row(
                    "SELECT COUNT(*) FROM layouts WHERE deleted_at IS NULL",
                    [],
                    |r| r.get(0),
                )?;
                if n as usize >= cap {
                    bail!("{cap} layouts are kept already: delete one first");
                }
                tx.execute(
                    "INSERT INTO layouts (name, version, body, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?4)",
                    params![name, version, body, t],
                )?;
                tx.last_insert_rowid()
            }
        };
        let r = tx.query_row(
            &format!("SELECT {COLS} FROM layouts WHERE id = ?1"),
            params![id],
            row,
        )?;
        tx.commit()?;
        Ok(r)
    }

    pub fn layout_rename(&self, from: &str, to: &str) -> Result<LayoutRow> {
        let mut c = self.conn();
        let tx = write_tx(&mut c)?;
        let Some(id): Option<i64> = tx
            .query_row(
                "SELECT id FROM layouts WHERE deleted_at IS NULL AND name = ?1 COLLATE NOCASE",
                params![from],
                |r| r.get(0),
            )
            .optional()?
        else {
            bail!("no saved layout named {from}");
        };
        let other: Option<i64> = tx
            .query_row(
                "SELECT id FROM layouts WHERE deleted_at IS NULL AND name = ?1 COLLATE NOCASE AND id != ?2",
                params![to, id],
                |r| r.get(0),
            )
            .optional()?;
        if other.is_some() {
            bail!("a layout named {to} is kept already");
        }
        tx.execute(
            "UPDATE layouts SET name = ?1, updated_at = ?2 WHERE id = ?3",
            params![to, now(), id],
        )?;
        let r = tx.query_row(
            &format!("SELECT {COLS} FROM layouts WHERE id = ?1"),
            params![id],
            row,
        )?;
        tx.commit()?;
        Ok(r)
    }

    pub fn layout_delete(&self, name: &str) -> Result<()> {
        let n = self.conn().execute(
            "UPDATE layouts SET deleted_at = ?1 WHERE deleted_at IS NULL AND name = ?2 COLLATE NOCASE",
            params![now(), name],
        )?;
        if n == 0 {
            bail!("no saved layout named {name}");
        }
        Ok(())
    }

    pub fn layout_marks(&self) -> Result<Option<String>> {
        Ok(self
            .conn()
            .query_row("SELECT body FROM layout_marks WHERE id = 1", [], |r| {
                r.get(0)
            })
            .optional()?)
    }

    pub fn set_layout_marks(&self, body: &str) -> Result<()> {
        self.conn().execute(
            "INSERT INTO layout_marks (id, body, updated_at) VALUES (1, ?1, ?2) \
             ON CONFLICT(id) DO UPDATE SET body = excluded.body, updated_at = excluded.updated_at",
            params![body, now()],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_are_saved_replaced_capped_renamed_and_deleted_kept() {
        let s = Store::open_in_memory().unwrap();
        let a = s.layout_save("Mine", 1, "{}", 2).unwrap();
        let b = s.layout_save("mine", 1, "{\"x\":1}", 2).unwrap();
        assert_eq!(
            (a.id, b.body.as_str(), b.name.as_str()),
            (b.id, "{\"x\":1}", "mine")
        );
        s.layout_save("Other", 1, "{}", 2).unwrap();
        assert!(s.layout_save("Third", 1, "{}", 2).is_err(), "the cap");
        assert!(s.layout_rename("mine", "OTHER").is_err(), "a name kept");
        assert_eq!(s.layout_rename("MINE", "Gap").unwrap().name, "Gap");
        s.layout_delete("gap").unwrap();
        assert!(s.layout("Gap").unwrap().is_none());
        assert!(s.layout_delete("gap").is_err());
        assert_eq!(s.layouts().unwrap().len(), 1);
        let kept: i64 = s
            .conn()
            .query_row("SELECT COUNT(*) FROM layouts", [], |r| r.get(0))
            .unwrap();
        assert_eq!(kept, 2, "a delete keeps the row");
        s.layout_save("Gap", 1, "{}", 2).unwrap();
        assert_eq!(s.layouts().unwrap().len(), 2);
    }

    #[test]
    fn the_marks_are_one_row() {
        let s = Store::open_in_memory().unwrap();
        assert_eq!(s.layout_marks().unwrap(), None);
        s.set_layout_marks("{\"starred\":[]}").unwrap();
        s.set_layout_marks("{\"starred\":[\"A\"]}").unwrap();
        assert_eq!(
            s.layout_marks().unwrap().as_deref(),
            Some("{\"starred\":[\"A\"]}")
        );
    }
}
