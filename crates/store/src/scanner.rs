use anyhow::{Result, bail};
use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

use super::{Store, now};

pub const TIME_FRAMES: [&str; 4] = ["", "10 sec", "1 min", "5 min"];
pub const PATTERN_MAX: usize = 80;
pub const NOTES_MAX: usize = 4000;
pub const PICTURE_MAX: usize = 200;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LogFill {
    pub id: i64,
    pub strategy: String,
    pub mode: String,
    pub symbol: String,
    pub side: String,
    pub shares: f64,
    pub price: f64,
    pub commission: f64,
    pub filled_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RoundTrip {
    pub strategy: String,
    pub mode: String,
    pub symbol: String,
    pub side: String,
    pub entry_at: String,
    pub exit_at: String,
    pub hold_secs: Option<i64>,
    pub shares: f64,
    pub entry_price: f64,
    pub exit_price: f64,
    pub gross_usd: f64,
    pub commission_usd: f64,
    pub pnl_usd: f64,
    pub cents_per_share: f64,
}

fn at(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|t| t.with_timezone(&Utc))
}

fn avg(fills: &[LogFill]) -> (f64, f64) {
    let shares: f64 = fills.iter().map(|f| f.shares).sum();
    let value: f64 = fills.iter().map(|f| f.shares * f.price).sum();
    (shares, if shares > 0.0 { value / shares } else { 0.0 })
}

pub fn round_trip(entry: &[LogFill], exit: &[LogFill]) -> Result<RoundTrip> {
    let (Some(first), false) = (entry.first(), exit.is_empty()) else {
        bail!("a round trip needs entry fills and exit fills");
    };
    let all = entry.iter().chain(exit);
    if all
        .clone()
        .any(|f| f.strategy != first.strategy || f.mode != first.mode || f.symbol != first.symbol)
    {
        bail!("every fill of a round trip is of one book and one symbol");
    }
    if entry.iter().any(|f| f.side != first.side) || exit.iter().any(|f| f.side == first.side) {
        bail!("the entry fills are one side and the exit fills the other");
    }
    let (in_shares, entry_price) = avg(entry);
    let (out_shares, exit_price) = avg(exit);
    if (in_shares - out_shares).abs() > 1e-9 {
        bail!("not a round trip: {in_shares} shares in, {out_shares} out");
    }
    let long = first.side == "BUY";
    let per_share = if long {
        exit_price - entry_price
    } else {
        entry_price - exit_price
    };
    let gross = per_share * in_shares;
    let commission: f64 = all.map(|f| f.commission).sum();
    let entry_at = entry
        .iter()
        .map(|f| f.filled_at.clone())
        .min()
        .unwrap_or_default();
    let exit_at = exit
        .iter()
        .map(|f| f.filled_at.clone())
        .max()
        .unwrap_or_default();
    let hold_secs = match (at(&entry_at), at(&exit_at)) {
        (Some(a), Some(b)) => Some((b - a).num_seconds()),
        _ => None,
    };
    Ok(RoundTrip {
        strategy: first.strategy.clone(),
        mode: first.mode.clone(),
        symbol: first.symbol.clone(),
        side: if long { "long" } else { "short" }.into(),
        entry_at,
        exit_at,
        hold_secs,
        shares: in_shares,
        entry_price,
        exit_price,
        gross_usd: gross,
        commission_usd: commission,
        pnl_usd: gross - commission,
        cents_per_share: per_share * 100.0,
    })
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TradePicks {
    pub time_frame: Option<String>,
    pub candle_pattern: Option<String>,
    pub notes: Option<String>,
    pub chart_picture: Option<String>,
    pub grade: Option<String>,
    pub stop_price: Option<Option<f64>>,
}

pub fn picks_ok(p: &TradePicks) -> Result<()> {
    if let Some(t) = &p.time_frame
        && !TIME_FRAMES.contains(&t.as_str())
    {
        bail!("time frame: 10 sec, 1 min or 5 min");
    }
    if let Some(g) = &p.grade {
        super::journal::grade_ok(g)?;
    }
    if let Some(s) = p.stop_price {
        super::journal::stop_ok(s)?;
    }
    for (v, most, what) in [
        (&p.candle_pattern, PATTERN_MAX, "candle pattern"),
        (&p.notes, NOTES_MAX, "notes"),
        (&p.chart_picture, PICTURE_MAX, "chart picture"),
    ] {
        if v.as_ref().is_some_and(|s| s.chars().count() > most) {
            bail!("{what}: at most {most} characters");
        }
    }
    if p.chart_picture.as_ref().is_some_and(|s| {
        !s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
            || s.starts_with('.')
    }) {
        bail!("chart picture: a file name of letters, digits, - _ and .");
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TradeRow {
    pub id: i64,
    #[serde(flatten)]
    pub trip: RoundTrip,
    pub entry_fill_ids: Vec<i64>,
    pub exit_fill_ids: Vec<i64>,
    pub scan_at_entry: Option<serde_json::Value>,
    pub time_frame: String,
    pub candle_pattern: String,
    pub notes: String,
    pub chart_picture: String,
    pub grade: String,
    pub stop_price: Option<f64>,
    pub r_multiple: Option<f64>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WeekStrip {
    pub trades: usize,
    pub winners: usize,
    pub losers: usize,
    pub avg_winner_usd: Option<f64>,
    pub avg_winner_cents: Option<f64>,
    pub avg_loser_usd: Option<f64>,
    pub avg_loser_cents: Option<f64>,
    pub accuracy_pct: Option<f64>,
    pub total_usd: f64,
    pub pl_ratio: Option<f64>,
    pub win_loss: String,
}

pub fn week_strip(rows: &[TradeRow]) -> WeekStrip {
    let mean = |v: &[f64]| (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64);
    let wins: Vec<&TradeRow> = rows.iter().filter(|r| r.trip.pnl_usd > 0.0).collect();
    let losses: Vec<&TradeRow> = rows.iter().filter(|r| r.trip.pnl_usd < 0.0).collect();
    let usd = |v: &[&TradeRow]| mean(&v.iter().map(|r| r.trip.pnl_usd).collect::<Vec<_>>());
    let cents =
        |v: &[&TradeRow]| mean(&v.iter().map(|r| r.trip.cents_per_share).collect::<Vec<_>>());
    WeekStrip {
        trades: rows.len(),
        winners: wins.len(),
        losers: losses.len(),
        avg_winner_usd: usd(&wins),
        avg_winner_cents: cents(&wins),
        avg_loser_usd: usd(&losses),
        avg_loser_cents: cents(&losses),
        accuracy_pct: (!rows.is_empty()).then(|| 100.0 * wins.len() as f64 / rows.len() as f64),
        total_usd: rows.iter().map(|r| r.trip.pnl_usd).sum(),
        pl_ratio: match (usd(&wins), usd(&losses)) {
            (Some(w), Some(l)) if l < 0.0 => Some(w / -l),
            _ => None,
        },
        win_loss: format!("{} / {}", wins.len(), losses.len()),
    }
}

const ROW_COLS: &str = "t.id, t.strategy, t.mode, t.symbol, t.side, t.entry_at, t.exit_at, t.hold_secs, t.shares, t.entry_price, t.exit_price, t.gross_usd, t.commission_usd, t.pnl_usd, t.cents_per_share, t.entry_fill_ids, t.exit_fill_ids, t.scan_at_entry, t.time_frame, t.candle_pattern, t.notes, t.chart_picture, t.created_at, t.updated_at, COALESCE(g.grade, ''), g.stop_price";

fn ids_of(s: String) -> Vec<i64> {
    serde_json::from_str(&s).unwrap_or_default()
}

fn trade_row(r: &rusqlite::Row) -> rusqlite::Result<TradeRow> {
    let scan: String = r.get(17)?;
    let trip = RoundTrip {
        strategy: r.get(1)?,
        mode: r.get(2)?,
        symbol: r.get(3)?,
        side: r.get(4)?,
        entry_at: r.get(5)?,
        exit_at: r.get(6)?,
        hold_secs: r.get(7)?,
        shares: r.get(8)?,
        entry_price: r.get(9)?,
        exit_price: r.get(10)?,
        gross_usd: r.get(11)?,
        commission_usd: r.get(12)?,
        pnl_usd: r.get(13)?,
        cents_per_share: r.get(14)?,
    };
    let grade: String = r.get(24)?;
    let stop_price: Option<f64> = r.get(25)?;
    let r_multiple = super::journal::r_multiple(
        &trip.side,
        trip.entry_price,
        trip.shares,
        trip.pnl_usd,
        stop_price,
    );
    Ok(TradeRow {
        id: r.get(0)?,
        trip,
        entry_fill_ids: ids_of(r.get(15)?),
        exit_fill_ids: ids_of(r.get(16)?),
        scan_at_entry: (!scan.is_empty())
            .then(|| serde_json::from_str(&scan).ok())
            .flatten(),
        time_frame: r.get(18)?,
        candle_pattern: r.get(19)?,
        notes: r.get(20)?,
        chart_picture: r.get(21)?,
        grade,
        stop_price,
        r_multiple,
        created_at: r.get(22)?,
        updated_at: r.get(23)?,
    })
}

pub const FILLS_MAX: usize = 50;

impl Store {
    pub fn trade_log_fills(&self, ids: &[i64]) -> Result<Vec<LogFill>> {
        fills_on(&self.conn(), ids)
    }

    pub fn trade_fills_by_ids(
        &self,
        ids: &[i64],
    ) -> Result<std::collections::HashMap<i64, LogFill>> {
        let mut out = std::collections::HashMap::new();
        if ids.is_empty() {
            return Ok(out);
        }
        let mut uniq = ids.to_vec();
        uniq.sort_unstable();
        uniq.dedup();
        let ids_json = serde_json::to_string(&uniq)?;
        let c = self.conn();
        let mut st = c.prepare_cached(
            "SELECT id, strategy, mode, symbol, side, shares, price, commission, filled_at FROM fills WHERE id IN (SELECT value FROM json_each(?1))",
        )?;
        for row in st.query_map([&ids_json], log_fill)? {
            let f = row?;
            out.insert(f.id, f);
        }
        Ok(out)
    }

    pub fn trade_fills_taken_back_by_ids(
        &self,
        ids: &[i64],
    ) -> Result<std::collections::HashMap<i64, Vec<(String, LogFill)>>> {
        let mut out: std::collections::HashMap<i64, Vec<(String, LogFill)>> =
            std::collections::HashMap::new();
        if ids.is_empty() {
            return Ok(out);
        }
        let mut uniq = ids.to_vec();
        uniq.sort_unstable();
        uniq.dedup();
        let ids_json = serde_json::to_string(&uniq)?;
        let c = self.conn();
        let mut st = c.prepare_cached(
            "SELECT fill_id, strategy, mode, symbol, side, shares, price, commission, filled_at, taken_back_at \
             FROM fills_taken_back WHERE fill_id IN (SELECT value FROM json_each(?1)) ORDER BY id ASC",
        )?;
        let rows = st.query_map([&ids_json], |r| Ok((r.get::<_, String>(9)?, log_fill(r)?)))?;
        for row in rows {
            let (taken_back_at, f) = row?;
            out.entry(f.id).or_default().push((taken_back_at, f));
        }
        Ok(out)
    }

    pub fn trade_log_add(
        &self,
        entry_ids: &[i64],
        exit_ids: &[i64],
        scan_at_entry: Option<&serde_json::Value>,
        by: &str,
    ) -> Result<i64> {
        if entry_ids.len() > FILLS_MAX || exit_ids.len() > FILLS_MAX {
            bail!("at most {FILLS_MAX} fills a side");
        }
        let mut c = self.conn();
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let trade_id = trade_log_add_in(&tx, entry_ids, exit_ids, scan_at_entry, by)?;
        tx.commit()?;
        Ok(trade_id)
    }

    pub fn trade_log_edit(&self, id: i64, p: &TradePicks) -> Result<bool> {
        picks_ok(p)?;
        let n = self.conn().execute(
            "UPDATE scanner_trades SET time_frame = COALESCE(?2, time_frame), candle_pattern = COALESCE(?3, candle_pattern), notes = COALESCE(?4, notes), chart_picture = COALESCE(?5, chart_picture), updated_at = ?6 WHERE id = ?1",
            params![
                id,
                p.time_frame,
                p.candle_pattern,
                p.notes,
                p.chart_picture,
                now()
            ],
        )?;
        if n == 1 && (p.grade.is_some() || p.stop_price.is_some()) {
            self.trade_grade_set(id, p.grade.as_deref(), p.stop_price)?;
        }
        Ok(n == 1)
    }

    pub fn trade_log_get(&self, id: i64) -> Result<Option<TradeRow>> {
        let c = self.conn();
        Ok(c.query_row(
            &format!(
                "SELECT {ROW_COLS} FROM scanner_trades t LEFT JOIN scanner_trade_grades g ON g.trade_id = t.id WHERE t.id = ?1"
            ),
            [id],
            trade_row,
        )
        .optional()?)
    }

    pub fn trade_log_list(
        &self,
        from: Option<&str>,
        to: Option<&str>,
        limit: usize,
    ) -> Result<Vec<TradeRow>> {
        let c = self.conn();
        let mut st = c.prepare_cached(&format!(
            "SELECT {ROW_COLS} FROM scanner_trades t LEFT JOIN scanner_trade_grades g ON g.trade_id = t.id WHERE (?1 IS NULL OR t.entry_at >= ?1) AND (?2 IS NULL OR t.entry_at < ?2) ORDER BY t.entry_at DESC, t.id DESC LIMIT ?3"
        ))?;
        let rows = st
            .query_map(
                params![from, to, i64::try_from(limit).unwrap_or(i64::MAX)],
                trade_row,
            )?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    pub fn scanner_setting(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT value FROM scanner_settings WHERE key = ?1",
                [key],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn set_scanner_setting(&self, key: &str, value: &str, by: &str) -> Result<()> {
        self.conn().execute(
            "INSERT INTO scanner_settings (key, value, by, updated_at) VALUES (?1, ?2, ?3, ?4) ON CONFLICT(key) DO UPDATE SET value = excluded.value, by = excluded.by, updated_at = excluded.updated_at",
            params![key, value, by, now()],
        )?;
        Ok(())
    }
}

pub(crate) fn trade_log_add_in(
    tx: &rusqlite::Transaction,
    entry_ids: &[i64],
    exit_ids: &[i64],
    scan_at_entry: Option<&serde_json::Value>,
    by: &str,
) -> Result<i64> {
    let mut all: Vec<i64> = entry_ids.iter().chain(exit_ids).copied().collect();
    all.sort();
    if all.windows(2).any(|w| w[0] == w[1]) {
        bail!("a fill is named twice");
    }
    let trip = round_trip(&fills_on(tx, entry_ids)?, &fills_on(tx, exit_ids)?)?;
    for id in &all {
        let used: Option<i64> = tx
            .query_row(
                "SELECT trade_id FROM scanner_trade_fills WHERE fill_id = ?1",
                [id],
                |r| r.get(0),
            )
            .optional()?;
        if used.is_some() {
            bail!("fill {id} is already in the trade log");
        }
    }
    let t = now();
    tx.execute(
        "INSERT INTO scanner_trades (strategy, mode, symbol, side, entry_fill_ids, exit_fill_ids, entry_at, exit_at, hold_secs, shares, entry_price, exit_price, gross_usd, commission_usd, pnl_usd, cents_per_share, scan_at_entry, created_by, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?19)",
        params![
            trip.strategy,
            trip.mode,
            trip.symbol,
            trip.side,
            serde_json::to_string(entry_ids)?,
            serde_json::to_string(exit_ids)?,
            trip.entry_at,
            trip.exit_at,
            trip.hold_secs,
            trip.shares,
            trip.entry_price,
            trip.exit_price,
            trip.gross_usd,
            trip.commission_usd,
            trip.pnl_usd,
            trip.cents_per_share,
            scan_at_entry.map(|v| v.to_string()).unwrap_or_default(),
            by,
            t,
        ],
    )?;
    let trade_id = tx.last_insert_rowid();
    for id in &all {
        tx.execute(
            "INSERT INTO scanner_trade_fills (fill_id, trade_id) VALUES (?1, ?2)",
            params![id, trade_id],
        )
        .map_err(|_| anyhow::anyhow!("fill {id} is already in the trade log"))?;
    }
    Ok(trade_id)
}

fn log_fill(r: &rusqlite::Row) -> rusqlite::Result<LogFill> {
    Ok(LogFill {
        id: r.get(0)?,
        strategy: r.get(1)?,
        mode: r.get(2)?,
        symbol: r.get(3)?,
        side: r.get(4)?,
        shares: r.get(5)?,
        price: r.get(6)?,
        commission: r.get(7)?,
        filled_at: r.get(8)?,
    })
}

pub(crate) fn fills_on(c: &Connection, ids: &[i64]) -> Result<Vec<LogFill>> {
    let mut st = c.prepare_cached(
        "SELECT id, strategy, mode, symbol, side, shares, price, commission, filled_at FROM fills WHERE id = ?1",
    )?;
    let mut out = vec![];
    for id in ids {
        let f = st.query_row([id], log_fill).optional()?;
        match f {
            Some(f) => out.push(f),
            None => bail!("no fill {id}"),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fill(id: i64, side: &str, shares: f64, price: f64, at: &str) -> LogFill {
        LogFill {
            id,
            strategy: "me".into(),
            mode: "paper".into(),
            symbol: "ABCD".into(),
            side: side.into(),
            shares,
            price,
            commission: 1.0,
            filled_at: at.into(),
        }
    }

    #[test]
    fn a_round_trip_is_worked_out_from_its_fills() {
        let e = [
            fill(1, "BUY", 100.0, 6.40, "2026-12-01T12:42:00.000Z"),
            fill(2, "BUY", 100.0, 6.44, "2026-12-01T12:42:05.000Z"),
        ];
        let x = [fill(3, "SELL", 200.0, 6.84, "2026-12-01T12:45:10.000Z")];
        let t = round_trip(&e, &x).unwrap();
        assert_eq!(t.side, "long");
        assert!((t.entry_price - 6.42).abs() < 1e-9);
        assert!((t.cents_per_share - 42.0).abs() < 1e-6);
        assert!((t.gross_usd - 84.0).abs() < 1e-6);
        assert!((t.pnl_usd - 81.0).abs() < 1e-6);
        assert_eq!(t.hold_secs, Some(190));
        let s = round_trip(
            &[fill(4, "SELL", 10.0, 5.0, "2026-12-01T13:00:00Z")],
            &[fill(5, "BUY", 10.0, 4.5, "2026-12-01T13:01:00Z")],
        )
        .unwrap();
        assert_eq!(s.side, "short");
        assert!((s.cents_per_share - 50.0).abs() < 1e-6);
    }

    #[test]
    fn what_is_not_one_round_trip_is_refused() {
        let b = fill(1, "BUY", 100.0, 6.0, "2026-12-01T12:00:00Z");
        let s = fill(2, "SELL", 50.0, 6.5, "2026-12-01T12:05:00Z");
        assert!(round_trip(std::slice::from_ref(&b), std::slice::from_ref(&s)).is_err());
        assert!(round_trip(std::slice::from_ref(&b), &[]).is_err());
        assert!(round_trip(std::slice::from_ref(&b), std::slice::from_ref(&b)).is_err());
        let mut other = s.clone();
        other.shares = 100.0;
        other.symbol = "WXYZ".into();
        assert!(round_trip(&[b], &[other]).is_err());
    }

    #[test]
    fn the_weekly_strip() {
        let row = |pnl: f64, cents: f64| {
            let mut t = round_trip(
                &[fill(1, "BUY", 1.0, 1.0, "2026-12-01T12:00:00Z")],
                &[fill(2, "SELL", 1.0, 1.0, "2026-12-01T12:01:00Z")],
            )
            .unwrap();
            t.pnl_usd = pnl;
            t.cents_per_share = cents;
            TradeRow {
                id: 1,
                trip: t,
                entry_fill_ids: vec![1],
                exit_fill_ids: vec![2],
                scan_at_entry: None,
                time_frame: String::new(),
                candle_pattern: String::new(),
                notes: String::new(),
                chart_picture: String::new(),
                grade: String::new(),
                stop_price: None,
                r_multiple: None,
                created_at: String::new(),
                updated_at: String::new(),
            }
        };
        let w = week_strip(&[row(84.0, 42.0), row(58.0, 20.0), row(-38.0, -17.0)]);
        assert_eq!((w.trades, w.winners, w.losers), (3, 2, 1));
        assert_eq!(w.avg_winner_usd, Some(71.0));
        assert_eq!(w.avg_winner_cents, Some(31.0));
        assert_eq!(w.avg_loser_usd, Some(-38.0));
        assert_eq!(w.avg_loser_cents, Some(-17.0));
        assert!((w.accuracy_pct.unwrap() - 66.666).abs() < 0.01);
        assert_eq!(w.total_usd, 104.0);
        assert_eq!(w.pl_ratio, Some(71.0 / 38.0));
        assert_eq!(w.win_loss, "2 / 1");
        let only_wins = week_strip(&[row(84.0, 42.0)]);
        assert_eq!(
            (only_wins.pl_ratio, only_wins.win_loss.as_str()),
            (None, "1 / 0")
        );
        let none = week_strip(&[]);
        assert_eq!((none.accuracy_pct, none.avg_winner_usd), (None, None));
    }

    fn store() -> (tempfile::TempDir, Store) {
        let d = tempfile::tempdir().unwrap();
        let s = Store::open(&d.path().join("station.db")).unwrap();
        (d, s)
    }

    fn add_fill(s: &Store, exec: &str, side: &str, shares: f64, price: f64, at: &str) -> i64 {
        let c = s.conn();
        c.execute(
            "INSERT INTO fills (strategy, mode, version, order_ref, exec_id, symbol, side, shares, price, commission, filled_at) VALUES ('me', 'paper', 'v', 'r', ?1, 'ABCD', ?2, ?3, ?4, 1.0, ?5)",
            params![exec, side, shares, price, at],
        )
        .unwrap();
        c.last_insert_rowid()
    }

    #[test]
    fn candidate_fills_say_which_are_in_the_log_and_nothing_is_written() {
        let (_d, s) = store();
        let a = add_fill(&s, "e1", "BUY", 100.0, 6.42, "2026-12-01T12:42:00.000Z");
        let b = add_fill(&s, "e2", "SELL", 100.0, 6.84, "2026-12-01T12:45:10.000Z");
        let c = add_fill(&s, "e3", "BUY", 10.0, 5.0, "2026-12-02T12:00:00.000Z");
        let before = s.count("fills").unwrap();
        s.trade_log_add(&[a], &[b], None, "jeszie").unwrap();
        let rows = s.trade_log_candidates(10).unwrap();
        assert_eq!(rows.iter().map(|r| r.id).collect::<Vec<_>>(), vec![c, b, a]);
        assert_eq!(
            rows.iter().map(|r| r.in_log).collect::<Vec<_>>(),
            vec![false, true, true]
        );
        assert_eq!(s.trade_log_candidates(1).unwrap().len(), 1);
        assert_eq!(s.count("fills").unwrap(), before);
    }

    #[test]
    fn rows_are_kept_listed_and_edited_and_fills_are_never_written() {
        let (_d, s) = store();
        let a = add_fill(&s, "e1", "BUY", 100.0, 6.42, "2026-12-01T12:42:00.000Z");
        let b = add_fill(&s, "e2", "SELL", 100.0, 6.84, "2026-12-01T12:45:10.000Z");
        let fills_before = s
            .query_json("SELECT * FROM fills ORDER BY id", &[])
            .unwrap();
        let id = s
            .trade_log_add(&[a], &[b], Some(&serde_json::json!({"met": 5})), "jeszie")
            .unwrap();
        assert!(s.trade_log_add(&[a], &[b], None, "jeszie").is_err());
        assert!(s.trade_log_add(&[a], &[a], None, "jeszie").is_err());
        assert!(s.trade_log_add(&[999], &[b], None, "jeszie").is_err());
        let r = s.trade_log_get(id).unwrap().unwrap();
        assert_eq!(r.trip.symbol, "ABCD");
        assert!((r.trip.pnl_usd - 40.0).abs() < 1e-6);
        assert_eq!(r.scan_at_entry.unwrap()["met"], 5);
        assert!(
            s.trade_log_edit(
                id,
                &TradePicks {
                    time_frame: Some("1 min".into()),
                    candle_pattern: Some("first new high".into()),
                    ..Default::default()
                }
            )
            .unwrap()
        );
        let r = s.trade_log_get(id).unwrap().unwrap();
        assert_eq!(
            (r.time_frame.as_str(), r.candle_pattern.as_str()),
            ("1 min", "first new high")
        );
        assert!(
            s.trade_log_edit(
                id,
                &TradePicks {
                    time_frame: Some("2 min".into()),
                    ..Default::default()
                }
            )
            .is_err()
        );
        assert!(
            s.trade_log_edit(
                id,
                &TradePicks {
                    chart_picture: Some("../x.png".into()),
                    ..Default::default()
                }
            )
            .is_err()
        );
        assert!(!s.trade_log_edit(id + 1, &TradePicks::default()).unwrap());
        let list = s
            .trade_log_list(
                Some("2026-12-01T00:00:00Z"),
                Some("2026-12-02T00:00:00Z"),
                10,
            )
            .unwrap();
        assert_eq!(list.len(), 1);
        assert!(
            s.trade_log_list(Some("2026-12-02T00:00:00Z"), None, 10)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            s.query_json("SELECT * FROM fills ORDER BY id", &[])
                .unwrap(),
            fills_before
        );
    }

    #[test]
    fn a_fill_belongs_to_one_round_trip_even_when_adds_race() {
        let (_d, s) = store();
        let s = std::sync::Arc::new(s);
        let a = add_fill(&s, "e1", "BUY", 100.0, 6.42, "2026-12-01T12:42:00.000Z");
        let b = add_fill(&s, "e2", "SELL", 100.0, 6.84, "2026-12-01T12:45:10.000Z");
        let go = std::sync::Arc::new(std::sync::Barrier::new(8));
        let hands: Vec<_> = (0..8)
            .map(|_| {
                let (s, go) = (s.clone(), go.clone());
                std::thread::spawn(move || {
                    go.wait();
                    s.trade_log_add(&[a], &[b], None, "jeszie").is_ok()
                })
            })
            .collect();
        let won = hands
            .into_iter()
            .map(|h| h.join().unwrap())
            .filter(|ok| *ok)
            .count();
        assert_eq!(won, 1);
        let n: i64 = s
            .conn()
            .query_row("SELECT COUNT(*) FROM scanner_trades", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
        let c = add_fill(&s, "e3", "SELL", 100.0, 6.9, "2026-12-01T12:50:00.000Z");
        assert!(s.trade_log_add(&[a], &[c], None, "jeszie").is_err());
        let n: i64 = s
            .conn()
            .query_row("SELECT COUNT(*) FROM scanner_trades", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
        let dup = s.conn().execute(
            "INSERT INTO scanner_trade_fills (fill_id, trade_id) VALUES (?1, 99)",
            [a],
        );
        assert!(dup.is_err());
    }

    #[test]
    fn a_setting_without_a_row_is_none_and_a_write_replaces_it() {
        let (_d, s) = store();
        assert_eq!(s.scanner_setting("on").unwrap(), None);
        s.set_scanner_setting("on", "true", "jeszie").unwrap();
        s.set_scanner_setting("on", "false", "jeszie").unwrap();
        assert_eq!(s.scanner_setting("on").unwrap().as_deref(), Some("false"));
    }
}
