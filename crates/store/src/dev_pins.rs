use anyhow::Result;
use chrono::{DateTime, Utc};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Store, now};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DevPinRow {
    pub id: i64,
    pub created_at: DateTime<Utc>,
    pub kind: String,
    pub note: String,
    pub page: String,
    pub symbol: Option<String>,
    pub element_label: String,
    pub selector: String,
    pub rect: Value,
    pub context: Value,
    pub resolved: bool,
}

#[derive(Debug, Clone)]
pub struct NewDevPin {
    pub kind: String,
    pub note: String,
    pub page: String,
    pub symbol: Option<String>,
    pub element_label: String,
    pub selector: String,
    pub rect: Value,
    pub context: Value,
}

impl Store {
    pub fn dev_pin_add(&self, input: &NewDevPin) -> Result<DevPinRow> {
        let created_str = now();
        let kind = match input.kind.as_str() {
            "idea" => "idea",
            _ => "bug",
        };
        let rect_json = serde_json::to_string(&input.rect)?;
        let context_json = serde_json::to_string(&input.context)?;
        let conn = self.conn();
        conn.execute(
            "INSERT INTO scanner_dev_pins (created_at, kind, note, page, symbol, element_label, selector, rect_json, context_json, resolved) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 0)",
            params![
                created_str,
                kind,
                input.note,
                input.page,
                input.symbol,
                input.element_label,
                input.selector,
                rect_json,
                context_json,
            ],
        )?;
        let id = conn.last_insert_rowid();
        let created_at = DateTime::parse_from_rfc3339(&created_str)
            .map(|t| t.with_timezone(&Utc))
            .unwrap_or_else(|_| Utc::now());
        Ok(DevPinRow {
            id,
            created_at,
            kind: kind.to_string(),
            note: input.note.clone(),
            page: input.page.clone(),
            symbol: input.symbol.clone(),
            element_label: input.element_label.clone(),
            selector: input.selector.clone(),
            rect: input.rect.clone(),
            context: input.context.clone(),
            resolved: false,
        })
    }

    pub fn dev_pins_list(&self, include_resolved: bool, limit: usize) -> Result<Vec<DevPinRow>> {
        let lim = limit.clamp(1, 200) as i64;
        let sql = if include_resolved {
            "SELECT id, created_at, kind, note, page, symbol, element_label, selector, rect_json, context_json, resolved \
             FROM scanner_dev_pins ORDER BY id DESC LIMIT ?1"
        } else {
            "SELECT id, created_at, kind, note, page, symbol, element_label, selector, rect_json, context_json, resolved \
             FROM scanner_dev_pins WHERE resolved = 0 ORDER BY id DESC LIMIT ?1"
        };
        let conn = self.conn();
        let mut st = conn.prepare(sql)?;
        let rows = st
            .query_map(params![lim], |r| {
                let created_s: String = r.get(1)?;
                let rect_s: String = r.get(8)?;
                let ctx_s: String = r.get(9)?;
                let res_i: i64 = r.get(10)?;
                Ok(DevPinRow {
                    id: r.get(0)?,
                    created_at: DateTime::parse_from_rfc3339(&created_s)
                        .map(|t| t.with_timezone(&Utc))
                        .unwrap_or_else(|_| Utc::now()),
                    kind: r.get(2)?,
                    note: r.get(3)?,
                    page: r.get(4)?,
                    symbol: r.get(5)?,
                    element_label: r.get(6)?,
                    selector: r.get(7)?,
                    rect: serde_json::from_str(&rect_s).unwrap_or(Value::Null),
                    context: serde_json::from_str(&ctx_s).unwrap_or(Value::Null),
                    resolved: res_i != 0,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn dev_pin_resolve(&self, id: i64, resolved: bool) -> Result<bool> {
        let n = self.conn().execute(
            "UPDATE scanner_dev_pins SET resolved = ?1 WHERE id = ?2",
            params![i64::from(resolved), id],
        )?;
        Ok(n > 0)
    }

    pub fn dev_pin_delete(&self, id: i64) -> Result<bool> {
        let n = self
            .conn()
            .execute("DELETE FROM scanner_dev_pins WHERE id = ?1", params![id])?;
        Ok(n > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn dev_pins_crud_roundtrip() {
        let s = Store::open_in_memory().unwrap();
        let p = s
            .dev_pin_add(&NewDevPin {
                kind: "bug".into(),
                note: "Header clipped at top".into(),
                page: "/?symbol=SNTI".into(),
                symbol: Some("SNTI".into()),
                element_label: "CHART · SNTI".into(),
                selector: ".area-chart > .wp-strip".into(),
                rect: json!({"x": 0, "y": -6, "w": 520, "h": 28}),
                context: json!({"clipped": true}),
            })
            .unwrap();
        assert_eq!(p.id, 1);
        assert_eq!(p.kind, "bug");
        assert!(!p.resolved);

        let open = s.dev_pins_list(false, 20).unwrap();
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].note, "Header clipped at top");

        assert!(s.dev_pin_resolve(p.id, true).unwrap());
        assert!(s.dev_pins_list(false, 20).unwrap().is_empty());
        assert_eq!(s.dev_pins_list(true, 20).unwrap().len(), 1);

        assert!(s.dev_pin_delete(p.id).unwrap());
        assert!(s.dev_pins_list(true, 20).unwrap().is_empty());
    }
}
