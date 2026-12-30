use super::{Store, now};
use anyhow::{Result, ensure};
use rusqlite::{OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};

pub const REPLAY_CAP: usize = 500;
pub const REPLAY_NOTES_CAP: usize = 500;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct NewReplay {
    pub symbol: String,
    pub title: String,
    pub capture_mode: String,
    pub bar_size: String,
    pub source: String,
    pub started_at: String,
    pub ended_at: String,
    pub grade: String,
    pub tags_json: String,
    pub trade_id: Option<i64>,
    pub bars_json: String,
    pub ticks_json: String,
    pub executions_json: String,
    pub drawings_json: String,
    pub news_json: String,
    pub bar_count: usize,
    pub tick_count: usize,
    pub execution_count: usize,
    pub brokers_json: String,
    pub warnings_json: String,
    pub executions_truncated: bool,
    pub stream_safe: bool,
    pub created_by: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ReplayRow {
    pub id: i64,
    pub symbol: String,
    pub title: String,
    pub capture_mode: String,
    pub bar_size: String,
    pub source: String,
    pub started_at: String,
    pub ended_at: String,
    pub grade: String,
    pub tags_json: String,
    pub trade_id: Option<i64>,
    pub bars_json: String,
    pub ticks_json: String,
    pub executions_json: String,
    pub drawings_json: String,
    pub news_json: String,
    pub bar_count: usize,
    pub tick_count: usize,
    pub execution_count: usize,
    pub brokers_json: String,
    pub warnings_json: String,
    pub executions_truncated: bool,
    pub stream_safe: bool,
    pub created_by: String,
    pub created_at: String,
    pub updated_at: String,
}

fn replay(r: &Row<'_>) -> rusqlite::Result<ReplayRow> {
    Ok(ReplayRow {
        id: r.get("id")?,
        symbol: r.get("symbol")?,
        title: r.get("title")?,
        capture_mode: r.get("capture_mode")?,
        bar_size: r.get("bar_size")?,
        source: r.get("source")?,
        started_at: r.get("started_at")?,
        ended_at: r.get("ended_at")?,
        grade: r.get("grade")?,
        tags_json: r.get("tags_json")?,
        trade_id: r.get("trade_id")?,
        bars_json: r.get("bars_json")?,
        ticks_json: r.get("ticks_json")?,
        executions_json: r.get("executions_json")?,
        drawings_json: r.get("drawings_json")?,
        news_json: r.get("news_json")?,
        bar_count: r.get("bar_count")?,
        tick_count: r.get("tick_count")?,
        execution_count: r.get("execution_count")?,
        brokers_json: r.get("brokers_json")?,
        warnings_json: r.get("warnings_json")?,
        executions_truncated: r.get("executions_truncated")?,
        stream_safe: r.get("stream_safe")?,
        created_by: r.get("created_by")?,
        created_at: r.get("created_at")?,
        updated_at: r.get("updated_at")?,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ReplaySummary {
    pub id: i64,
    pub symbol: String,
    pub title: String,
    pub capture_mode: String,
    pub bar_size: String,
    pub source: String,
    pub started_at: String,
    pub ended_at: String,
    pub grade: String,
    pub tags_json: String,
    pub trade_id: Option<i64>,
    pub bar_count: usize,
    pub tick_count: usize,
    pub execution_count: usize,
    pub note_count: usize,
    pub brokers_json: String,
    pub warnings_json: String,
    pub executions_truncated: bool,
    pub stream_safe: bool,
    pub created_by: String,
    pub created_at: String,
    pub updated_at: String,
}

fn summary(r: &Row<'_>) -> rusqlite::Result<ReplaySummary> {
    Ok(ReplaySummary {
        id: r.get("id")?,
        symbol: r.get("symbol")?,
        title: r.get("title")?,
        capture_mode: r.get("capture_mode")?,
        bar_size: r.get("bar_size")?,
        source: r.get("source")?,
        started_at: r.get("started_at")?,
        ended_at: r.get("ended_at")?,
        grade: r.get("grade")?,
        tags_json: r.get("tags_json")?,
        trade_id: r.get("trade_id")?,
        bar_count: r.get("bar_count")?,
        tick_count: r.get("tick_count")?,
        execution_count: r.get("execution_count")?,
        note_count: r.get("note_count")?,
        brokers_json: r.get("brokers_json")?,
        warnings_json: r.get("warnings_json")?,
        executions_truncated: r.get("executions_truncated")?,
        stream_safe: r.get("stream_safe")?,
        created_by: r.get("created_by")?,
        created_at: r.get("created_at")?,
        updated_at: r.get("updated_at")?,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ReplayMetaPatch {
    pub title: Option<String>,
    pub grade: Option<String>,
    pub tags_json: Option<String>,
    pub stream_safe: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct NewReplayNote {
    pub replay_id: i64,
    pub at_ms: i64,
    pub bar_time: String,
    pub price: Option<f64>,
    pub kind: String,
    pub tag: String,
    pub text: String,
    pub author: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ReplayNoteRow {
    pub id: i64,
    pub replay_id: i64,
    pub at_ms: i64,
    pub bar_time: String,
    pub price: Option<f64>,
    pub kind: String,
    pub tag: String,
    pub text: String,
    pub author: String,
    pub created_at: String,
    pub updated_at: String,
}

fn note(r: &Row<'_>) -> rusqlite::Result<ReplayNoteRow> {
    Ok(ReplayNoteRow {
        id: r.get("id")?,
        replay_id: r.get("replay_id")?,
        at_ms: r.get("at_ms")?,
        bar_time: r.get("bar_time")?,
        price: r.get("price")?,
        kind: r.get("kind")?,
        tag: r.get("tag")?,
        text: r.get("text")?,
        author: r.get("author")?,
        created_at: r.get("created_at")?,
        updated_at: r.get("updated_at")?,
    })
}

impl Store {
    pub fn replays_list(
        &self,
        symbol: Option<&str>,
        grade: Option<&str>,
        tag: Option<&str>,
        limit: usize,
    ) -> Result<Vec<ReplaySummary>> {
        let c = self.conn();
        let mut st = c.prepare(
            "SELECT id, symbol, title, capture_mode, bar_size, source, started_at, ended_at,
                    grade, tags_json, trade_id, bar_count, tick_count, execution_count, brokers_json,
                    warnings_json, executions_truncated, stream_safe, created_by, created_at, updated_at,
                    (SELECT count(*) FROM replay_notes n WHERE n.replay_id = r.id AND n.deleted_at IS NULL) AS note_count
             FROM replays r WHERE deleted_at IS NULL
               AND (?1 IS NULL OR symbol = ?1 COLLATE NOCASE)
               AND (?2 IS NULL OR grade = ?2)
               AND (?3 IS NULL OR EXISTS (SELECT 1 FROM json_each(tags_json) WHERE value = ?3 COLLATE NOCASE))
             ORDER BY started_at DESC, id DESC LIMIT ?4",
        )?;
        Ok(st
            .query_map(params![symbol, grade, tag, limit.min(REPLAY_CAP)], summary)?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn replay_get(&self, id: i64) -> Result<Option<(ReplayRow, Vec<ReplayNoteRow>)>> {
        let c = self.conn();
        let Some(r) = c
            .query_row(
                "SELECT * FROM replays WHERE id=?1 AND deleted_at IS NULL",
                [id],
                replay,
            )
            .optional()?
        else {
            return Ok(None);
        };
        let mut st = c.prepare("SELECT * FROM replay_notes WHERE replay_id=?1 AND deleted_at IS NULL ORDER BY at_ms,id")?;
        let notes = st.query_map([id], note)?.collect::<rusqlite::Result<_>>()?;
        Ok(Some((r, notes)))
    }

    pub fn replay_add(&self, r: &NewReplay, cap: usize) -> Result<ReplayRow> {
        let mut c = self.conn();
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let count: usize = tx.query_row(
            "SELECT count(*) FROM replays WHERE deleted_at IS NULL",
            [],
            |row| row.get(0),
        )?;
        ensure!(count < cap.min(REPLAY_CAP), "Replay limit reached");
        let saved = tx.query_row(
            "INSERT INTO replays (symbol, title, capture_mode, bar_size, source, started_at, ended_at, grade,
                     tags_json, trade_id, bars_json, ticks_json, executions_json, drawings_json, news_json,
                     bar_count, tick_count, execution_count, brokers_json, warnings_json, executions_truncated,
                     stream_safe, created_by, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?24)
             RETURNING *",
            params![
                r.symbol, r.title, r.capture_mode, r.bar_size, r.source, r.started_at, r.ended_at, r.grade,
                r.tags_json, r.trade_id, r.bars_json, r.ticks_json, r.executions_json, r.drawings_json,
                r.news_json, r.bar_count, r.tick_count, r.execution_count, r.brokers_json, r.warnings_json,
                r.executions_truncated, r.stream_safe, r.created_by, now(),
            ],
            replay,
        )?;
        tx.commit()?;
        Ok(saved)
    }

    pub fn replay_note_add(&self, r: &NewReplayNote, cap: usize) -> Result<ReplayNoteRow> {
        let mut c = self.conn();
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        ensure!(
            tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM replays WHERE id=?1 AND deleted_at IS NULL)",
                [r.replay_id],
                |row| row.get::<_, bool>(0)
            )?,
            "Replay missing"
        );
        let count: usize = tx.query_row(
            "SELECT count(*) FROM replay_notes WHERE deleted_at IS NULL AND replay_id=?1",
            [r.replay_id],
            |row| row.get(0),
        )?;
        ensure!(count < cap.min(REPLAY_NOTES_CAP), "Replay limit reached");
        let saved = tx.query_row(
            "INSERT INTO replay_notes (replay_id, at_ms, bar_time, price, kind, tag, text, author, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9) RETURNING *",
            params![r.replay_id, r.at_ms, r.bar_time, r.price, r.kind, r.tag, r.text, r.author, now()],
            note,
        )?;
        tx.commit()?;
        Ok(saved)
    }

    pub fn replay_update_meta(&self, id: i64, p: &ReplayMetaPatch) -> Result<Option<ReplayRow>> {
        Ok(self
            .conn()
            .query_row(
                "UPDATE replays SET title=coalesce(?2,title),grade=coalesce(?3,grade),
                 tags_json=coalesce(?4,tags_json),stream_safe=coalesce(?5,stream_safe),updated_at=?6
                 WHERE id=?1 AND deleted_at IS NULL RETURNING *",
                params![id, p.title, p.grade, p.tags_json, p.stream_safe, now()],
                replay,
            )
            .optional()?)
    }

    pub fn replay_delete(&self, id: i64) -> Result<bool> {
        Ok(self.conn().execute(
            "UPDATE replays SET deleted_at=?2 WHERE id=?1 AND deleted_at IS NULL",
            params![id, now()],
        )? == 1)
    }

    pub fn replay_note_get(&self, replay_id: i64, note_id: i64) -> Result<Option<ReplayNoteRow>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT * FROM replay_notes WHERE replay_id = ?1 AND id = ?2 AND deleted_at IS NULL
                   AND EXISTS (SELECT 1 FROM replays WHERE id = ?1 AND deleted_at IS NULL)",
                params![replay_id, note_id],
                note,
            )
            .optional()?)
    }

    pub fn replay_note_edit(
        &self,
        replay_id: i64,
        note_id: i64,
        text: &str,
        tag: &str,
        price: Option<f64>,
    ) -> Result<Option<ReplayNoteRow>> {
        Ok(self.conn().query_row(
            "UPDATE replay_notes SET text = ?3, tag = ?4, price = ?5, updated_at = ?6
             WHERE (kind != 'level' OR ?5 IS NOT NULL) AND replay_id = ?1 AND id = ?2 AND deleted_at IS NULL
               AND EXISTS (SELECT 1 FROM replays WHERE id = ?1 AND deleted_at IS NULL) RETURNING *",
            params![replay_id, note_id, text, tag, price, now()],
            note,
        ).optional()?)
    }

    pub fn replay_note_delete(&self, replay_id: i64, note_id: i64) -> Result<bool> {
        Ok(self.conn().execute(
            "UPDATE replay_notes SET deleted_at = ?3 WHERE replay_id = ?1 AND id = ?2 AND deleted_at IS NULL
               AND EXISTS (SELECT 1 FROM replays WHERE id = ?1 AND deleted_at IS NULL)",
            params![replay_id, note_id, now()],
        )? == 1)
    }
}

#[cfg(test)]
pub(crate) const SCHEMA_57: &[&str] = &[
    "replays",
    "replay_notes",
    "replays_by_symbol",
    "replays_by_trade",
    "replay_notes_by_replay",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migration_57_adds_only_the_five_replay_objects() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        for (_, sql) in crate::MIGRATIONS.iter().filter(|(v, _)| *v < 57) {
            db.execute_batch(sql).unwrap();
        }
        let schema = || {
            db.prepare("SELECT name,sql FROM sqlite_master ORDER BY name")
                .unwrap()
                .query_map([], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
                })
                .unwrap()
                .collect::<rusqlite::Result<std::collections::BTreeMap<_, _>>>()
                .unwrap()
        };
        let before = schema();
        let sql = crate::MIGRATIONS.iter().find(|(v, _)| *v == 57).unwrap().1;
        db.execute_batch(sql).unwrap();
        db.execute_batch(sql).unwrap();
        let mut after = schema();
        for name in SCHEMA_57 {
            assert!(after.remove(*name).is_some(), "{name}");
        }
        assert_eq!(before, after);
    }

    fn setup() -> NewReplay {
        NewReplay {
            symbol: "SPY".into(),
            capture_mode: "snapshot".into(),
            tags_json: r#"["Breakout"]"#.into(),
            bars_json: "[{},{}]".into(),
            ticks_json: "[]".into(),
            executions_json: "[{}]".into(),
            bar_count: 2,
            tick_count: 0,
            execution_count: 1,
            brokers_json: r#"[{"broker":"IBKR","mode":"PAPER"}]"#.into(),
            warnings_json: r#"["warn"]"#.into(),
            executions_truncated: true,
            ..Default::default()
        }
    }
    #[test]
    fn summaries_filter_before_limiting_and_deleted_setups_free_capacity() {
        let s = Store::open_in_memory().unwrap();
        let r = s.replay_add(&setup(), 2).unwrap();
        s.replay_add(
            &NewReplay {
                symbol: "QQQ".into(),
                tags_json: "[]".into(),
                ..setup()
            },
            2,
        )
        .unwrap();
        assert!(s.replay_add(&setup(), 2).is_err());
        s.replay_update_meta(
            r.id,
            &ReplayMetaPatch {
                grade: Some("A".into()),
                stream_safe: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
        let rows = s
            .replays_list(Some("spy"), Some("A"), Some("breakout"), 1)
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (
                rows[0].bar_count,
                rows[0].tick_count,
                rows[0].execution_count
            ),
            (2, 0, 1)
        );
        assert_eq!(
            rows[0].brokers_json,
            r#"[{"broker":"IBKR","mode":"PAPER"}]"#
        );
        assert_eq!(rows[0].warnings_json, r#"["warn"]"#);
        assert!(rows[0].executions_truncated);
        assert!(rows[0].stream_safe);
        assert!(
            s.replays_list(None, None, Some("break"), 2)
                .unwrap()
                .is_empty()
        );
        assert!(s.replay_delete(r.id).unwrap());
        assert!(!s.replay_delete(r.id).unwrap());
        assert!(s.replay_get(r.id).unwrap().is_none());
        assert!(
            s.replay_update_meta(r.id, &Default::default())
                .unwrap()
                .is_none()
        );
        assert!(s.replay_add(&setup(), 2).unwrap().id > r.id);
    }
    #[test]
    fn notes_are_ordered_scoped_capped_and_soft_deleted() {
        let s = Store::open_in_memory().unwrap();
        let id = s.replay_add(&setup(), 2).unwrap().id;
        let n = NewReplayNote {
            replay_id: id,
            kind: "note".into(),
            author: "jeszie".into(),
            text: "Test".into(),
            at_ms: 20,
            ..Default::default()
        };
        let last = s.replay_note_add(&n, 2).unwrap();
        let first = s
            .replay_note_add(
                &NewReplayNote {
                    at_ms: 10,
                    ..n.clone()
                },
                2,
            )
            .unwrap();
        assert!(s.replay_note_add(&n, 2).is_err());
        assert_eq!(s.replay_get(id).unwrap().unwrap().1[0].id, first.id);
        assert_eq!(
            s.replay_note_get(id, first.id).unwrap().unwrap().id,
            first.id
        );
        assert!(s.replay_note_get(id + 1, first.id).unwrap().is_none());
        assert!(!s.replay_note_delete(id + 1, first.id).unwrap());
        assert!(s.replay_note_delete(id, first.id).unwrap());
        assert_eq!(
            s.replays_list(None, None, None, 1).unwrap()[0].note_count,
            1
        );
        assert!(
            s.replay_note_edit(id, first.id, "x", "", None)
                .unwrap()
                .is_none()
        );
        assert_eq!(
            s.replay_note_edit(id, last.id, "x", "good", Some(5.))
                .unwrap()
                .unwrap()
                .price,
            Some(5.)
        );
        s.replay_note_add(&n, 2).unwrap();
        s.replay_delete(id).unwrap();
        assert!(s.replay_note_add(&n, 3).is_err());
        assert!(!s.replay_note_delete(id, last.id).unwrap());
    }
}
