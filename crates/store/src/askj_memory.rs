use anyhow::{Result, bail, ensure};
use rusqlite::{OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Store, now};

pub const ASKJ_MEMORY_CAP: usize = 200;
pub const ASKJ_MEMORY_KINDS: &[&str] = &["playbook", "lesson", "prompt"];
#[cfg(test)]
pub(crate) const SCHEMA_58: &[&str] = &["askj_memory", "idx_askj_memory_kind_active"];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AskjMemoryRow {
    pub id: i64,
    pub kind: String,
    pub title: String,
    pub setup_tag: String,
    pub rules: String,
    pub triggers: String,
    pub traps: String,
    pub regime: String,
    pub active: bool,
    pub source: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewAskjMemory {
    pub kind: String,
    pub title: String,
    pub setup_tag: String,
    pub rules: String,
    pub triggers: String,
    pub traps: String,
    pub regime: String,
    pub active: bool,
    pub source: String,
}

fn row_of(r: &Row<'_>) -> rusqlite::Result<AskjMemoryRow> {
    let active: i64 = r.get("active")?;
    Ok(AskjMemoryRow {
        id: r.get("id")?,
        kind: r.get("kind")?,
        title: r.get("title")?,
        setup_tag: r.get("setup_tag")?,
        rules: r.get("rules")?,
        triggers: r.get("triggers")?,
        traps: r.get("traps")?,
        regime: r.get("regime")?,
        active: active != 0,
        source: r.get("source")?,
        created_at: r.get("created_at")?,
        updated_at: r.get("updated_at")?,
    })
}

fn validate(m: &NewAskjMemory) -> Result<NewAskjMemory> {
    let kind = m.kind.trim().to_ascii_lowercase();
    ensure!(
        ASKJ_MEMORY_KINDS.contains(&kind.as_str()),
        "kind must be playbook, lesson, or prompt"
    );
    let title = m.title.trim().to_string();
    ensure!(
        !title.is_empty() && title.chars().count() <= 120,
        "title must be 1 to 120 characters"
    );
    let rules = m.rules.trim().to_string();
    ensure!(
        !rules.is_empty() && rules.chars().count() <= 2000,
        "rules must be 1 to 2000 characters"
    );
    let setup_tag = m.setup_tag.trim().chars().take(60).collect::<String>();
    let triggers = m.triggers.trim().chars().take(500).collect::<String>();
    let traps = m.traps.trim().chars().take(500).collect::<String>();
    let regime = {
        let r = m.regime.trim();
        if r.is_empty() {
            "any".to_string()
        } else {
            r.chars().take(60).collect::<String>()
        }
    };
    let source = {
        let s = m.source.trim();
        if s.is_empty() {
            "jeszie".to_string()
        } else {
            s.chars().take(40).collect::<String>()
        }
    };
    Ok(NewAskjMemory {
        kind,
        title,
        setup_tag,
        rules,
        triggers,
        traps,
        regime,
        active: m.active,
        source,
    })
}

impl Store {
    pub fn list_askj_memory(&self, kind: Option<&str>) -> Result<Vec<AskjMemoryRow>> {
        let c = self.conn();
        let mut out = Vec::new();
        match kind.map(str::trim).filter(|k| !k.is_empty()) {
            Some(k) => {
                let mut stmt = c.prepare(
                    "SELECT id, kind, title, setup_tag, rules, triggers, traps, regime, active, source, created_at, updated_at \
                     FROM askj_memory WHERE kind = ?1 ORDER BY active DESC, updated_at DESC, id DESC",
                )?;
                let rows = stmt.query_map(params![k], row_of)?;
                for r in rows {
                    out.push(r?);
                }
            }
            None => {
                let mut stmt = c.prepare(
                    "SELECT id, kind, title, setup_tag, rules, triggers, traps, regime, active, source, created_at, updated_at \
                     FROM askj_memory ORDER BY active DESC, kind ASC, updated_at DESC, id DESC",
                )?;
                let rows = stmt.query_map([], row_of)?;
                for r in rows {
                    out.push(r?);
                }
            }
        }
        Ok(out)
    }

    pub fn upsert_askj_memory(&self, id: Option<i64>, m: &NewAskjMemory) -> Result<AskjMemoryRow> {
        let clean = validate(m)?;
        let ts = now();
        let c = self.conn();
        let row_id = match id {
            Some(existing_id) => {
                let changed = c.execute(
                    "UPDATE askj_memory SET kind = ?1, title = ?2, setup_tag = ?3, rules = ?4, \
                     triggers = ?5, traps = ?6, regime = ?7, active = ?8, source = ?9, updated_at = ?10 \
                     WHERE id = ?11",
                    params![
                        clean.kind,
                        clean.title,
                        clean.setup_tag,
        clean.rules,
                        clean.triggers,
                        clean.traps,
                        clean.regime,
                        if clean.active { 1 } else { 0 },
                        clean.source,
                        ts,
                        existing_id,
                    ],
                )?;
                if changed == 0 {
                    bail!("memory entry {existing_id} not found");
                }
                existing_id
            }
            None => {
                let count: i64 =
                    c.query_row("SELECT COUNT(*) FROM askj_memory", [], |r| r.get(0))?;
                ensure!(
                    (count as usize) < ASKJ_MEMORY_CAP,
                    "Playbook memory is full ({ASKJ_MEMORY_CAP} entries); remove old ones first"
                );
                c.execute(
                    "INSERT INTO askj_memory (kind, title, setup_tag, rules, triggers, traps, regime, active, source, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10)",
                    params![
                        clean.kind,
                        clean.title,
                        clean.setup_tag,
                        clean.rules,
                        clean.triggers,
                        clean.traps,
                        clean.regime,
                        if clean.active { 1 } else { 0 },
                        clean.source,
                        ts,
                    ],
                )?;
                c.last_insert_rowid()
            }
        };
        let row: Option<AskjMemoryRow> = c
            .query_row(
                "SELECT id, kind, title, setup_tag, rules, triggers, traps, regime, active, source, created_at, updated_at \
                 FROM askj_memory WHERE id = ?1",
                params![row_id],
                row_of,
            )
            .optional()?;
        row.ok_or_else(|| anyhow::anyhow!("saved memory entry could not be read back"))
    }

    pub fn delete_askj_memory(&self, id: i64) -> Result<bool> {
        let c = self.conn();
        let n = c.execute("DELETE FROM askj_memory WHERE id = ?1", params![id])?;
        Ok(n > 0)
    }

    pub fn active_askj_memory_json(&self, max_items: usize) -> Value {
        let items = self.list_askj_memory(None).unwrap_or_default();
        let chosen: Vec<Value> = items
            .into_iter()
            .filter(|m| m.active)
            .take(max_items)
            .map(|m| {
                json!({
                    "id": m.id,
                    "kind": m.kind,
                    "title": m.title,
                    "setup_tag": m.setup_tag,
                    "rules": m.rules,
                    "triggers": m.triggers,
                    "traps": m.traps,
                    "regime": m.regime,
                    "source": m.source,
                })
            })
            .collect();
        Value::Array(chosen)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migration_58_crud_and_validation() {
        let s = Store::open_in_memory().unwrap();
        assert!(s.schema_version().unwrap() >= 58);

        let bad = NewAskjMemory {
            kind: "invalid".into(),
            title: "x".into(),
            setup_tag: "".into(),
            rules: "r".into(),
            triggers: "".into(),
            traps: "".into(),
            regime: "any".into(),
            active: true,
            source: "jeszie".into(),
        };
        assert!(s.upsert_askj_memory(None, &bad).is_err());

        let created = s
            .upsert_askj_memory(
                None,
                &NewAskjMemory {
                    kind: "playbook".into(),
                    title: "LF HOD First Pullback".into(),
                    setup_tag: "LF_HOD".into(),
                    rules: "Wait for tape delta confirming and ask iceberg clear.".into(),
                    triggers: "rvol_5m >= 10, obi_5 > 0.25".into(),
                    traps: "Chasing >10% over VWAP".into(),
                    regime: "small_cap_bull".into(),
                    active: true,
                    source: "jeszie".into(),
                },
            )
            .unwrap();
        assert_eq!(created.kind, "playbook");
        assert!(created.active);

        let mut upd = NewAskjMemory {
            kind: "playbook".into(),
            title: "LF HOD First Pullback v2".into(),
            setup_tag: "LF_HOD".into(),
            rules: "Tighter stop under pullback low.".into(),
            triggers: "rvol_5m >= 12".into(),
            traps: "Wide spread".into(),
            regime: "any".into(),
            active: false,
            source: "jeszie".into(),
        };
        let saved = s.upsert_askj_memory(Some(created.id), &upd).unwrap();
        assert_eq!(saved.title, "LF HOD First Pullback v2");
        assert!(!saved.active);
        assert_eq!(s.active_askj_memory_json(10).as_array().unwrap().len(), 0);

        upd.active = true;
        upd.kind = "lesson".into();
        let _ = s.upsert_askj_memory(Some(created.id), &upd).unwrap();
        assert_eq!(s.list_askj_memory(Some("lesson")).unwrap().len(), 1);
        assert_eq!(s.active_askj_memory_json(10).as_array().unwrap().len(), 1);

        assert!(s.delete_askj_memory(created.id).unwrap());
        assert!(!s.delete_askj_memory(created.id).unwrap());
        assert!(s.list_askj_memory(None).unwrap().is_empty());
    }
}
