use anyhow::Result;
use rusqlite::{OptionalExtension, params};

use super::{Store, TicketGuardActivity, insert_change_in, now};

const FINAL: &str = "('FILLED', 'CANCELED', 'REJECTED', 'EXPIRED', 'REPLACED')";

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct SchwabRow {
    pub id: i64,
    pub kind: String,
    pub account: String,
    pub account_key: String,
    pub what: String,
    pub body: String,
    pub order_id: Option<String>,
    pub status: String,
    pub http: Option<i64>,
    pub state: Option<String>,
    pub answer: Option<String>,
    pub created_at: String,
    pub answered_at: Option<String>,
    pub known: Vec<String>,
    pub released_at: Option<String>,
}

const COLS: &str = "id, kind, account, account_key, what, body, order_id, status, http, state, answer, created_at, answered_at, known, released_at";

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<SchwabRow> {
    Ok(SchwabRow {
        id: r.get(0)?,
        kind: r.get(1)?,
        account: r.get(2)?,
        account_key: r.get(3)?,
        what: r.get(4)?,
        body: r.get(5)?,
        order_id: r.get(6)?,
        status: r.get(7)?,
        http: r.get(8)?,
        state: r.get(9)?,
        answer: r.get(10)?,
        created_at: r.get(11)?,
        answered_at: r.get(12)?,
        known: r
            .get::<_, String>(13)?
            .split(',')
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect(),
        released_at: r.get(14)?,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct SchwabLimits {
    pub per_order_cents: i64,
    pub per_day: i64,
    pub far_pct: f64,
}

impl Default for SchwabLimits {
    fn default() -> Self {
        Self {
            per_order_cents: 50_000,
            per_day: 10,
            far_pct: 5.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Signed {
    pub by: String,
    pub at: String,
    pub sig: String,
    pub counter: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SchwabDraft {
    pub id: i64,
    pub symbol: String,
    pub option: bool,
    pub side: String,
    pub quantity: i64,
    pub order_type: String,
    pub limit_price: Option<String>,
    pub duration: String,
    pub note: String,
    pub made_by: String,
    pub created_at: String,
}

impl Store {
    pub fn schwab_places_between(&self, from: &str, to: &str) -> Result<Vec<SchwabRow>> {
        let c = self.conn();
        let mut st = c.prepare(&format!(
            "SELECT {COLS} FROM schwab_orders WHERE kind='place' AND status IN ('ok','unclear')
 AND COALESCE(answered_at,created_at) BETWEEN ?1 AND ?2 ORDER BY id"
        ))?;
        Ok(st
            .query_map([from, to], row)?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub(super) fn schwab_activity(
        &self,
        account: &str,
        since: &str,
    ) -> Result<TicketGuardActivity> {
        let c = self.conn();
        let mut st = c.prepare(
            "SELECT body, created_at FROM schwab_orders \
             WHERE kind = 'place' AND account_key = ?1 \
             AND status IN ('ok', 'unclear') AND created_at >= ?2 ORDER BY id",
        )?;
        let rows = st.query_map(params![account, since], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        let mut sent_buys = 0;
        for row in rows {
            let (body, _) = row?;
            let Ok(v) = serde_json::from_str::<serde_json::Value>(&body) else {
                continue;
            };
            let leg = &v["orderLegCollection"][0];
            if leg["instruction"] == "BUY" && leg["instrument"]["assetType"] == "EQUITY" {
                sent_buys += 1;
            }
        }
        Ok(TicketGuardActivity {
            sent_buys,
            last_loss_at: None,
            cooldown_unchecked: true,
            realized: None,
            closed_trades: None,
        })
    }

    /// A step's row, written before it is tried. A send or a cancel is
    /// `unclear` from this moment until its answer is written.
    pub fn schwab_step(
        &self,
        kind: &str,
        account: &str,
        account_key: &str,
        what: &str,
        body: &str,
        order_id: Option<&str>,
    ) -> Result<i64> {
        self.schwab_step_known(kind, account, account_key, what, body, order_id, &[], false)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn schwab_step_known(
        &self,
        kind: &str,
        account: &str,
        account_key: &str,
        what: &str,
        body: &str,
        order_id: Option<&str>,
        known: &[String],
        watcher: bool,
    ) -> Result<i64> {
        let c = self.conn();
        let status = if kind == "place" || kind == "cancel" {
            "unclear"
        } else {
            "trying"
        };
        c.execute(
            "INSERT INTO schwab_orders (kind, account, account_key, what, body, order_id, status, created_at, known, watcher) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                kind,
                account,
                account_key,
                what,
                body,
                order_id,
                status,
                now(),
                known.join(","),
                watcher
            ],
        )?;
        Ok(c.last_insert_rowid())
    }

    pub fn schwab_row(&self, id: i64) -> Result<Option<SchwabRow>> {
        Ok(self
            .conn()
            .query_row(
                &format!("SELECT {COLS} FROM schwab_orders WHERE id = ?1"),
                params![id],
                row,
            )
            .optional()?)
    }

    pub fn schwab_release(&self, id: i64) -> Result<bool> {
        Ok(self.conn().execute(
            "UPDATE schwab_orders SET released_at = ?2 WHERE id = ?1 AND kind = 'place' \
             AND status = 'unclear' AND order_id IS NULL AND released_at IS NULL",
            params![id, now()],
        )? == 1)
    }

    pub fn schwab_told(&self, id: i64) -> Result<()> {
        self.conn().execute(
            "UPDATE schwab_orders SET told_at = ?2 WHERE id = ?1",
            params![id, now()],
        )?;
        Ok(())
    }

    pub fn schwab_untold(&self) -> Result<Vec<SchwabRow>> {
        let c = self.conn();
        let mut st = c.prepare(&format!(
            "SELECT {COLS} FROM schwab_orders WHERE kind = 'place' AND answered_at IS NOT NULL \
             AND told_at IS NULL AND status IN ('ok', 'unclear') ORDER BY id"
        ))?;
        let rows = st.query_map([], row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn schwab_watched_since(&self, since: &str) -> Result<(i64, Option<String>)> {
        Ok(self.conn().query_row(
            "SELECT COUNT(*), MAX(created_at) FROM schwab_orders WHERE watcher = 1 AND created_at >= ?1",
            params![since],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    }

    pub fn schwab_taken_ids(&self, account_key: &str) -> Result<Vec<String>> {
        let c = self.conn();
        let mut st = c.prepare(
            "SELECT DISTINCT order_id FROM schwab_orders WHERE kind = 'place' AND account_key = ?1 AND order_id IS NOT NULL",
        )?;
        let rows = st.query_map(params![account_key], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn schwab_twin(
        &self,
        account_key: &str,
        body: &str,
        recent_since: &str,
        unclear_since: &str,
    ) -> Result<Option<SchwabRow>> {
        Ok(self
            .conn()
            .query_row(
                &format!(
                    "SELECT {COLS} FROM schwab_orders WHERE kind = 'place' AND account_key = ?1 AND body = ?2 AND \
                     released_at IS NULL AND \
                     ((status = 'unclear' AND order_id IS NULL AND created_at >= ?4) \
                      OR (status != 'not_sent' AND created_at >= ?3)) ORDER BY id DESC LIMIT 1"
                ),
                params![account_key, body, recent_since, unclear_since],
                row,
            )
            .optional()?)
    }

    pub fn schwab_unclear(&self, since: &str) -> Result<Vec<SchwabRow>> {
        let c = self.conn();
        let mut st = c.prepare(&format!(
            "SELECT {COLS} FROM schwab_orders WHERE kind IN ('place', 'cancel') AND status = 'unclear' \
             AND released_at IS NULL AND created_at >= ?1 ORDER BY id DESC LIMIT 20"
        ))?;
        let rows = st.query_map(params![since], row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn schwab_answer(
        &self,
        id: i64,
        status: &str,
        http: Option<u16>,
        order_id: Option<&str>,
        state: Option<&str>,
        answer: &str,
    ) -> Result<()> {
        self.conn().execute(
            "UPDATE schwab_orders SET status = ?2, http = ?3, order_id = COALESCE(?4, order_id), \
             state = COALESCE(?5, state), answer = ?6, answered_at = ?7 WHERE id = ?1",
            params![id, status, http, order_id, state, answer, now()],
        )?;
        Ok(())
    }

    pub fn schwab_sweep(&self) -> Result<Vec<SchwabRow>> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        let cut: Vec<SchwabRow> = {
            let mut st = tx.prepare(&format!(
                "SELECT {COLS} FROM schwab_orders WHERE kind IN ('place', 'cancel') \
                 AND status IN ('trying', 'unclear') AND answered_at IS NULL ORDER BY id"
            ))?;
            let rows = st.query_map([], row)?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let t = now();
        tx.execute(
            "UPDATE schwab_orders SET status = 'unclear', answered_at = ?1, \
             answer = 'the program stopped before Schwab''s answer was read: read back, never sent again' \
             WHERE kind IN ('place', 'cancel') AND status IN ('trying', 'unclear') AND answered_at IS NULL",
            params![t],
        )?;
        tx.execute(
            "UPDATE schwab_orders SET status = 'not_sent', answered_at = ?1, answer = 'the program stopped' \
             WHERE status = 'trying'",
            params![t],
        )?;
        tx.commit()?;
        Ok(cut)
    }

    pub fn schwab_sent_since(&self, since: &str) -> Result<i64> {
        Ok(self.conn().query_row(
            "SELECT COUNT(*) FROM schwab_orders WHERE kind = 'place' AND status != 'not_sent' AND created_at >= ?1",
            params![since],
            |r| r.get(0),
        )?)
    }

    pub fn schwab_sales_since(&self, since: &str) -> Result<i64> {
        Ok(self.conn().query_row(
            "SELECT COUNT(*) FROM schwab_orders WHERE kind = 'place' AND status != 'not_sent' AND created_at >= ?1 \
             AND (body LIKE '%\"instruction\":\"SELL\"%' OR body LIKE '%\"instruction\":\"SELL_TO_CLOSE\"%')",
            params![since],
            |r| r.get(0),
        )?)
    }

    pub fn schwab_to_watch(&self, since: &str, in_flight_after: &str) -> Result<Vec<SchwabRow>> {
        let c = self.conn();
        let mut st = c.prepare(&format!(
            "SELECT {COLS} FROM schwab_orders WHERE kind = 'place' AND created_at >= ?1 AND \
             (answered_at IS NOT NULL OR created_at < ?2) AND \
             ((order_id IS NOT NULL AND (state IS NULL OR state NOT IN {FINAL})) \
              OR (status = 'unclear' AND order_id IS NULL AND released_at IS NULL)) ORDER BY id"
        ))?;
        let rows = st.query_map(params![since, in_flight_after], row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn schwab_set_state(&self, id: i64, order_id: &str, state: &str) -> Result<Option<String>> {
        let c = self.conn();
        let before: Option<String> = c
            .query_row(
                "SELECT state FROM schwab_orders WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        c.execute(
            "UPDATE schwab_orders SET order_id = ?2, state = ?3 WHERE id = ?1",
            params![id, order_id, state],
        )?;
        Ok(before)
    }

    pub fn schwab_steps(&self, limit: i64) -> Result<Vec<SchwabRow>> {
        let c = self.conn();
        let mut st = c.prepare(&format!(
            "SELECT {COLS} FROM schwab_orders WHERE watcher = 0 ORDER BY id DESC LIMIT ?1"
        ))?;
        let rows = st.query_map(params![limit], row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn schwab_limits(&self) -> Result<(SchwabLimits, bool)> {
        let row = self
            .conn()
            .query_row(
                "SELECT per_order_cents, per_day, far_pct FROM schwab_limits WHERE id = 1",
                [],
                |r| {
                    Ok(SchwabLimits {
                        per_order_cents: r.get(0)?,
                        per_day: r.get(1)?,
                        far_pct: r.get(2)?,
                    })
                },
            )
            .optional()?;
        Ok(match row {
            Some(l) => (l, true),
            None => (SchwabLimits::default(), false),
        })
    }

    pub fn schwab_limits_row(&self) -> Result<Option<(SchwabLimits, Signed)>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT per_order_cents, per_day, far_pct, set_by, set_at, sig, counter FROM schwab_limits WHERE id = 1",
                [],
                |r| {
                    Ok((
                        SchwabLimits {
                            per_order_cents: r.get(0)?,
                            per_day: r.get(1)?,
                            far_pct: r.get(2)?,
                        },
                        Signed {
                            by: r.get(3)?,
                            at: r.get(4)?,
                            sig: r.get(5)?,
                            counter: r.get(6)?,
                        },
                    ))
                },
            )
            .optional()?)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn set_schwab_limits(
        &self,
        l: SchwabLimits,
        before: &str,
        after: &str,
        by: &str,
        at: &str,
        sig: &str,
        counter: i64,
    ) -> Result<()> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        tx.execute(
            "INSERT INTO schwab_limits (id, per_order_cents, per_day, far_pct, set_by, set_at, sig, counter) \
             VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7) ON CONFLICT (id) DO UPDATE SET \
             per_order_cents = ?1, per_day = ?2, far_pct = ?3, set_by = ?4, set_at = ?5, sig = ?6, counter = ?7",
            params![l.per_order_cents, l.per_day, l.far_pct, by, at, sig, counter],
        )?;
        insert_change_in(&tx, ("schwab_limits", before, after, by))?;
        tx.commit()?;
        Ok(())
    }

    pub fn schwab_trading(&self) -> Result<Option<(bool, Signed)>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT is_on, set_by, set_at, sig, counter FROM schwab_trading WHERE id = 1",
                [],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)? != 0,
                        Signed {
                            by: r.get(1)?,
                            at: r.get(2)?,
                            sig: r.get(3)?,
                            counter: r.get(4)?,
                        },
                    ))
                },
            )
            .optional()?)
    }

    pub fn set_schwab_trading(
        &self,
        on: bool,
        by: &str,
        at: &str,
        sig: &str,
        counter: i64,
    ) -> Result<()> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        let before: Option<i64> = tx
            .query_row("SELECT is_on FROM schwab_trading WHERE id = 1", [], |r| {
                r.get(0)
            })
            .optional()?;
        tx.execute(
            "INSERT INTO schwab_trading (id, is_on, set_by, set_at, sig, counter) VALUES (1, ?1, ?2, ?3, ?4, ?5) \
             ON CONFLICT (id) DO UPDATE SET is_on = ?1, set_by = ?2, set_at = ?3, sig = ?4, counter = ?5",
            params![on as i64, by, at, sig, counter],
        )?;
        let word = |b: bool| if b { "on" } else { "off" };
        insert_change_in(
            &tx,
            (
                "schwab_trading",
                &format!("Schwab trading {}", word(before == Some(1))),
                &format!("Schwab trading {}", word(on)),
                by,
            ),
        )?;
        tx.commit()?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn add_schwab_draft(
        &self,
        symbol: &str,
        option: bool,
        side: &str,
        quantity: i64,
        order_type: &str,
        limit_price: Option<&str>,
        duration: &str,
        note: &str,
        made_by: &str,
    ) -> Result<i64> {
        let c = self.conn();
        c.execute(
            "INSERT INTO schwab_drafts (symbol, option, side, quantity, order_type, limit_price, duration, note, made_by, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![symbol, option, side, quantity, order_type, limit_price, duration, note, made_by, now()],
        )?;
        Ok(c.last_insert_rowid())
    }

    pub fn schwab_drafts(&self) -> Result<Vec<SchwabDraft>> {
        let c = self.conn();
        let mut st = c.prepare(
            "SELECT id, symbol, option, side, quantity, order_type, limit_price, duration, note, made_by, created_at \
             FROM schwab_drafts WHERE dismissed_at IS NULL ORDER BY id DESC LIMIT 20",
        )?;
        let rows = st.query_map([], |r| {
            Ok(SchwabDraft {
                id: r.get(0)?,
                symbol: r.get(1)?,
                option: r.get(2)?,
                side: r.get(3)?,
                quantity: r.get(4)?,
                order_type: r.get(5)?,
                limit_price: r.get(6)?,
                duration: r.get(7)?,
                note: r.get(8)?,
                made_by: r.get(9)?,
                created_at: r.get(10)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn dismiss_schwab_draft(&self, id: i64) -> Result<bool> {
        Ok(self.conn().execute(
            "UPDATE schwab_drafts SET dismissed_at = ?2 WHERE id = ?1 AND dismissed_at IS NULL",
            params![id, now()],
        )? == 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MIGRATIONS;
    use rusqlite::Connection;

    fn everything(c: &Connection) -> Vec<String> {
        let mut out = vec![];
        let mut st = c
            .prepare("SELECT type, name, COALESCE(sql, '') FROM sqlite_master WHERE name NOT LIKE 'schwab_%' AND name NOT LIKE '%reconcile_%' AND name NOT LIKE 'book_adjustments%' AND name NOT LIKE '%signin_keys%' AND name NOT LIKE '%option_%' AND name NOT LIKE '%alpaca_%' AND name NOT LIKE '%webull_%' AND name NOT LIKE '%moomoo_%' AND name NOT LIKE 'layout%' AND name NOT LIKE '%scanner_%' AND name <> 'news_by_source_time' AND name <> 'chart_settings' AND name NOT LIKE '%ticket_guard%' AND name NOT LIKE '%kalshi_event_caps%' AND name NOT LIKE '%futures_caps%' AND name NOT IN ('replays', 'replay_notes', 'replays_by_symbol', 'replays_by_trade', 'replay_notes_by_replay', 'askj_memory', 'idx_askj_memory_kind_active', 'askj_eval_runs', 'idx_askj_eval_runs_role_model', 'askj_threads', 'askj_model_favorites', 'sqlite_autoindex_askj_model_favorites_1') ORDER BY name")
            .unwrap();
        let items: Vec<(String, String, String)> = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        for (kind, name, sql) in items {
            if crate::bots::SCHEMA_64.contains(&name.as_str())
                || crate::picks::SCHEMA_66.contains(&name.as_str())
            {
                continue;
            }
            out.push(sql);
            if kind == "table" && name != "schema_migrations" {
                let mut q = c
                    .prepare(&format!("SELECT * FROM {name} ORDER BY rowid"))
                    .unwrap();
                let n = q.column_count();
                let rows: Vec<String> = q
                    .query_map([], |r| {
                        Ok((0..n)
                            .map(|i| format!("{:?}", r.get_ref(i).unwrap()))
                            .collect::<Vec<_>>()
                            .join("|"))
                    })
                    .unwrap()
                    .collect::<rusqlite::Result<_>>()
                    .unwrap();
                out.push(format!("{name}: {rows:?}"));
            }
        }
        out
    }

    #[test]
    fn migration_23_adds_its_tables_and_leaves_every_saved_row_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("station.db");
        let before = {
            let c = Connection::open(&path).unwrap();
            c.execute_batch(
                "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL);",
            )
            .unwrap();
            for (v, sql) in MIGRATIONS.iter().filter(|(v, _)| *v < 23) {
                c.execute_batch(sql).unwrap();
                c.execute(
                    "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, 'then')",
                    [v],
                )
                .unwrap();
            }
            c.execute_batch(
                "INSERT OR REPLACE INTO books (strategy, mode, money, cash, created_at) VALUES ('bot1', 'paper', 5000, 65.5, 't');
                 INSERT INTO positions (strategy, mode, symbol, shares, avg_price, updated_at) VALUES ('bot1', 'paper', 'GLDM', 69, 71.5, 't');
                 INSERT INTO changes (what, before, after, by, created_at) VALUES ('x', 'a', 'b', 'screen', 't');",
            )
            .unwrap();
            everything(&c)
        };
        let s = Store::open(&path).unwrap();
        assert_eq!(s.schema_version().unwrap(), MIGRATIONS.last().unwrap().0);
        s.conn().execute_batch(crate::UNDO_37).unwrap();
        assert_eq!(everything(&s.conn()), before);
        let c = s.conn();
        let mut st = c
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name LIKE 'schwab_%' ORDER BY name")
            .unwrap();
        let new: Vec<String> = st
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(
            new,
            [
                "schwab_drafts",
                "schwab_limits",
                "schwab_orders",
                "schwab_trading"
            ]
        );
    }

    #[test]
    fn migration_24_only_adds_columns_and_marks_the_sends_already_answered_as_told() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("station.db");
        {
            let c = Connection::open(&path).unwrap();
            c.execute_batch(
                "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL);",
            )
            .unwrap();
            for (v, sql) in MIGRATIONS.iter().filter(|(v, _)| *v < 24) {
                c.execute_batch(sql).unwrap();
                c.execute(
                    "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, 'then')",
                    [v],
                )
                .unwrap();
            }
            c.execute_batch(
                "INSERT INTO schwab_orders (kind, account, account_key, what, status, created_at, answered_at) \
                 VALUES ('place', '…222', 'a1', 'BUY 1 SPY', 'ok', '2026-12-01T15:00:00Z', '2026-12-01T15:00:01Z'); \
                 INSERT INTO schwab_trading (id, is_on, set_by, set_at, sig) VALUES (1, 1, 'screen', 't', 's');",
            )
            .unwrap();
        }
        let s = Store::open(&path).unwrap();
        assert_eq!(s.schema_version().unwrap(), MIGRATIONS.last().unwrap().0);
        let (told, watcher): (Option<String>, i64) = s
            .conn()
            .query_row(
                "SELECT told_at, watcher FROM schwab_orders WHERE id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(told.as_deref(), Some("2026-12-01T15:00:01Z"));
        assert_eq!(watcher, 0);
        assert_eq!(
            s.schwab_trading().unwrap().map(|t| t.0),
            Some(true),
            "the row is kept as it was"
        );
    }

    #[test]
    fn steps_limits_and_drafts_round_trip() {
        let s = Store::open_in_memory().unwrap();
        assert_eq!(s.schema_version().unwrap(), MIGRATIONS.last().unwrap().0);
        let p = s
            .schwab_step("place", "…222", "a1", "BUY 1 SPY", "{}", None)
            .unwrap();
        let q = s
            .schwab_step("cancel", "…222", "a1", "cancel", "", Some("5"))
            .unwrap();
        let r = s
            .schwab_step("preview", "…222", "a1", "BUY 1 SPY", "{}", None)
            .unwrap();
        assert_eq!(s.schwab_sweep().unwrap().len(), 2);
        let rows = s.schwab_steps(10).unwrap();
        let by = |id| rows.iter().find(|x| x.id == id).unwrap().status.clone();
        assert_eq!(
            (by(p), by(q), by(r)),
            ("unclear".into(), "unclear".into(), "not_sent".into())
        );
        assert_eq!(s.schwab_sent_since("2000-01-01").unwrap(), 1);
        let all = "9999-01-01";
        assert_eq!(s.schwab_to_watch("2000-01-01", all).unwrap().len(), 1);
        assert_eq!(s.schwab_set_state(p, "77", "WORKING").unwrap(), None);
        assert_eq!(s.schwab_to_watch("2000-01-01", all).unwrap().len(), 1);
        assert_eq!(
            s.schwab_set_state(p, "77", "FILLED").unwrap().as_deref(),
            Some("WORKING")
        );
        assert!(s.schwab_to_watch("2000-01-01", all).unwrap().is_empty());
        let n = s
            .schwab_step("place", "…222", "a1", "x", "{}", None)
            .unwrap();
        s.schwab_answer(n, "ok", Some(201), Some("88"), None, "took")
            .unwrap();
        assert_eq!(
            s.schwab_to_watch("2000-01-01", all).unwrap()[0]
                .order_id
                .as_deref(),
            Some("88")
        );
        assert_eq!(s.schwab_limits().unwrap(), (SchwabLimits::default(), false));
        let l = SchwabLimits {
            per_order_cents: 100_000,
            per_day: 3,
            far_pct: 2.0,
        };
        s.set_schwab_limits(l, "a", "b", "screen", "t", "sig", 4)
            .unwrap();
        assert_eq!(s.schwab_limits().unwrap(), (l, true));
        assert_eq!(
            s.schwab_limits_row().unwrap(),
            Some((
                l,
                Signed {
                    by: "screen".into(),
                    at: "t".into(),
                    sig: "sig".into(),
                    counter: Some(4)
                }
            ))
        );
        for over in [
            SchwabLimits {
                per_order_cents: 500_001,
                ..l
            },
            SchwabLimits { per_day: 51, ..l },
        ] {
            assert!(
                s.set_schwab_limits(over, "a", "b", "x", "t", "s", 5)
                    .is_err()
            );
        }
        assert_eq!(s.schwab_limits().unwrap(), (l, true));
        let d = s
            .add_schwab_draft(
                "SPY",
                false,
                "BUY",
                1,
                "LIMIT",
                Some("400"),
                "DAY",
                "why",
                "ASKJ",
            )
            .unwrap();
        assert_eq!(s.schwab_drafts().unwrap()[0].id, d);
        assert!(s.dismiss_schwab_draft(d).unwrap());
        assert!(s.schwab_drafts().unwrap().is_empty());
    }

    #[test]
    fn a_send_is_unclear_from_before_it_is_tried_until_its_answer_is_written() {
        let s = Store::open_in_memory().unwrap();
        let old = "2000-01-01";
        let p = s
            .schwab_step("place", "…222", "a1", "BUY 1 SPY", "{B}", None)
            .unwrap();
        let row = |id| {
            s.schwab_steps(20)
                .unwrap()
                .into_iter()
                .find(|x| x.id == id)
                .unwrap()
        };
        assert_eq!(row(p).status, "unclear");
        assert!(row(p).answered_at.is_none());
        assert!(s.schwab_to_watch(old, old).unwrap().is_empty());
        assert_eq!(s.schwab_twin("a1", "{B}", old, old).unwrap().unwrap().id, p);
        assert!(s.schwab_twin("a2", "{B}", old, old).unwrap().is_none());
        assert!(s.schwab_twin("a1", "{C}", old, old).unwrap().is_none());
        let later = "9999-01-01";
        assert_eq!(
            s.schwab_twin("a1", "{B}", later, old).unwrap().unwrap().id,
            p
        );
        let cut = s.schwab_sweep().unwrap();
        assert_eq!(cut.iter().map(|r| r.id).collect::<Vec<_>>(), [p]);
        assert!(s.schwab_sweep().unwrap().is_empty(), "said once");
        assert_eq!(row(p).status, "unclear");
        assert_eq!(s.schwab_unclear(old).unwrap()[0].id, p);
        assert_eq!(s.schwab_to_watch(old, old).unwrap()[0].id, p);
        s.schwab_set_state(p, "77", "WORKING").unwrap();
        assert!(s.schwab_twin("a1", "{B}", later, old).unwrap().is_none());
        assert!(s.schwab_twin("a1", "{B}", old, old).unwrap().is_some());
        let n = s
            .schwab_step("place", "…222", "a1", "BUY 1 SPY", "{N}", None)
            .unwrap();
        s.schwab_answer(n, "not_sent", None, None, None, "no connection")
            .unwrap();
        assert!(s.schwab_twin("a1", "{N}", old, old).unwrap().is_none());
    }
}
