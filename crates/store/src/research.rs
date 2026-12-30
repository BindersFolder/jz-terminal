use anyhow::Result;
use rusqlite::{OptionalExtension, params};

use super::{Store, now};

type Row = serde_json::Map<String, serde_json::Value>;

#[derive(Debug, Clone, Default)]
pub struct NewTry {
    pub kind: String,
    pub words: String,
    pub family: String,
    pub ticker: String,
    pub settings: String,
    pub filled: String,
    pub version_id: String,
    pub parent_id: Option<i64>,
    pub state: String,
    pub stopped_at: String,
    pub cost_usd: f64,
}

#[derive(Debug, Clone, Default)]
pub struct Finished {
    pub state: String,
    pub stage: Option<i64>,
    pub stopped_at: String,
    pub result: String,
    pub trades: String,
    pub report: String,
    pub sources: String,
}

fn or<'a>(s: &'a str, empty: &'a str) -> &'a str {
    if s.is_empty() { empty } else { s }
}

const LIST_COLS: &str = "id, kind, words, family, ticker, version_id, parent_id, state, step, stage, stopped_at, cost_usd, idea_id, created_at, queued_at, started_at, finished_at";

impl Store {
    pub fn research_add(&self, t: &NewTry) -> Result<i64> {
        let c = self.conn();
        c.execute(
            "INSERT INTO research_tries (kind, words, family, ticker, settings, filled, version_id, parent_id, state, stopped_at, cost_usd, created_at, queued_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                t.kind,
                t.words,
                t.family,
                t.ticker,
                or(&t.settings, "{}"),
                or(&t.filled, "{}"),
                t.version_id,
                t.parent_id,
                t.state,
                t.stopped_at,
                t.cost_usd,
                now(),
                (t.state == "queued").then(now)
            ],
        )?;
        Ok(c.last_insert_rowid())
    }

    pub fn research_set_rule(
        &self,
        id: i64,
        ticker: &str,
        settings: &str,
        filled: &str,
        version_id: &str,
    ) -> Result<bool> {
        Ok(self.conn().execute(
            "UPDATE research_tries SET ticker = ?2, settings = ?3, filled = ?4, version_id = ?5 WHERE id = ?1 AND state = 'draft'",
            params![id, ticker, settings, filled, version_id],
        )? == 1)
    }

    pub fn research_move(&self, id: i64, from: &[&str], to: &str) -> Result<bool> {
        let c = self.conn();
        let state: Option<String> = c
            .query_row(
                "SELECT state FROM research_tries WHERE id = ?1",
                [id],
                |r| r.get(0),
            )
            .optional()?;
        if !state.as_ref().is_some_and(|s| from.contains(&s.as_str())) {
            return Ok(false);
        }
        let queued = if to == "queued" { Some(now()) } else { None };
        Ok(c.execute(
            "UPDATE research_tries SET state = ?2, queued_at = COALESCE(?3, queued_at) WHERE id = ?1 AND state = ?4",
            params![id, to, queued, state],
        )? == 1)
    }

    pub fn research_next(&self) -> Result<Option<(i64, String)>> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        let next: Option<(i64, String)> = tx
            .query_row(
                "SELECT id, kind FROM research_tries WHERE state = 'queued' ORDER BY queued_at, id LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if let Some((id, _)) = &next {
            tx.execute(
                "UPDATE research_tries SET state = 'running', step = '', started_at = ?2 WHERE id = ?1",
                params![id, now()],
            )?;
        }
        tx.commit()?;
        Ok(next)
    }

    pub fn research_step(&self, id: i64, step: &str) -> Result<()> {
        self.conn().execute(
            "UPDATE research_tries SET step = ?2 WHERE id = ?1 AND state = 'running'",
            params![id, step],
        )?;
        Ok(())
    }

    pub fn research_finish(&self, id: i64, f: &Finished) -> Result<bool> {
        Ok(self.conn().execute(
            "UPDATE research_tries SET state = ?2, stage = ?3, stopped_at = ?4, result = ?5, trades = ?6, report = ?7, sources = ?8, step = '', finished_at = ?9 WHERE id = ?1 AND state = 'running'",
            params![
                id,
                f.state,
                f.stage,
                f.stopped_at,
                or(&f.result, "{}"),
                or(&f.trades, "[]"),
                f.report,
                or(&f.sources, "[]"),
                now()
            ],
        )? == 1)
    }

    pub fn research_note(&self, id: i64, line: &str) -> Result<bool> {
        Ok(self.conn().execute(
            "UPDATE research_tries SET stopped_at = ?2 WHERE id = ?1 AND state = 'done'",
            params![id, line],
        )? == 1)
    }

    pub fn research_add_cost(&self, id: i64, usd: f64) -> Result<()> {
        self.conn().execute(
            "UPDATE research_tries SET cost_usd = cost_usd + ?2 WHERE id = ?1",
            params![id, usd],
        )?;
        Ok(())
    }

    pub fn research_abandon_running(&self) -> Result<usize> {
        Ok(self.conn().execute(
            "UPDATE research_tries SET state = 'not_finished', stopped_at = 'not finished: the service restarted; run it again', step = '', finished_at = ?1 WHERE state = 'running'",
            [now()],
        )?)
    }

    pub fn research_tries(&self) -> Result<Vec<Row>> {
        self.query_json(
            &format!("SELECT {LIST_COLS} FROM research_tries ORDER BY id DESC"),
            &[],
        )
    }

    pub fn research_try(&self, id: i64) -> Result<Option<Row>> {
        Ok(self
            .query_json("SELECT * FROM research_tries WHERE id = ?1", &[&id])?
            .into_iter()
            .next())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn research_send_idea(
        &self,
        id: i64,
        source: &str,
        kind: &str,
        symbol: &str,
        title: &str,
        why: &str,
        evidence: &str,
    ) -> Result<Option<i64>> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        let sent: Option<Option<i64>> = tx
            .query_row(
                "SELECT idea_id FROM research_tries WHERE id = ?1",
                [id],
                |r| r.get(0),
            )
            .optional()?;
        if !matches!(sent, Some(None)) {
            return Ok(None);
        }
        tx.execute(
            "INSERT INTO ideas (source, kind, symbol, title, why, evidence, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![source, kind, symbol, title, why, evidence, now()],
        )?;
        let idea = tx.last_insert_rowid();
        tx.execute(
            "UPDATE research_tries SET idea_id = ?2 WHERE id = ?1",
            params![id, idea],
        )?;
        tx.commit()?;
        Ok(Some(idea))
    }

    pub fn research_gate_logged(&self, version_id: &str) -> Result<Option<String>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT result FROM research_gate_log WHERE version_id = ?1",
                [version_id],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn research_gate_claim(&self, version_id: &str, try_id: i64) -> Result<()> {
        self.conn().execute(
            "INSERT INTO research_gate_log (version_id, try_id, result, created_at) VALUES (?1, ?2, '', ?3)",
            params![version_id, try_id, now()],
        )?;
        Ok(())
    }

    pub fn research_gate_keep(&self, version_id: &str, result: &str) -> Result<bool> {
        Ok(self.conn().execute(
            "UPDATE research_gate_log SET result = ?2 WHERE version_id = ?1 AND result = ''",
            params![version_id, result],
        )? == 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MIGRATIONS;
    use rusqlite::Connection;

    fn dump(c: &Connection, tables: &[String]) -> Vec<(String, Vec<String>)> {
        tables
            .iter()
            .map(|t| {
                let mut st = c
                    .prepare(&format!("SELECT * FROM {t} ORDER BY rowid"))
                    .unwrap();
                let n = st.column_count();
                let rows = st
                    .query_map([], |r| {
                        let mut out = vec![];
                        for i in 0..n {
                            out.push(format!("{:?}", r.get_ref(i)?));
                        }
                        Ok(out.join("|"))
                    })
                    .unwrap()
                    .collect::<rusqlite::Result<Vec<String>>>()
                    .unwrap();
                (t.clone(), rows)
            })
            .collect()
    }

    fn schema(c: &Connection) -> Vec<(String, String)> {
        let mut st = c
            .prepare("SELECT name, COALESCE(sql, '') FROM sqlite_master ORDER BY name")
            .unwrap();
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap()
    }

    #[test]
    fn migration_22_adds_two_tables_and_leaves_every_saved_row_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("station.db");
        let before_22 = MIGRATIONS.iter().filter(|(v, _)| *v < 22);
        {
            let c = Connection::open(&path).unwrap();
            c.execute_batch(
                "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL);",
            )
            .unwrap();
            for (v, sql) in before_22 {
                c.execute_batch(sql).unwrap();
                c.execute(
                    "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, 'then')",
                    [v],
                )
                .unwrap();
            }
            c.execute_batch(
                "INSERT OR REPLACE INTO books (strategy, mode, money, cash, created_at) VALUES ('bot1', 'paper', 5000, 65.5, 't');
                 INSERT OR REPLACE INTO books (strategy, mode, money, cash, created_at) VALUES ('bot1_ai', 'paper', 5000, 65.5, 't');
                 INSERT INTO positions (strategy, mode, symbol, shares, avg_price, updated_at) VALUES ('bot1', 'paper', 'GLDM', 69, 71.5, 't');
                 INSERT INTO positions (strategy, mode, symbol, shares, avg_price, updated_at) VALUES ('bot1_ai', 'paper', 'GLDM', 69, 71.5, 't');
                 INSERT INTO fills (strategy, mode, version, order_ref, exec_id, symbol, side, shares, price, commission, filled_at) VALUES ('bot1', 'paper', 'v', 'r1', 'e1', 'GLDM', 'BUY', 69, 71.5, 1, 't');
                 INSERT INTO fills (strategy, mode, version, order_ref, exec_id, symbol, side, shares, price, commission, filled_at) VALUES ('bot1_ai', 'paper', 'v', 'r2', 'e2', 'GLDM', 'BUY', 69, 71.5, 1, 't');
                 INSERT INTO targets (strategy, mode, signal_day, session_day, version, signals, created_at) VALUES ('bot1', 'paper', '2026-11-27', '2026-11-30', 'v', '{\"GLDM\":1}', 't');
                 INSERT INTO host_state (strategy, mode, key, value, updated_at) VALUES ('host', 'paper', 'pre_open', '2026-11-30', 't');
                 INSERT INTO host_state (strategy, mode, key, value, updated_at) VALUES ('host', 'paper', 'morning_check', '2026-11-30', 't');",
            )
            .unwrap();
        }
        let (tables, schema_before, rows_before) = {
            let c = Connection::open(&path).unwrap();
            let mut st = c
                .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
                .unwrap();
            let tables: Vec<String> = st
                .query_map([], |r| r.get(0))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap();
            let rows = dump(&c, &tables);
            (tables, schema(&c), rows)
        };
        assert!(
            rows_before
                .iter()
                .any(|(t, r)| t == "positions" && r.len() == 2)
        );
        let s = Store::open(&path).unwrap();
        assert!(s.schema_version().unwrap() >= 22);
        let c = s.conn();
        c.execute_batch(crate::UNDO_37).unwrap();
        let after: Vec<(String, String)> = schema(&c)
            .into_iter()
            .filter(|(n, _)| {
                !n.contains("research_")
                    && !n.contains("schwab_")
                    && !n.contains("reconcile_")
                    && !n.contains("book_adjustments")
                    && !n.contains("signin_keys")
                    && !n.contains("option_")
                    && !n.contains("alpaca_")
                    && !n.contains("layout")
                    && !n.contains("scanner_")
                    && n != "news_by_source_time"
                    && n != "chart_settings"
                    && !n.contains("ticket_guard")
                    && !n.contains("kalshi_event_caps")
                    && !n.contains("futures_caps")
                    && !n.contains("webull_")
                    && !crate::replays::SCHEMA_57.contains(&n.as_str())
                    && !crate::askj_memory::SCHEMA_58.contains(&n.as_str())
                    && !crate::askj_evals::SCHEMA_59.contains(&n.as_str())
                    && !crate::bots::SCHEMA_64.contains(&n.as_str())
                    && !crate::picks::SCHEMA_66.contains(&n.as_str())
                    && !n.contains("moomoo_")
            })
            .collect();
        assert_eq!(after, schema_before);
        let names: Vec<String> = tables
            .iter()
            .filter(|t| *t != "schema_migrations")
            .cloned()
            .collect();
        let before: Vec<_> = rows_before
            .into_iter()
            .filter(|(t, _)| t != "schema_migrations")
            .collect();
        assert_eq!(dump(&c, &names), before);
        let new: Vec<String> = schema(&c)
            .into_iter()
            .filter(|(n, _)| n.contains("research_"))
            .map(|(n, _)| n)
            .collect();
        assert_eq!(
            new,
            [
                "research_gate_log",
                "research_tries",
                "research_tries_by_state",
                "sqlite_autoindex_research_gate_log_1"
            ]
        );
    }

    #[test]
    fn a_try_moves_through_its_states_and_is_never_deleted() {
        let s = Store::open_in_memory().unwrap();
        let id = s
            .research_add(&NewTry {
                kind: "idea".into(),
                words: "buy XLK dips".into(),
                state: "draft".into(),
                ..Default::default()
            })
            .unwrap();
        assert!(s.research_set_rule(id, "XLK", "{}", "{}", "v").unwrap());
        assert!(!s.research_move(id, &["queued"], "running").unwrap());
        assert!(s.research_move(id, &["draft"], "queued").unwrap());
        assert!(!s.research_set_rule(id, "SPY", "{}", "{}", "v").unwrap());
        let second = s
            .research_add(&NewTry {
                kind: "question".into(),
                words: "why".into(),
                state: "queued".into(),
                ..Default::default()
            })
            .unwrap();
        s.research_move(second, &["queued"], "queued").unwrap();
        assert_eq!(s.research_next().unwrap(), Some((id, "idea".into())));
        assert_eq!(s.research_abandon_running().unwrap(), 1);
        let row = s.research_try(id).unwrap().unwrap();
        assert_eq!(row["state"], "not_finished");
        assert!(row["stopped_at"].as_str().unwrap().contains("run it again"));
        assert_eq!(
            s.research_next().unwrap(),
            Some((second, "question".into()))
        );
        assert!(
            s.research_finish(
                second,
                &Finished {
                    state: "done".into(),
                    report: "text".into(),
                    ..Default::default()
                }
            )
            .unwrap()
        );
        assert_eq!(s.research_next().unwrap(), None);
        assert_eq!(s.research_tries().unwrap().len(), 2);
        let idea = s
            .research_send_idea(second, "bot", "report", "", "why", "text", "{}")
            .unwrap();
        assert!(idea.is_some());
        assert_eq!(
            s.research_send_idea(second, "bot", "report", "", "why", "text", "{}")
                .unwrap(),
            None
        );
        s.research_gate_claim("abc", id).unwrap();
        assert_eq!(s.research_gate_logged("abc").unwrap().as_deref(), Some(""));
        assert!(
            s.research_gate_claim("abc", second).is_err(),
            "claimed once"
        );
        assert!(s.research_gate_keep("abc", "{\"a\":1}").unwrap());
        assert!(!s.research_gate_keep("abc", "{\"a\":2}").unwrap());
        assert_eq!(
            s.research_gate_logged("abc").unwrap().as_deref(),
            Some("{\"a\":1}")
        );
    }
}
