use anyhow::Result;
use chrono::{DateTime, Utc};
use rusqlite::{OptionalExtension, params};
use serde::Serialize;

use super::{Store, now, stamp};

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DailyName {
    pub day: String,
    pub symbol: String,
    pub at: String,
    pub met: u8,
    pub line: u8,
    pub listed: bool,
    pub copied_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DailyList {
    pub day: String,
    pub watchlist_id: Option<i64>,
    pub copy_id: Option<String>,
    pub created_at: String,
    pub retired_at: Option<String>,
    pub copy_retired_at: Option<String>,
    pub copy_asked_at: Option<String>,
}

const LIST_COLS: &str = "day, watchlist_id, copy_id, created_at, retired_at, copy_retired_at, \
     (SELECT a.at FROM scanner_daily_copy_asked a WHERE a.day = scanner_daily_lists.day)";

fn list_row(r: &rusqlite::Row) -> rusqlite::Result<DailyList> {
    Ok(DailyList {
        day: r.get(0)?,
        watchlist_id: r.get(1)?,
        copy_id: r.get(2)?,
        created_at: r.get(3)?,
        retired_at: r.get(4)?,
        copy_retired_at: r.get(5)?,
        copy_asked_at: r.get(6)?,
    })
}

impl Store {
    /// True only the first time this symbol reaches the line this day.
    pub fn daily_reach(
        &self,
        day: &str,
        symbol: &str,
        at: DateTime<Utc>,
        met: u8,
        line: u8,
    ) -> Result<bool> {
        Ok(self.conn().execute(
            "INSERT OR IGNORE INTO scanner_daily_names (day, symbol, at, met, line) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![day, symbol, stamp(at), met, line],
        )? == 1)
    }

    pub fn daily_names(&self, day: &str) -> Result<Vec<DailyName>> {
        let c = self.conn();
        let mut st = c.prepare_cached(
            "SELECT day, symbol, at, met, line, listed, copied_at FROM scanner_daily_names WHERE day = ?1 ORDER BY at, symbol",
        )?;
        let rows = st
            .query_map([day], |r| {
                Ok(DailyName {
                    day: r.get(0)?,
                    symbol: r.get(1)?,
                    at: r.get(2)?,
                    met: r.get(3)?,
                    line: r.get(4)?,
                    listed: r.get::<_, i64>(5)? != 0,
                    copied_at: r.get(6)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    pub fn daily_mark_listed(&self, day: &str, symbol: &str) -> Result<()> {
        self.conn().execute(
            "UPDATE scanner_daily_names SET listed = 1 WHERE day = ?1 AND symbol = ?2",
            params![day, symbol],
        )?;
        Ok(())
    }

    pub fn daily_mark_copied(&self, day: &str, symbols: &[String]) -> Result<()> {
        let c = self.conn();
        let t = now();
        for s in symbols {
            c.execute(
                "UPDATE scanner_daily_names SET copied_at = ?3 WHERE day = ?1 AND symbol = ?2 AND copied_at IS NULL",
                params![day, s, t],
            )?;
        }
        Ok(())
    }

    pub fn daily_list(&self, day: &str) -> Result<Option<DailyList>> {
        Ok(self
            .conn()
            .query_row(
                &format!("SELECT {LIST_COLS} FROM scanner_daily_lists WHERE day = ?1"),
                [day],
                list_row,
            )
            .optional()?)
    }

    /// Every day's list, newest first.
    pub fn daily_lists(&self) -> Result<Vec<DailyList>> {
        let c = self.conn();
        let mut st = c.prepare_cached(&format!(
            "SELECT {LIST_COLS} FROM scanner_daily_lists ORDER BY day DESC"
        ))?;
        let rows = st
            .query_map([], list_row)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    pub fn daily_list_set(&self, day: &str, watchlist_id: i64) -> Result<()> {
        self.conn().execute(
            "INSERT INTO scanner_daily_lists (day, watchlist_id, created_at) VALUES (?1, ?2, ?3) ON CONFLICT(day) DO UPDATE SET watchlist_id = excluded.watchlist_id",
            params![day, watchlist_id, now()],
        )?;
        Ok(())
    }

    pub fn daily_list_retired(&self, day: &str) -> Result<()> {
        self.conn().execute(
            "UPDATE scanner_daily_lists SET retired_at = ?2 WHERE day = ?1 AND retired_at IS NULL",
            params![day, now()],
        )?;
        Ok(())
    }

    pub fn daily_copy_set(&self, day: &str, copy_id: &str) -> Result<()> {
        self.conn().execute(
            "UPDATE scanner_daily_lists SET copy_id = ?2 WHERE day = ?1",
            params![day, copy_id],
        )?;
        Ok(())
    }

    /// Written before the create is sent, so an unanswered create is known.
    pub fn daily_copy_asked(&self, day: &str) -> Result<()> {
        self.conn().execute(
            "INSERT OR IGNORE INTO scanner_daily_copy_asked (day, at) VALUES (?1, ?2)",
            params![day, now()],
        )?;
        Ok(())
    }

    /// Taken off when Webull clearly refused the create.
    pub fn daily_copy_unasked(&self, day: &str) -> Result<()> {
        self.conn().execute(
            "DELETE FROM scanner_daily_copy_asked WHERE day = ?1",
            params![day],
        )?;
        Ok(())
    }

    pub fn daily_copy_retired(&self, day: &str) -> Result<()> {
        self.conn().execute(
            "UPDATE scanner_daily_lists SET copy_retired_at = ?2 WHERE day = ?1 AND copy_retired_at IS NULL",
            params![day, now()],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_symbol_reaches_the_line_once_a_day_and_lists_age_out_newest_first() {
        let s = Store::open_in_memory().unwrap();
        let at = DateTime::parse_from_rfc3339("2026-12-11T15:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        assert!(s.daily_reach("2026-12-11", "ABCD", at, 4, 4).unwrap());
        assert!(!s.daily_reach("2026-12-11", "ABCD", at, 5, 4).unwrap());
        assert!(s.daily_reach("2026-12-12", "ABCD", at, 5, 4).unwrap());
        s.daily_mark_listed("2026-12-11", "ABCD").unwrap();
        s.daily_mark_copied("2026-12-11", &["ABCD".into()]).unwrap();
        let n = s.daily_names("2026-12-11").unwrap();
        assert_eq!(n.len(), 1);
        assert_eq!((n[0].met, n[0].listed), (4, true));
        assert!(n[0].copied_at.is_some());
        assert!(s.daily_list("2026-12-11").unwrap().is_none());
        s.daily_list_set("2026-12-11", 7).unwrap();
        s.daily_list_set("2026-12-12", 8).unwrap();
        assert!(
            s.daily_list("2026-12-11")
                .unwrap()
                .unwrap()
                .copy_asked_at
                .is_none()
        );
        s.daily_copy_asked("2026-12-11").unwrap();
        s.daily_copy_set("2026-12-11", "w1").unwrap();
        s.daily_list_retired("2026-12-11").unwrap();
        s.daily_copy_retired("2026-12-11").unwrap();
        let l = s.daily_lists().unwrap();
        assert_eq!(l[0].day, "2026-12-12");
        assert_eq!(l[1].copy_id.as_deref(), Some("w1"));
        assert!(l[1].copy_asked_at.is_some() && l[0].copy_asked_at.is_none());
        assert!(l[1].retired_at.is_some() && l[1].copy_retired_at.is_some());
        assert!(l[0].retired_at.is_none());
    }
}
