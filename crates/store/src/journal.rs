use std::collections::BTreeMap;

use anyhow::{Result, bail};
use chrono::{DateTime, Duration, NaiveDate, Utc};
use rusqlite::{OptionalExtension, params};
use serde::Serialize;

use super::scanner::TradeRow;
use super::{Store, now, stamp};

pub const TRADE_GRADES: [&str; 5] = ["", "A", "B", "C", "D"];
pub const LETTER_GRADES: [&str; 4] = ["A", "B", "C", "D"];
pub const STOP_PRICE_MAX: f64 = 1_000_000.0;
pub const REPORT_GRADES: [&str; 6] = ["", "A", "B", "C", "D", "F"];
pub const GOAL_MAX: usize = 300;
pub const REPORT_NOTES_MAX: usize = 4000;

pub const DEFAULT_CHECKLIST_ITEMS: [&str; 7] = [
    "Daily chart resistance",
    "200 EMA",
    "Gaps",
    "Recent IPO / reverse split",
    "Country",
    "Borrow if known",
    "News freshness",
];
pub const CHECKLIST_ITEMS_MAX: usize = 20;
pub const CHECKLIST_LABEL_MAX: usize = 80;

pub fn checklist_items_ok(items: &[String]) -> Result<Vec<String>> {
    if items.is_empty() || items.len() > CHECKLIST_ITEMS_MAX {
        bail!("checklist items: 1 to {CHECKLIST_ITEMS_MAX} items");
    }
    let mut out: Vec<String> = Vec::with_capacity(items.len());
    for raw in items {
        let s = raw.trim();
        if s.is_empty() || s.chars().count() > CHECKLIST_LABEL_MAX {
            bail!("each checklist item: 1 to {CHECKLIST_LABEL_MAX} characters");
        }
        if s.chars().any(char::is_control) {
            bail!("checklist item: plain text only");
        }
        if out.iter().any(|x| x.eq_ignore_ascii_case(s)) {
            bail!("duplicate checklist item: {s}");
        }
        out.push(s.to_string());
    }
    Ok(out)
}

pub fn report_grade_ok(g: &str, block: &str) -> Result<()> {
    if !REPORT_GRADES.contains(&g) {
        bail!("{block} grade: A, B, C, D or F");
    }
    Ok(())
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ReportCardInput {
    pub process_goal: Option<String>,
    pub grade_premarket: Option<String>,
    pub grade_open: Option<String>,
    pub grade_midday: Option<String>,
    pub grade_afterhours: Option<String>,
    pub grade_overnight: Option<String>,
    pub notes: Option<String>,
}

pub fn report_card_ok(day: &str, inp: &ReportCardInput) -> Result<()> {
    if day.len() != 10 || NaiveDate::parse_from_str(day, "%Y-%m-%d").is_err() {
        bail!("day: YYYY-MM-DD");
    }
    for (g, name) in [
        (&inp.grade_premarket, "pre-market"),
        (&inp.grade_open, "open"),
        (&inp.grade_midday, "midday"),
        (&inp.grade_afterhours, "after hours"),
        (&inp.grade_overnight, "overnight"),
    ] {
        if let Some(v) = g {
            report_grade_ok(v, name)?;
        }
    }
    if inp
        .process_goal
        .as_ref()
        .is_some_and(|s| s.chars().count() > GOAL_MAX)
    {
        bail!("process goal: at most {GOAL_MAX} characters");
    }
    if inp
        .notes
        .as_ref()
        .is_some_and(|s| s.chars().count() > REPORT_NOTES_MAX)
    {
        bail!("notes: at most {REPORT_NOTES_MAX} characters");
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ReportCardRow {
    pub day: String,
    pub process_goal: String,
    pub grade_premarket: String,
    pub grade_open: String,
    pub grade_midday: String,
    pub grade_afterhours: String,
    pub grade_overnight: String,
    pub notes: String,
    pub updated_at: String,
}

fn report_card_row(r: &rusqlite::Row) -> rusqlite::Result<ReportCardRow> {
    Ok(ReportCardRow {
        day: r.get(0)?,
        process_goal: r.get(1)?,
        grade_premarket: r.get(2)?,
        grade_open: r.get(3)?,
        grade_midday: r.get(4)?,
        grade_afterhours: r.get(5)?,
        grade_overnight: r.get(6)?,
        notes: r.get(7)?,
        updated_at: r.get(8)?,
    })
}

pub fn grade_ok(g: &str) -> Result<()> {
    if !TRADE_GRADES.contains(&g) {
        bail!("grade: A, B, C or D");
    }
    Ok(())
}

pub fn stop_ok(stop: Option<f64>) -> Result<()> {
    if let Some(p) = stop
        && (!p.is_finite() || p <= 0.0 || p > STOP_PRICE_MAX)
    {
        bail!("stop price: above $0 and at most ${STOP_PRICE_MAX:.0}");
    }
    Ok(())
}

pub fn r_multiple(
    side: &str,
    entry_price: f64,
    shares: f64,
    pnl_usd: f64,
    stop_price: Option<f64>,
) -> Option<f64> {
    let stop = stop_price.filter(|s| s.is_finite() && *s > 0.0)?;
    if !entry_price.is_finite() || !shares.is_finite() || shares <= 0.0 || !pnl_usd.is_finite() {
        return None;
    }
    let risk_per_share = match side {
        "long" => entry_price - stop,
        "short" => stop - entry_price,
        _ => return None,
    };
    if risk_per_share <= 1e-9 {
        return None;
    }
    Some(pnl_usd / (risk_per_share * shares))
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GradeBucket {
    pub grade: String,
    pub count: usize,
    pub winners: usize,
    pub win_rate_pct: Option<f64>,
    pub avg_r: Option<f64>,
    pub r_count: usize,
    pub total_usd: f64,
}

fn bucket_for(label: &str, rows: &[&TradeRow]) -> GradeBucket {
    let count = rows.len();
    let winners = rows.iter().filter(|r| r.trip.pnl_usd > 0.0).count();
    let rs: Vec<f64> = rows.iter().filter_map(|r| r.r_multiple).collect();
    let r_count = rs.len();
    GradeBucket {
        grade: label.into(),
        count,
        winners,
        win_rate_pct: (count > 0).then(|| 100.0 * winners as f64 / count as f64),
        avg_r: (!rs.is_empty()).then(|| rs.iter().sum::<f64>() / rs.len() as f64),
        r_count,
        total_usd: rows.iter().map(|r| r.trip.pnl_usd).sum(),
    }
}

pub fn results_by_grade(rows: &[TradeRow]) -> Vec<GradeBucket> {
    let mut out: Vec<GradeBucket> = LETTER_GRADES
        .iter()
        .map(|g| {
            let group: Vec<&TradeRow> = rows.iter().filter(|r| r.grade == *g).collect();
            bucket_for(g, &group)
        })
        .collect();
    let ungraded: Vec<&TradeRow> = rows.iter().filter(|r| r.grade.is_empty()).collect();
    if !ungraded.is_empty() {
        out.push(bucket_for("Ungraded", &ungraded));
    }
    out
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EntryGradeRow {
    pub id: i64,
    pub symbol: String,
    pub fill_id: Option<i64>,
    pub grade: String,
    pub stop_price: Option<f64>,
    pub created_at: String,
}

impl Store {
    pub fn entry_grade_add_symbol(
        &self,
        symbol: &str,
        grade: &str,
        stop_price: Option<f64>,
        at: DateTime<Utc>,
        by: &str,
    ) -> Result<i64> {
        if !LETTER_GRADES.contains(&grade) {
            bail!("grade: A, B, C or D");
        }
        stop_ok(stop_price)?;
        let c = self.conn();
        c.execute(
            "INSERT INTO scanner_entry_grades (symbol, fill_id, grade, stop_price, created_by, created_at) VALUES (?1, NULL, ?2, ?3, ?4, ?5)",
            params![symbol, grade, stop_price, by, stamp(at)],
        )?;
        Ok(c.last_insert_rowid())
    }

    pub fn entry_grade_set_fill(
        &self,
        fill_id: i64,
        grade: &str,
        stop_price: Option<f64>,
        at: DateTime<Utc>,
        by: &str,
    ) -> Result<String> {
        grade_ok(grade)?;
        stop_ok(stop_price)?;
        let c = self.conn();
        let sym: Option<String> = c
            .query_row("SELECT symbol FROM fills WHERE id = ?1", [fill_id], |r| {
                r.get(0)
            })
            .optional()?;
        let Some(sym) = sym else {
            bail!("no fill {fill_id}");
        };
        if grade.is_empty() {
            c.execute(
                "DELETE FROM scanner_entry_grades WHERE fill_id = ?1",
                [fill_id],
            )?;
        } else {
            c.execute(
                "INSERT INTO scanner_entry_grades (symbol, fill_id, grade, stop_price, created_by, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6) ON CONFLICT(fill_id) DO UPDATE SET grade = excluded.grade, stop_price = COALESCE(excluded.stop_price, scanner_entry_grades.stop_price), created_by = excluded.created_by, created_at = excluded.created_at",
                params![sym, fill_id, grade, stop_price, by, stamp(at)],
            )?;
        }
        Ok(sym)
    }

    pub fn entry_grades_recent(&self, limit: usize) -> Result<Vec<EntryGradeRow>> {
        let c = self.conn();
        let mut st = c.prepare_cached(
            "SELECT id, symbol, fill_id, grade, stop_price, created_at FROM scanner_entry_grades WHERE fill_id IS NULL ORDER BY created_at DESC, id DESC LIMIT ?1",
        )?;
        let rows = st
            .query_map([i64::try_from(limit).unwrap_or(50)], |r| {
                Ok(EntryGradeRow {
                    id: r.get(0)?,
                    symbol: r.get(1)?,
                    fill_id: r.get(2)?,
                    grade: r.get(3)?,
                    stop_price: r.get(4)?,
                    created_at: r.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn trade_log_add_graded(
        &self,
        entry_ids: &[i64],
        exit_ids: &[i64],
        scan_at_entry: Option<&serde_json::Value>,
        by: &str,
        grade: Option<&str>,
        stop_price: Option<f64>,
        within: Duration,
    ) -> Result<i64> {
        if let Some(g) = grade {
            grade_ok(g)?;
        }
        stop_ok(stop_price)?;
        if entry_ids.len() > super::scanner::FILLS_MAX || exit_ids.len() > super::scanner::FILLS_MAX
        {
            bail!("at most {} fills a side", super::scanner::FILLS_MAX);
        }
        let mut c = self.conn();
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let id = super::scanner::trade_log_add_in(&tx, entry_ids, exit_ids, scan_at_entry, by)?;
        let kept = find_entry_grade(&tx, entry_ids, within)?;
        if let Some(Found {
            claim: Some((row, fill)),
            ..
        }) = &kept
        {
            let n = tx.execute(
                "UPDATE scanner_entry_grades SET fill_id = ?1 WHERE id = ?2 AND fill_id IS NULL",
                params![fill, row],
            )?;
            if n != 1 {
                bail!("the grade kept before entry was already used");
            }
        }
        let order_stop = order_stop_on(&tx, entry_ids)?;
        let grade = grade
            .filter(|g| !g.is_empty())
            .map(str::to_string)
            .or_else(|| kept.as_ref().map(|k| k.grade.clone()))
            .unwrap_or_default();
        let stop = stop_price
            .or_else(|| kept.as_ref().and_then(|k| k.stop))
            .or(order_stop);
        if !grade.is_empty() || stop.is_some() {
            tx.execute(
                "INSERT INTO scanner_trade_grades (trade_id, grade, stop_price, updated_at) VALUES (?1, ?2, ?3, ?4) ON CONFLICT(trade_id) DO UPDATE SET grade = excluded.grade, stop_price = excluded.stop_price, updated_at = excluded.updated_at",
                params![id, grade, stop, now()],
            )?;
        }
        tx.commit()?;
        Ok(id)
    }

    pub fn trade_grade_set(
        &self,
        trade_id: i64,
        grade: Option<&str>,
        stop_price: Option<Option<f64>>,
    ) -> Result<()> {
        if let Some(g) = grade {
            grade_ok(g)?;
        }
        if let Some(s) = stop_price {
            stop_ok(s)?;
        }
        let c = self.conn();
        let cur: Option<(String, Option<f64>)> = c
            .query_row(
                "SELECT grade, stop_price FROM scanner_trade_grades WHERE trade_id = ?1",
                [trade_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let (cur_g, cur_s) = cur.unwrap_or_else(|| (String::new(), None));
        let next_g = grade.map(str::to_string).unwrap_or(cur_g);
        let next_s = stop_price.unwrap_or(cur_s);
        if next_g.is_empty() && next_s.is_none() {
            c.execute(
                "DELETE FROM scanner_trade_grades WHERE trade_id = ?1",
                [trade_id],
            )?;
        } else {
            c.execute(
                "INSERT INTO scanner_trade_grades (trade_id, grade, stop_price, updated_at) VALUES (?1, ?2, ?3, ?4) ON CONFLICT(trade_id) DO UPDATE SET grade = excluded.grade, stop_price = excluded.stop_price, updated_at = excluded.updated_at",
                params![trade_id, next_g, next_s, now()],
            )?;
        }
        Ok(())
    }

    pub fn report_card_save(
        &self,
        day: &str,
        inp: &ReportCardInput,
        by: &str,
    ) -> Result<ReportCardRow> {
        report_card_ok(day, inp)?;
        let cur = self.report_card_get(day)?;
        let goal = inp
            .process_goal
            .clone()
            .or_else(|| cur.as_ref().map(|c| c.process_goal.clone()))
            .unwrap_or_default();
        let pre = inp
            .grade_premarket
            .clone()
            .or_else(|| cur.as_ref().map(|c| c.grade_premarket.clone()))
            .unwrap_or_default();
        let open = inp
            .grade_open
            .clone()
            .or_else(|| cur.as_ref().map(|c| c.grade_open.clone()))
            .unwrap_or_default();
        let mid = inp
            .grade_midday
            .clone()
            .or_else(|| cur.as_ref().map(|c| c.grade_midday.clone()))
            .unwrap_or_default();
        let ah = inp
            .grade_afterhours
            .clone()
            .or_else(|| cur.as_ref().map(|c| c.grade_afterhours.clone()))
            .unwrap_or_default();
        let ovn = inp
            .grade_overnight
            .clone()
            .or_else(|| cur.as_ref().map(|c| c.grade_overnight.clone()))
            .unwrap_or_default();
        let notes = inp
            .notes
            .clone()
            .or_else(|| cur.as_ref().map(|c| c.notes.clone()))
            .unwrap_or_default();
        let t = now();
        self.conn().execute(
            "INSERT INTO scanner_report_cards (day, process_goal, grade_premarket, grade_open, grade_midday, grade_afterhours, grade_overnight, notes, updated_by, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10) ON CONFLICT(day) DO UPDATE SET process_goal = excluded.process_goal, grade_premarket = excluded.grade_premarket, grade_open = excluded.grade_open, grade_midday = excluded.grade_midday, grade_afterhours = excluded.grade_afterhours, grade_overnight = excluded.grade_overnight, notes = excluded.notes, updated_by = excluded.updated_by, updated_at = excluded.updated_at",
            params![day, goal, pre, open, mid, ah, ovn, notes, by, t],
        )?;
        self.report_card_get(day)?
            .ok_or_else(|| anyhow::anyhow!("report card row missing after save"))
    }

    pub fn report_card_get(&self, day: &str) -> Result<Option<ReportCardRow>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT day, process_goal, grade_premarket, grade_open, grade_midday, grade_afterhours, grade_overnight, notes, updated_at FROM scanner_report_cards WHERE day = ?1",
                [day],
                report_card_row,
            )
            .optional()?)
    }

    pub fn report_card_list(&self, limit: usize) -> Result<Vec<ReportCardRow>> {
        let c = self.conn();
        let mut st = c.prepare_cached(
            "SELECT day, process_goal, grade_premarket, grade_open, grade_midday, grade_afterhours, grade_overnight, notes, updated_at FROM scanner_report_cards ORDER BY day DESC LIMIT ?1",
        )?;
        let rows = st
            .query_map([i64::try_from(limit).unwrap_or(90)], report_card_row)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    pub fn day_pnl_readonly(&self, from: &str, to: &str) -> Result<(usize, f64, Vec<i64>)> {
        let c = self.conn();
        let mut st = c.prepare_cached(
            "SELECT id, pnl_usd FROM scanner_trades WHERE entry_at >= ?1 AND entry_at < ?2 ORDER BY id ASC",
        )?;
        let rows: Vec<(i64, f64)> = st
            .query_map(params![from, to], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let count = rows.len();
        let sum = rows.iter().map(|(_, p)| *p).sum();
        let ids = rows.into_iter().map(|(id, _)| id).collect();
        Ok((count, sum, ids))
    }

    pub fn checklist_items(&self) -> Result<(Vec<String>, bool)> {
        let raw: Option<String> = self
            .conn()
            .query_row(
                "SELECT items_json FROM scanner_checklist_items WHERE id = 1",
                [],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(s) = raw
            && let Ok(v) = serde_json::from_str::<Vec<String>>(&s)
            && !v.is_empty()
        {
            return Ok((v, true));
        }
        Ok((
            DEFAULT_CHECKLIST_ITEMS
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            false,
        ))
    }

    pub fn checklist_items_set(&self, items: &[String], by: &str) -> Result<Vec<String>> {
        let clean = checklist_items_ok(items)?;
        self.conn().execute(
            "INSERT INTO scanner_checklist_items (id, items_json, updated_by, updated_at) VALUES (1, ?1, ?2, ?3) ON CONFLICT(id) DO UPDATE SET items_json = excluded.items_json, updated_by = excluded.updated_by, updated_at = excluded.updated_at",
            params![serde_json::to_string(&clean)?, by, now()],
        )?;
        Ok(clean)
    }

    pub fn checklist_items_reset(&self) -> Result<Vec<String>> {
        self.conn()
            .execute("DELETE FROM scanner_checklist_items WHERE id = 1", [])?;
        Ok(DEFAULT_CHECKLIST_ITEMS
            .iter()
            .map(|s| (*s).to_string())
            .collect())
    }

    pub fn checklist_ticks_get(&self, day: &str, symbol: &str) -> Result<Vec<String>> {
        let raw: Option<String> = self
            .conn()
            .query_row(
                "SELECT checked_json FROM scanner_checklist_ticks WHERE day = ?1 AND symbol = ?2",
                params![day, symbol],
                |r| r.get(0),
            )
            .optional()?;
        Ok(raw
            .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
            .unwrap_or_default())
    }

    pub fn checklist_ticks_set(
        &self,
        day: &str,
        symbol: &str,
        checked: &[String],
        by: &str,
    ) -> Result<Vec<String>> {
        if day.len() != 10 || NaiveDate::parse_from_str(day, "%Y-%m-%d").is_err() {
            bail!("day: YYYY-MM-DD");
        }
        if checked.len() > CHECKLIST_ITEMS_MAX {
            bail!("at most {CHECKLIST_ITEMS_MAX} checked items");
        }
        let mut clean: Vec<String> = Vec::new();
        for raw in checked {
            let s = raw.trim();
            if s.is_empty()
                || s.chars().count() > CHECKLIST_LABEL_MAX
                || s.chars().any(char::is_control)
            {
                bail!("checked item: 1 to {CHECKLIST_LABEL_MAX} plain characters");
            }
            if !clean.iter().any(|x| x == s) {
                clean.push(s.to_string());
            }
        }
        let c = self.conn();
        if clean.is_empty() {
            c.execute(
                "DELETE FROM scanner_checklist_ticks WHERE day = ?1 AND symbol = ?2",
                params![day, symbol],
            )?;
        } else {
            c.execute(
                "INSERT INTO scanner_checklist_ticks (day, symbol, checked_json, updated_by, updated_at) VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT(day, symbol) DO UPDATE SET checked_json = excluded.checked_json, updated_by = excluded.updated_by, updated_at = excluded.updated_at",
                params![day, symbol, serde_json::to_string(&clean)?, by, now()],
            )?;
        }
        Ok(clean)
    }

    pub fn checklist_day_counts(&self, day: &str) -> Result<BTreeMap<String, (usize, usize)>> {
        let (items, _) = self.checklist_items()?;
        let total = items.len();
        let c = self.conn();
        let mut st = c.prepare_cached(
            "SELECT symbol, checked_json FROM scanner_checklist_ticks WHERE day = ?1",
        )?;
        let rows: Vec<(String, String)> = st
            .query_map([day], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut out = BTreeMap::new();
        for (sym, raw) in rows {
            let checked: Vec<String> = serde_json::from_str(&raw).unwrap_or_default();
            let k = items.iter().filter(|it| checked.contains(it)).count();
            if k > 0 {
                out.insert(sym, (k, total));
            }
        }
        Ok(out)
    }
}

struct Found {
    grade: String,
    stop: Option<f64>,
    claim: Option<(i64, i64)>,
}

fn find_entry_grade(
    c: &rusqlite::Connection,
    entry_fill_ids: &[i64],
    within: Duration,
) -> Result<Option<Found>> {
    let mut fills = super::scanner::fills_on(c, entry_fill_ids)?;
    fills.sort_by(|a, b| (&a.filled_at, a.id).cmp(&(&b.filled_at, b.id)));
    let Some(first) = fills.first() else {
        return Ok(None);
    };
    for f in &fills {
        let on_fill: Option<(String, Option<f64>)> = c
            .query_row(
                "SELECT grade, stop_price FROM scanner_entry_grades WHERE fill_id = ?1",
                [f.id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if let Some((grade, stop)) = on_fill {
            return Ok(Some(Found {
                grade,
                stop,
                claim: None,
            }));
        }
    }
    let Ok(at) = DateTime::parse_from_rfc3339(&first.filled_at) else {
        return Ok(None);
    };
    let at = at.with_timezone(&Utc);
    let mut st = c.prepare(
        "SELECT id, grade, stop_price, created_at FROM scanner_entry_grades WHERE symbol = ?1 AND fill_id IS NULL AND created_at <= ?2 AND created_at >= ?3 ORDER BY created_at DESC, id DESC",
    )?;
    let cands: Vec<(i64, String, Option<f64>, String)> = st
        .query_map(params![first.symbol, stamp(at), stamp(at - within)], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    if cands.is_empty() {
        return Ok(None);
    }
    let mut other =
        c.prepare("SELECT id, filled_at FROM fills WHERE symbol = ?1 AND mode = ?2 AND side = ?3")?;
    let others: Vec<(i64, String)> = other
        .query_map(params![first.symbol, first.mode, first.side], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    for (row, grade, stop, created) in cands {
        let Ok(made) = DateTime::parse_from_rfc3339(&created) else {
            continue;
        };
        let made = made.with_timezone(&Utc);
        let earlier_entry = others.iter().any(|(id, when)| {
            !entry_fill_ids.contains(id)
                && DateTime::parse_from_rfc3339(when)
                    .map(|w| w.with_timezone(&Utc))
                    .is_ok_and(|w| w >= made && w < at)
        });
        if !earlier_entry {
            return Ok(Some(Found {
                grade,
                stop,
                claim: Some((row, first.id)),
            }));
        }
    }
    Ok(None)
}

fn order_stop_on(c: &rusqlite::Connection, entry_fill_ids: &[i64]) -> Result<Option<f64>> {
    for id in entry_fill_ids {
        let key: Option<(String, String, String, String)> = c
            .query_row(
                "SELECT mode, order_ref, symbol, side FROM fills WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        let Some((mode, order_ref, symbol, side)) = key else {
            continue;
        };
        let exit_side = if side == "BUY" { "SELL" } else { "BUY" };
        let stop: Option<f64> = c
            .query_row(
                "SELECT stop_price FROM orders WHERE mode = ?1 AND parent_ref = ?2 AND order_type = 'STP' AND symbol = ?3 AND side = ?4 AND stop_price IS NOT NULL AND stop_price > 0 ORDER BY id ASC LIMIT 1",
                params![mode, order_ref, symbol, exit_side],
                |r| r.get(0),
            )
            .optional()?;
        if stop.is_some() {
            return Ok(stop);
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scanner::{LogFill, round_trip};

    fn sample_row(
        id: i64,
        side: &str,
        entry: f64,
        exit: f64,
        grade: &str,
        stop: Option<f64>,
    ) -> TradeRow {
        let (s_in, s_out) = if side == "long" {
            ("BUY", "SELL")
        } else {
            ("SELL", "BUY")
        };
        let trip = round_trip(
            &[LogFill {
                id: 1,
                strategy: "me".into(),
                mode: "paper".into(),
                symbol: "ABCD".into(),
                side: s_in.into(),
                shares: 100.0,
                price: entry,
                commission: 0.0,
                filled_at: "2026-12-04T14:00:00Z".into(),
            }],
            &[LogFill {
                id: 2,
                strategy: "me".into(),
                mode: "paper".into(),
                symbol: "ABCD".into(),
                side: s_out.into(),
                shares: 100.0,
                price: exit,
                commission: 0.0,
                filled_at: "2026-12-04T14:05:00Z".into(),
            }],
        )
        .unwrap();
        let r = r_multiple(
            &trip.side,
            trip.entry_price,
            trip.shares,
            trip.pnl_usd,
            stop,
        );
        TradeRow {
            id,
            trip,
            entry_fill_ids: vec![1],
            exit_fill_ids: vec![2],
            scan_at_entry: None,
            time_frame: String::new(),
            candle_pattern: String::new(),
            notes: String::new(),
            chart_picture: String::new(),
            grade: grade.into(),
            stop_price: stop,
            r_multiple: r,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    #[test]
    fn r_multiple_and_monthly_grade_buckets_are_exact() {
        let a1 = sample_row(1, "long", 10.0, 11.0, "A", Some(9.5));
        assert!((a1.r_multiple.unwrap() - 2.0).abs() < 1e-9);
        let a2 = sample_row(2, "long", 10.0, 9.5, "A", Some(9.5));
        assert!((a2.r_multiple.unwrap() - (-1.0)).abs() < 1e-9);
        let b1 = sample_row(3, "short", 8.0, 7.4, "B", Some(8.4));
        assert!((b1.r_multiple.unwrap() - 1.5).abs() < 1e-9);
        let b2 = sample_row(4, "long", 6.0, 5.8, "B", None);
        assert_eq!(b2.r_multiple, None);
        assert_eq!(r_multiple("long", 10.0, 100.0, 50.0, Some(10.5)), None);

        let buckets = results_by_grade(&[a1, a2, b1, b2]);
        assert_eq!(buckets.len(), 4);
        assert_eq!(buckets[0].grade, "A");
        assert_eq!(
            (buckets[0].count, buckets[0].winners, buckets[0].r_count),
            (2, 1, 2)
        );
        assert!((buckets[0].win_rate_pct.unwrap() - 50.0).abs() < 1e-9);
        assert!((buckets[0].avg_r.unwrap() - 0.5).abs() < 1e-9);
        assert!((buckets[0].total_usd - 50.0).abs() < 1e-9);

        assert_eq!(buckets[1].grade, "B");
        assert_eq!(
            (buckets[1].count, buckets[1].winners, buckets[1].r_count),
            (2, 1, 1)
        );
        assert!((buckets[1].avg_r.unwrap() - 1.5).abs() < 1e-9);
        assert_eq!(buckets[2].count, 0);
        assert_eq!(buckets[2].win_rate_pct, None);
        assert_eq!(buckets[2].avg_r, None);
    }

    #[test]
    fn entry_grades_before_entry_and_on_fills_carry_to_trips_without_touching_fills() {
        let s = Store::open_in_memory().unwrap();
        let t0 = DateTime::parse_from_rfc3339("2026-12-04T12:30:00Z")
            .unwrap()
            .with_timezone(&Utc);
        s.entry_grade_add_symbol("ABCD", "A", Some(6.10), t0, "jeszie")
            .unwrap();
        assert!(
            s.entry_grade_add_symbol("ABCD", "E", None, t0, "jeszie")
                .is_err()
        );

        {
            let c = s.conn();
            c.execute(
                "INSERT INTO fills (strategy, mode, version, order_ref, exec_id, symbol, side, shares, price, commission, filled_at) VALUES ('me', 'paper', 'v', 'r1', 'e1', 'ABCD', 'BUY', 100, 6.40, 0, '2026-12-04T12:42:00Z'), ('me', 'paper', 'v', 'r2', 'e2', 'ABCD', 'SELL', 100, 7.00, 0, '2026-12-04T12:50:00Z')",
                [],
            )
            .unwrap();
        }
        let kept = |ids: &[i64]| kept_for(&s, ids, Duration::hours(4));
        let fills_before = s
            .query_json("SELECT * FROM fills ORDER BY id", &[])
            .unwrap();
        let found = kept(&[1]).unwrap();
        assert_eq!(found, ("A".into(), Some(6.10)));

        s.entry_grade_set_fill(1, "B", Some(6.20), t0, "jeszie")
            .unwrap();
        let found = kept(&[1]).unwrap();
        assert_eq!(found, ("B".into(), Some(6.20)));
        assert_eq!(
            s.query_json("SELECT * FROM fills ORDER BY id", &[])
                .unwrap(),
            fills_before
        );
    }

    #[test]
    fn stop_comes_only_from_the_attached_stop_child() {
        let s = Store::open_in_memory().unwrap();
        {
            let c = s.conn();
            c.execute(
                "INSERT INTO fills (strategy, mode, version, order_ref, exec_id, symbol, side, shares, price, commission, filled_at) VALUES ('me', 'paper', 'v', 'ent1', 'e1', 'ABCD', 'BUY', 100, 6.40, 0, '2026-12-04T12:42:00Z'), ('me', 'paper', 'v', 'ent2', 'e2', 'WXYZ', 'BUY', 100, 8.00, 0, '2026-12-04T12:43:00Z')",
                [],
            )
            .unwrap();
            let ins = "INSERT INTO orders (strategy, mode, version, order_ref, parent_ref, session_day, symbol, side, shares, order_type, limit_price, stop_price, est_price, status, created_at, updated_at) VALUES ('me', 'paper', 'v', ?1, ?2, '2026-12-04', ?3, ?4, 100, ?5, NULL, ?6, 1, 'working', 't', 't')";
            c.execute(
                ins,
                params!["ent1", None::<String>, "ABCD", "BUY", "STP", 6.40],
            )
            .unwrap();
            c.execute(
                ins,
                params!["ent2", None::<String>, "WXYZ", "BUY", "STP", 8.00],
            )
            .unwrap();
            c.execute(
                ins,
                params!["ent2-stop", Some("ent2"), "WXYZ", "SELL", "STP", 7.50],
            )
            .unwrap();
        }
        assert_eq!(order_stop_on(&s.conn(), &[1]).unwrap(), None);
        assert_eq!(order_stop_on(&s.conn(), &[2]).unwrap(), Some(7.50));
    }

    fn kept_for(s: &Store, ids: &[i64], within: Duration) -> Option<(String, Option<f64>)> {
        let found = find_entry_grade(&s.conn(), ids, within).unwrap();
        found.map(|g| (g.grade, g.stop))
    }

    fn put_fills(s: &Store, rows: &[(&str, &str, &str, f64, &str)]) {
        let c = s.conn();
        for (i, (sym, side, r, px, at)) in rows.iter().enumerate() {
            c.execute(
                "INSERT INTO fills (strategy, mode, version, order_ref, exec_id, symbol, side, shares, price, commission, filled_at) VALUES ('me', 'paper', 'v', ?1, ?2, ?3, ?4, 100, ?5, 0, ?6)",
                params![r, format!("e{i}-{r}"), sym, side, px, at],
            )
            .unwrap();
        }
    }

    fn at(t: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(t).unwrap().with_timezone(&Utc)
    }

    #[test]
    fn a_before_entry_grade_goes_to_one_trip_only() {
        let s = Store::open_in_memory().unwrap();
        s.entry_grade_add_symbol("ABCD", "A", Some(6.10), at("2026-12-04T12:30:00Z"), "j")
            .unwrap();
        put_fills(
            &s,
            &[
                ("ABCD", "BUY", "r1", 6.40, "2026-12-04T12:42:00Z"),
                ("ABCD", "SELL", "r2", 7.00, "2026-12-04T12:50:00Z"),
                ("ABCD", "BUY", "r3", 6.80, "2026-12-04T13:10:00Z"),
                ("ABCD", "SELL", "r4", 6.90, "2026-12-04T13:20:00Z"),
            ],
        );
        let h4 = Duration::hours(4);
        let t1 = s
            .trade_log_add_graded(&[1], &[2], None, "j", None, None, h4)
            .unwrap();
        let t2 = s
            .trade_log_add_graded(&[3], &[4], None, "j", None, None, h4)
            .unwrap();
        let g = |id| s.trade_log_get(id).unwrap().unwrap();
        assert_eq!((g(t1).grade.as_str(), g(t1).stop_price), ("A", Some(6.10)));
        assert_eq!((g(t2).grade.as_str(), g(t2).stop_price), ("", None));
        assert!(s.entry_grades_recent(10).unwrap().is_empty());
    }

    #[test]
    fn the_earlier_trip_gets_the_grade_even_when_logged_second() {
        let s = Store::open_in_memory().unwrap();
        s.entry_grade_add_symbol("ABCD", "B", None, at("2026-12-04T12:30:00Z"), "j")
            .unwrap();
        put_fills(
            &s,
            &[
                ("ABCD", "BUY", "r1", 6.40, "2026-12-04T12:42:00Z"),
                ("ABCD", "SELL", "r2", 7.00, "2026-12-04T12:50:00Z"),
                ("ABCD", "BUY", "r3", 6.80, "2026-12-04T13:10:00Z"),
                ("ABCD", "SELL", "r4", 6.90, "2026-12-04T13:20:00Z"),
            ],
        );
        let h4 = Duration::hours(4);
        let late = s
            .trade_log_add_graded(&[3], &[4], None, "j", None, None, h4)
            .unwrap();
        let early = s
            .trade_log_add_graded(&[1], &[2], None, "j", None, None, h4)
            .unwrap();
        assert_eq!(s.trade_log_get(late).unwrap().unwrap().grade, "");
        assert_eq!(s.trade_log_get(early).unwrap().unwrap().grade, "B");
    }

    #[test]
    fn several_graded_entry_fills_resolve_by_time_then_id_not_request_order() {
        let s = Store::open_in_memory().unwrap();
        put_fills(
            &s,
            &[
                ("ABCD", "BUY", "r1", 6.40, "2026-12-04T12:42:00Z"),
                ("ABCD", "BUY", "r2", 6.50, "2026-12-04T12:41:00Z"),
                ("ABCD", "SELL", "r3", 7.00, "2026-12-04T12:50:00Z"),
                ("ABCD", "SELL", "r4", 7.10, "2026-12-04T12:51:00Z"),
            ],
        );
        s.entry_grade_set_fill(1, "C", Some(6.0), at("2026-12-04T12:43:00Z"), "j")
            .unwrap();
        s.entry_grade_set_fill(2, "A", Some(6.2), at("2026-12-04T12:43:00Z"), "j")
            .unwrap();
        let h4 = Duration::hours(4);
        for ids in [[1, 2], [2, 1]] {
            assert_eq!(kept_for(&s, &ids, h4), Some(("A".into(), Some(6.2))));
        }
        let t = s
            .trade_log_add_graded(&[1, 2], &[3, 4], None, "j", None, None, h4)
            .unwrap();
        let r = s.trade_log_get(t).unwrap().unwrap();
        assert_eq!((r.grade.as_str(), r.stop_price), ("A", Some(6.2)));
    }

    #[test]
    fn a_failed_trade_keeps_its_grade_and_the_grade_is_saved_with_the_trade() {
        let s = Store::open_in_memory().unwrap();
        s.entry_grade_add_symbol("ABCD", "A", None, at("2026-12-04T12:30:00Z"), "j")
            .unwrap();
        put_fills(
            &s,
            &[
                ("ABCD", "BUY", "r1", 6.40, "2026-12-04T12:42:00Z"),
                ("ABCD", "SELL", "r2", 7.00, "2026-12-04T12:50:00Z"),
            ],
        );
        let h4 = Duration::hours(4);
        assert!(
            s.trade_log_add_graded(&[1], &[2], None, "j", Some("Z"), None, h4)
                .is_err()
        );
        assert!(
            s.trade_log_add_graded(&[1], &[99], None, "j", None, None, h4)
                .is_err()
        );
        assert_eq!(s.entry_grades_recent(10).unwrap().len(), 1);
        assert!(s.trade_log_list(None, None, 10).unwrap().is_empty());
    }

    #[test]
    fn migration_40_creates_only_its_own_tables() {
        let sql = crate::MIGRATIONS.iter().find(|(v, _)| *v == 40).unwrap().1;
        let text: String = sql
            .lines()
            .filter(|l| !l.trim_start().starts_with("--"))
            .collect::<Vec<_>>()
            .join("\n");
        for st in text.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            assert!(
                st.starts_with("CREATE TABLE IF NOT EXISTS scanner_")
                    || st.starts_with("CREATE INDEX IF NOT EXISTS scanner_"),
                "{st}"
            );
        }
    }

    #[test]
    fn report_card_keeps_one_row_per_day_and_reads_pnl_without_writes() {
        let s = Store::open_in_memory().unwrap();
        let r1 = s
            .report_card_save(
                "2026-12-05",
                &ReportCardInput {
                    process_goal: Some("Wait for 1-min pullback".into()),
                    grade_premarket: Some("A".into()),
                    ..Default::default()
                },
                "jeszie",
            )
            .unwrap();
        assert_eq!(r1.process_goal, "Wait for 1-min pullback");
        assert_eq!(r1.grade_premarket, "A");
        let r2 = s
            .report_card_save(
                "2026-12-05",
                &ReportCardInput {
                    grade_open: Some("B".into()),
                    grade_overnight: Some("F".into()),
                    notes: Some("Chased one breakout".into()),
                    ..Default::default()
                },
                "jeszie",
            )
            .unwrap();
        assert_eq!(r2.process_goal, "Wait for 1-min pullback");
        assert_eq!(r2.grade_premarket, "A");
        assert_eq!(r2.grade_open, "B");
        assert_eq!(r2.grade_overnight, "F");
        assert_eq!(r2.notes, "Chased one breakout");
        assert_eq!(s.report_card_list(10).unwrap().len(), 1);
        assert!(
            s.report_card_save(
                "2026-12-05",
                &ReportCardInput {
                    grade_midday: Some("Z".into()),
                    ..Default::default()
                },
                "jeszie",
            )
            .is_err()
        );
        assert!(
            s.report_card_save("not-a-day", &ReportCardInput::default(), "jeszie")
                .is_err()
        );
    }

    #[test]
    fn premarket_checklist_defaults_edits_and_saves_ticks_per_symbol_per_day() {
        let s = Store::open_in_memory().unwrap();
        let (defaults, custom) = s.checklist_items().unwrap();
        assert!(!custom);
        assert_eq!(defaults.len(), 7);
        assert_eq!(defaults[0], "Daily chart resistance");
        assert_eq!(defaults[6], "News freshness");

        s.checklist_ticks_set(
            "2026-12-05",
            "ABCD",
            &["200 EMA".into(), "Country".into()],
            "jeszie",
        )
        .unwrap();
        s.checklist_ticks_set("2026-12-05", "WXYZ", &["Gaps".into()], "jeszie")
            .unwrap();
        assert_eq!(
            s.checklist_ticks_get("2026-12-05", "ABCD").unwrap(),
            vec!["200 EMA", "Country"]
        );
        assert!(
            s.checklist_ticks_get("2026-12-06", "ABCD")
                .unwrap()
                .is_empty()
        );
        let counts = s.checklist_day_counts("2026-12-05").unwrap();
        assert_eq!(counts.get("ABCD"), Some(&(2, 7)));
        assert_eq!(counts.get("WXYZ"), Some(&(1, 7)));

        let edited = s
            .checklist_items_set(&["200 EMA".into(), "No buyout".into()], "jeszie")
            .unwrap();
        assert_eq!(edited, vec!["200 EMA", "No buyout"]);
        assert!(s.checklist_items().unwrap().1);
        assert!(s.checklist_items_set(&[], "jeszie").is_err());
        assert!(
            s.checklist_items_set(&["Same".into(), "same".into()], "jeszie")
                .is_err()
        );
        let reset = s.checklist_items_reset().unwrap();
        assert_eq!(reset.len(), 7);
        assert!(!s.checklist_items().unwrap().1);
    }
}
