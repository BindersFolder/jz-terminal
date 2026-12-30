use anyhow::Result;
use chrono::{DateTime, Duration, NaiveDate, Utc};
use rusqlite::{OptionalExtension, params};
use serde::Serialize;

use super::{Store, stamp};

pub const HITS_KEEP_DAYS: i64 = 400;
pub const SNAPSHOTS_KEEP_DAYS: i64 = 14;
pub const ALERTS_MAX: usize = 200;
const FLOAT_PREFIX: &str = "float.";

#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub day: String,
    pub symbol: String,
    pub at: DateTime<Utc>,
    pub rank: Option<u32>,
    pub change_pct: Option<f64>,
    pub met: u8,
    pub is_hit: bool,
    pub shown: String,
    pub price: Option<f64>,
    pub snapshot: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewAlert {
    pub day: String,
    pub at: DateTime<Utc>,
    pub symbol: String,
    pub kind: String,
    pub price: Option<f64>,
    pub detail: String,
    pub dedupe: String,
    pub snapshot: serde_json::Value,
    pub screen_only: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CachedFloat {
    pub symbol: String,
    pub shares: Option<f64>,
    pub as_of: Option<NaiveDate>,
    pub form: String,
    pub source: String,
    pub short_interest: Option<f64>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AlertRow {
    pub id: i64,
    pub at: String,
    pub symbol: String,
    pub kind: String,
    pub price: Option<f64>,
    pub detail: String,
    pub snapshot: serde_json::Value,
    pub screen_only: bool,
}

fn alert_snapshot_screen_only(kind: &str, snap: &serde_json::Value) -> bool {
    snap["screen_only"].as_bool() == Some(true)
        || snap["source"]
            .as_str()
            .is_some_and(crate::is_screen_only_source)
        || (kind == "news"
            && (snap["news"]["screen_only"].as_bool() == Some(true)
                || snap["news"]["source"]
                    .as_str()
                    .is_some_and(crate::is_screen_only_source)))
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TradeCandidate {
    pub id: i64,
    pub strategy: String,
    pub mode: String,
    pub symbol: String,
    pub side: String,
    pub shares: f64,
    pub price: f64,
    pub filled_at: String,
    pub in_log: bool,
    pub grade: String,
    pub stop_price: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ScannerBar {
    pub symbol: String,
    pub day: String,
    pub at: DateTime<Utc>,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PriorHitDay {
    pub symbol: String,
    pub day: String,
    pub peak_price: f64,
    pub max_change_pct: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DailyOhlc {
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AuditHitRow {
    pub day: String,
    pub symbol: String,
    pub at: DateTime<Utc>,
    pub change_pct: Option<f64>,
    pub price: Option<f64>,
    pub is_hit: bool,
    pub snapshot: serde_json::Value,
}

impl Store {
    pub fn scanner_hit_add(&self, h: &Hit) -> Result<()> {
        self.conn().execute(
            "INSERT INTO scanner_hits (day, symbol, at, rank, change_pct, met, is_hit, shown, price, snapshot) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                h.day,
                h.symbol,
                stamp(h.at),
                h.rank,
                h.change_pct,
                h.met,
                h.is_hit,
                h.shown,
                h.price,
                h.snapshot.to_string()
            ],
        )?;
        Ok(())
    }

    pub fn scanner_hits_add_batch(&self, hits: &[Hit]) -> Result<usize> {
        if hits.is_empty() {
            return Ok(0);
        }
        let mut c = self.conn();
        let tx = c.transaction()?;
        let mut count = 0usize;
        {
            let mut st = tx.prepare_cached(
                "INSERT INTO scanner_hits (day, symbol, at, rank, change_pct, met, is_hit, shown, price, snapshot) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            )?;
            for h in hits {
                st.execute(params![
                    h.day,
                    h.symbol,
                    stamp(h.at),
                    h.rank,
                    h.change_pct,
                    h.met,
                    h.is_hit,
                    h.shown,
                    h.price,
                    h.snapshot.to_string()
                ])?;
                count += 1;
            }
        }
        tx.commit()?;
        Ok(count)
    }

    pub fn scanner_hit_at(
        &self,
        symbol: &str,
        at: DateTime<Utc>,
        within: Duration,
    ) -> Result<Option<serde_json::Value>> {
        let s: Option<String> = self
            .conn()
            .query_row(
                "SELECT snapshot FROM scanner_hits WHERE symbol = ?1 AND at <= ?2 AND at >= ?3 ORDER BY at DESC, id DESC LIMIT 1",
                params![symbol, stamp(at), stamp(at - within)],
                |r| r.get(0),
            )
            .optional()?;
        Ok(s.and_then(|s| serde_json::from_str(&s).ok()))
    }

    pub fn scanner_ran_before(
        &self,
        symbol: &str,
        day: &str,
        min_pct: f64,
    ) -> Result<Option<(String, f64)>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT day, MAX(change_pct) AS g FROM scanner_hits WHERE symbol = ?1 AND day < ?2 AND is_hit = 1 AND change_pct >= ?3 GROUP BY day ORDER BY g DESC, day DESC LIMIT 1",
                params![symbol, day, min_pct],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    }

    pub fn scanner_former_momo(
        &self,
        symbol: &str,
        day: &str,
        min_pct: f64,
        days: i64,
    ) -> Result<Option<(String, f64)>> {
        let Ok(d) = NaiveDate::parse_from_str(day, "%Y-%m-%d") else {
            return Ok(None);
        };
        let since = (d - Duration::days(days)).to_string();
        Ok(self
            .conn()
            .query_row(
                "SELECT day, MAX(change_pct) AS g FROM scanner_hits \
                 WHERE symbol = ?1 AND day < ?2 AND day >= ?3 AND is_hit = 1 AND change_pct >= ?4 \
                 GROUP BY day ORDER BY day DESC LIMIT 1",
                params![symbol, day, since, min_pct],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    }

    pub fn scanner_former_momo_map(
        &self,
        day: &str,
        min_pct: f64,
        days: i64,
    ) -> Result<std::collections::BTreeMap<String, (String, f64)>> {
        let mut out = std::collections::BTreeMap::new();
        let Ok(d) = NaiveDate::parse_from_str(day, "%Y-%m-%d") else {
            return Ok(out);
        };
        let since = (d - Duration::days(days)).to_string();
        let c = self.conn();
        let mut st = c.prepare_cached(
            "SELECT symbol, day, MAX(change_pct) AS g FROM scanner_hits \
             WHERE day < ?1 AND day >= ?2 AND is_hit = 1 AND change_pct >= ?3 \
             GROUP BY symbol, day ORDER BY day DESC",
        )?;
        let rows = st
            .query_map(params![day, since, min_pct], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, f64>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (sym, d, pct) in rows {
            out.entry(sym).or_insert((d, pct));
        }
        Ok(out)
    }

    pub fn scanner_hits_prune(&self, today: NaiveDate) -> Result<usize> {
        let all = (today - Duration::days(HITS_KEEP_DAYS)).to_string();
        let plain = (today - Duration::days(SNAPSHOTS_KEEP_DAYS)).to_string();
        let c = self.conn();
        c.execute(
            "DELETE FROM scanner_alert_snapshots WHERE alert_id IN (SELECT id FROM scanner_alerts WHERE day < ?1)",
            params![all],
        )?;
        c.execute("DELETE FROM scanner_alerts WHERE day < ?1", params![all])?;
        c.execute("DELETE FROM scanner_bars WHERE day < ?1", params![all])?;
        Ok(c.execute(
            "DELETE FROM scanner_hits WHERE day < ?1 OR (is_hit = 0 AND day < ?2)",
            params![all, plain],
        )?)
    }

    /// How many of the bars are new or no longer the same as the ones kept.
    pub fn scanner_bars_put(&self, bars: &[ScannerBar]) -> Result<usize> {
        self.bars_put(bars, "")
    }

    /// For candles of one exchange only: none takes the place of a candle with more trades in it.
    pub fn scanner_bars_fill(&self, bars: &[ScannerBar]) -> Result<usize> {
        self.bars_put(bars, " AND excluded.volume > volume")
    }

    fn bars_put(&self, bars: &[ScannerBar], only: &str) -> Result<usize> {
        if bars.is_empty() {
            return Ok(0);
        }
        let mut c = self.conn();
        let tx = c.transaction()?;
        let mut count = 0usize;
        {
            let mut st = tx.prepare_cached(&format!(
                "INSERT INTO scanner_bars \
                 (symbol, day, at, open, high, low, close, volume) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
                 ON CONFLICT (symbol, at) DO UPDATE SET day = excluded.day, open = excluded.open, \
                 high = excluded.high, low = excluded.low, close = excluded.close, volume = excluded.volume \
                 WHERE (day, open, high, low, close, volume) IS NOT \
                 (excluded.day, excluded.open, excluded.high, excluded.low, excluded.close, excluded.volume){only}",
            ))?;
            for b in bars {
                count += st.execute(params![
                    b.symbol,
                    b.day,
                    stamp(b.at),
                    b.open,
                    b.high,
                    b.low,
                    b.close,
                    b.volume,
                ])?;
            }
        }
        tx.commit()?;
        Ok(count)
    }

    pub fn scanner_bars_count(&self, since_day: &str) -> Result<usize> {
        Ok(self
            .conn()
            .prepare_cached("SELECT COUNT(*) FROM scanner_bars WHERE day >= ?1")?
            .query_row(params![since_day], |r| r.get(0))?)
    }

    pub fn scanner_hit_between(
        &self,
        symbol: &str,
        since_day: &str,
        before_day: &str,
    ) -> Result<bool> {
        Ok(self
            .conn()
            .prepare_cached(
                "SELECT EXISTS (SELECT 1 FROM scanner_hits \
                 WHERE symbol = ?1 AND day >= ?2 AND day < ?3 AND is_hit = 1 AND price > 0)",
            )?
            .query_row(params![symbol, since_day, before_day], |r| r.get(0))?)
    }

    /// Hands over, one at a time, the bars of each symbol's hit days.
    pub fn scanner_bars_for_prior_hit_days(
        &self,
        since_day: &str,
        before_day: &str,
        mut each: impl FnMut(ScannerBar),
    ) -> Result<()> {
        let c = self.conn();
        let mut st = c.prepare_cached(
            "SELECT b.symbol, b.day, b.at, b.open, b.high, b.low, b.close, b.volume \
             FROM scanner_bars b \
             INNER JOIN ( \
                 SELECT DISTINCT symbol, day \
                 FROM scanner_hits \
                 WHERE day >= ?1 AND day < ?2 AND is_hit = 1 AND price IS NOT NULL AND price > 0 \
             ) h ON h.symbol = b.symbol AND h.day = b.day \
             ORDER BY b.symbol ASC, b.day ASC, b.at ASC",
        )?;
        let rows = st.query_map(params![since_day, before_day], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, f64>(3)?,
                r.get::<_, f64>(4)?,
                r.get::<_, f64>(5)?,
                r.get::<_, f64>(6)?,
                r.get::<_, f64>(7)?,
            ))
        })?;
        for row in rows {
            let (symbol, day, at_s, open, high, low, close, volume) = row?;
            if let Ok(at) = DateTime::parse_from_rfc3339(&at_s) {
                each(ScannerBar {
                    symbol,
                    day,
                    at: at.with_timezone(&Utc),
                    open,
                    high,
                    low,
                    close,
                    volume,
                });
            }
        }
        Ok(())
    }

    pub fn daily_closes_since(
        &self,
        since_day: &str,
    ) -> Result<std::collections::BTreeMap<(String, String), f64>> {
        let c = self.conn();
        let mut st = c.prepare_cached("SELECT symbol, date, close FROM bars WHERE date >= ?1")?;
        let mut out = std::collections::BTreeMap::new();
        let rows = st.query_map(params![since_day], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, f64>(2)?,
            ))
        })?;
        for row in rows {
            let (sym, day, close) = row?;
            if close.is_finite() && close > 0.0 {
                out.insert((sym, day), close);
            }
        }
        Ok(out)
    }

    pub fn scanner_prior_hit_days(
        &self,
        before_day: &str,
        since_day: &str,
    ) -> Result<Vec<PriorHitDay>> {
        let c = self.conn();
        let mut st = c.prepare_cached(
            "SELECT symbol, day, MAX(price), MAX(change_pct) FROM scanner_hits \
             WHERE day >= ?1 AND day < ?2 AND price IS NOT NULL AND price > 0 \
             GROUP BY symbol, day \
             HAVING MAX(CASE WHEN is_hit = 1 THEN 1 ELSE 0 END) = 1 \
             ORDER BY symbol ASC, day ASC",
        )?;
        let rows = st.query_map(params![since_day, before_day], |r| {
            Ok(PriorHitDay {
                symbol: r.get(0)?,
                day: r.get(1)?,
                peak_price: r.get(2)?,
                max_change_pct: r.get(3)?,
            })
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    pub fn daily_ohlc_since(
        &self,
        since_day: &str,
    ) -> Result<std::collections::BTreeMap<(String, String), DailyOhlc>> {
        let c = self.conn();
        let mut st = c.prepare_cached(
            "SELECT symbol, date, open, high, low, close FROM bars WHERE date >= ?1",
        )?;
        let rows = st.query_map(params![since_day], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                DailyOhlc {
                    open: r.get(2)?,
                    high: r.get(3)?,
                    low: r.get(4)?,
                    close: r.get(5)?,
                },
            ))
        })?;
        let mut out = std::collections::BTreeMap::new();
        for row in rows {
            let (sym, day, ohlc) = row?;
            if ohlc.open.is_finite()
                && ohlc.high.is_finite()
                && ohlc.low.is_finite()
                && ohlc.close.is_finite()
                && ohlc.open > 0.0
                && ohlc.close > 0.0
            {
                out.insert((sym, day), ohlc);
            }
        }
        Ok(out)
    }

    /// Hands over one hit at a time, with its snapshot read.
    pub fn scanner_hits_since(
        &self,
        since_day: &str,
        mut each: impl FnMut(AuditHitRow),
    ) -> Result<()> {
        let c = self.conn();
        let mut st = c.prepare_cached(
            "SELECT day, symbol, at, change_pct, price, is_hit, snapshot FROM scanner_hits \
             WHERE day >= ?1 ORDER BY day ASC, symbol ASC, at ASC, id ASC",
        )?;
        let rows = st.query_map(params![since_day], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<f64>>(3)?,
                r.get::<_, Option<f64>>(4)?,
                r.get::<_, bool>(5)?,
                r.get::<_, String>(6)?,
            ))
        })?;
        for row in rows {
            let (day, symbol, at_s, change_pct, price, is_hit, snap_s) = row?;
            if let Ok(at) = DateTime::parse_from_rfc3339(&at_s) {
                each(AuditHitRow {
                    day,
                    symbol,
                    at: at.with_timezone(&Utc),
                    change_pct,
                    price,
                    is_hit,
                    snapshot: serde_json::from_str(&snap_s).unwrap_or(serde_json::json!({})),
                });
            }
        }
        Ok(())
    }

    pub fn scanner_first_hits(&self, day: &str) -> Result<Vec<(String, DateTime<Utc>)>> {
        let c = self.conn();
        let mut st = c.prepare_cached(
            "SELECT symbol, MIN(at) FROM scanner_hits WHERE day = ?1 AND is_hit = 1 \
             GROUP BY symbol ORDER BY MIN(at) ASC, symbol ASC",
        )?;
        let rows = st
            .query_map(params![day], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows
            .into_iter()
            .filter_map(|(sym, at)| {
                DateTime::parse_from_rfc3339(&at)
                    .ok()
                    .map(|t| (sym, t.with_timezone(&Utc)))
            })
            .collect())
    }

    pub fn scanner_alert_add(&self, a: &NewAlert) -> Result<bool> {
        let c = self.conn();
        let n = c.execute(
            "INSERT OR IGNORE INTO scanner_alerts (day, at, symbol, kind, price, detail, dedupe) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![a.day, stamp(a.at), a.symbol, a.kind, a.price, a.detail, a.dedupe],
        )?;
        if n == 1 {
            let screen_only = a.screen_only || alert_snapshot_screen_only(&a.kind, &a.snapshot);
            let mut snap = a.snapshot.clone();
            if screen_only {
                if let Some(obj) = snap.as_object_mut() {
                    obj.insert("screen_only".into(), serde_json::Value::Bool(true));
                } else {
                    snap = serde_json::json!({"screen_only": true});
                }
            }
            c.execute(
                "INSERT OR REPLACE INTO scanner_alert_snapshots (alert_id, snapshot) VALUES (?1, ?2)",
                params![c.last_insert_rowid(), snap.to_string()],
            )?;
        }
        Ok(n == 1)
    }

    pub fn scanner_alerts(&self, day: &str, off: &[String], limit: usize) -> Result<Vec<AlertRow>> {
        let c = self.conn();
        let mut st = c.prepare_cached(
            "SELECT a.id, a.at, a.symbol, a.kind, a.price, a.detail, COALESCE(n.snapshot, '{}') FROM scanner_alerts a LEFT JOIN scanner_alert_snapshots n ON n.alert_id = a.id WHERE a.day = ?1 ORDER BY a.at DESC, a.id DESC LIMIT ?2",
        )?;
        let rows = st
            .query_map(
                params![day, i64::try_from(limit.min(ALERTS_MAX)).unwrap_or(0)],
                |r| {
                    let kind: String = r.get(3)?;
                    let snapshot: serde_json::Value = serde_json::from_str(&r.get::<_, String>(6)?)
                        .unwrap_or_else(|_| serde_json::json!({}));
                    let screen_only = alert_snapshot_screen_only(&kind, &snapshot);
                    Ok(AlertRow {
                        id: r.get(0)?,
                        at: r.get(1)?,
                        symbol: r.get(2)?,
                        kind,
                        price: r.get(4)?,
                        detail: r.get(5)?,
                        snapshot,
                        screen_only,
                    })
                },
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows
            .into_iter()
            .filter(|a| !off.contains(&a.kind))
            .collect())
    }

    pub fn scanner_floats(&self) -> Result<Vec<(String, f64, NaiveDate)>> {
        let c = self.conn();
        let mut st =
            c.prepare_cached("SELECT key, value FROM scanner_settings WHERE key LIKE 'float.%'")?;
        let rows = st
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows
            .into_iter()
            .filter_map(|(k, v)| {
                let sym = k.strip_prefix(FLOAT_PREFIX)?.to_string();
                let v: serde_json::Value = serde_json::from_str(&v).ok()?;
                let shares = v["shares"].as_f64().filter(|s| s.is_finite() && *s > 0.0)?;
                let on = NaiveDate::parse_from_str(v["set_on"].as_str()?, "%Y-%m-%d").ok()?;
                Some((sym, shares, on))
            })
            .collect())
    }

    pub fn scanner_float_set(
        &self,
        symbol: &str,
        shares: f64,
        on: NaiveDate,
        by: &str,
    ) -> Result<()> {
        self.set_scanner_setting(
            &format!("{FLOAT_PREFIX}{symbol}"),
            &serde_json::json!({"shares": shares, "set_on": on.to_string()}).to_string(),
            by,
        )
    }

    pub fn scanner_float_cache_load(&self) -> Result<Vec<CachedFloat>> {
        let c = self.conn();
        let mut st = c.prepare_cached(
            "SELECT symbol, shares, as_of, form, source, short_interest, updated_at              FROM scanner_float_cache",
        )?;
        let rows = st
            .query_map([], |r| {
                let sym: String = r.get(0)?;
                let shares: Option<f64> = r.get(1)?;
                let as_of: Option<String> = r.get(2)?;
                let form: String = r.get(3)?;
                let source: String = r.get(4)?;
                let short_interest: Option<f64> = r.get(5)?;
                let updated_at: String = r.get(6)?;
                Ok((sym, shares, as_of, form, source, short_interest, updated_at))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows
            .into_iter()
            .filter_map(
                |(symbol, shares, as_of, form, source, short_interest, updated_at)| {
                    let updated_at = DateTime::parse_from_rfc3339(&updated_at)
                        .ok()?
                        .with_timezone(&Utc);
                    let as_of = as_of.and_then(|s| NaiveDate::parse_from_str(&s, "%Y-%m-%d").ok());
                    Some(CachedFloat {
                        symbol,
                        shares: shares.filter(|x| x.is_finite() && *x > 0.0),
                        as_of,
                        form,
                        source,
                        short_interest: short_interest.filter(|x| x.is_finite() && *x > 0.0),
                        updated_at,
                    })
                },
            )
            .collect())
    }

    pub fn scanner_float_cache_save(&self, row: &CachedFloat) -> Result<()> {
        let sym = row.symbol.trim().to_ascii_uppercase();
        if sym.is_empty() {
            return Ok(());
        }
        let as_of = row.as_of.map(|d| d.to_string());
        self.conn().execute(
            "INSERT INTO scanner_float_cache (symbol, shares, as_of, form, source, short_interest, updated_at)              VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)              ON CONFLICT(symbol) DO UPDATE SET                 shares = COALESCE(?2, scanner_float_cache.shares),                 as_of = COALESCE(?3, scanner_float_cache.as_of),                 form = CASE WHEN ?2 IS NOT NULL THEN ?4 ELSE scanner_float_cache.form END,                 source = CASE WHEN ?2 IS NOT NULL THEN ?5 ELSE scanner_float_cache.source END,                 short_interest = COALESCE(?6, scanner_float_cache.short_interest),                 updated_at = ?7",
            params![
                sym,
                row.shares.filter(|x| x.is_finite() && *x > 0.0),
                as_of,
                row.form,
                row.source,
                row.short_interest.filter(|x| x.is_finite() && *x > 0.0),
                row.updated_at.to_rfc3339(),
            ],
        )?;
        Ok(())
    }

    pub fn scanner_float_clear(&self, symbol: &str) -> Result<bool> {
        let n = self.conn().execute(
            "DELETE FROM scanner_settings WHERE key = ?1",
            [format!("{FLOAT_PREFIX}{symbol}")],
        )?;
        Ok(n == 1)
    }

    pub fn trade_log_candidates(&self, limit: usize) -> Result<Vec<TradeCandidate>> {
        let c = self.conn();
        let mut st = c.prepare_cached(
            "SELECT f.id, f.strategy, f.mode, f.symbol, f.side, f.shares, f.price, f.filled_at, (t.fill_id IS NOT NULL), COALESCE(g.grade, ''), g.stop_price FROM fills f LEFT JOIN scanner_trade_fills t ON t.fill_id = f.id LEFT JOIN scanner_entry_grades g ON g.fill_id = f.id ORDER BY f.filled_at DESC, f.id DESC LIMIT ?1",
        )?;
        let rows = st
            .query_map([i64::try_from(limit).unwrap_or(i64::MAX)], |r| {
                Ok(TradeCandidate {
                    id: r.get(0)?,
                    strategy: r.get(1)?,
                    mode: r.get(2)?,
                    symbol: r.get(3)?,
                    side: r.get(4)?,
                    shares: r.get(5)?,
                    price: r.get(6)?,
                    filled_at: r.get(7)?,
                    in_log: r.get(8)?,
                    grade: r.get(9)?,
                    stop_price: r.get(10)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    pub fn scanner_alerts_off(&self) -> Vec<String> {
        self.scanner_setting("alerts_off")
            .ok()
            .flatten()
            .map(|v| {
                v.split(',')
                    .filter(|s| !s.is_empty())
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    fn hit(day: &str, at: &str, pct: f64) -> Hit {
        Hit {
            day: day.into(),
            symbol: "ABCD".into(),
            at: t(at),
            rank: Some(1),
            change_pct: Some(pct),
            met: 5,
            is_hit: true,
            shown: "5 / 5".into(),
            price: Some(6.4),
            snapshot: serde_json::json!({"shown": "5 / 5", "pct": pct}),
        }
    }

    #[test]
    fn a_hit_is_found_at_the_entry_and_ran_before_reads_earlier_days() {
        let s = Store::open_in_memory().unwrap();
        s.scanner_hit_add(&hit("2026-08-10", "2026-08-10T12:00:00Z", 112.0))
            .unwrap();
        s.scanner_hit_add(&hit("2026-12-04", "2026-12-04T12:00:00Z", 20.0))
            .unwrap();
        s.scanner_hit_add(&hit("2026-12-04", "2026-12-04T12:05:00Z", 38.0))
            .unwrap();
        let got = s
            .scanner_hit_at("ABCD", t("2026-12-04T12:06:00Z"), Duration::minutes(15))
            .unwrap()
            .unwrap();
        assert_eq!(got["pct"], 38.0);
        assert!(
            s.scanner_hit_at("ABCD", t("2026-12-04T12:30:00Z"), Duration::minutes(15))
                .unwrap()
                .is_none()
        );
        assert!(
            s.scanner_hit_at("ABCD", t("2026-12-04T11:59:00Z"), Duration::minutes(15))
                .unwrap()
                .is_none(),
            "a hit after the entry is not the scan at entry"
        );
        let r = s
            .scanner_ran_before("ABCD", "2026-12-04", 50.0)
            .unwrap()
            .unwrap();
        assert_eq!(r, ("2026-08-10".to_string(), 112.0));
        assert!(
            s.scanner_ran_before("ABCD", "2026-12-04", 200.0)
                .unwrap()
                .is_none()
        );
        assert!(
            s.scanner_ran_before("ABCD", "2026-08-10", 50.0)
                .unwrap()
                .is_none(),
            "the day itself is not before"
        );
        let mut plain = hit("2026-12-04", "2026-12-04T12:10:00Z", 3.0);
        plain.is_hit = false;
        s.scanner_hit_add(&plain).unwrap();
        let n = s
            .scanner_hits_prune(NaiveDate::from_ymd_opt(2026, 12, 19).unwrap())
            .unwrap();
        assert_eq!(n, 1);
        let n = s
            .scanner_hits_prune(NaiveDate::from_ymd_opt(2030, 1, 1).unwrap())
            .unwrap();
        assert_eq!(n, 3);
    }

    #[test]
    fn the_same_alert_event_is_one_row_and_off_kinds_are_left_out() {
        let s = Store::open_in_memory().unwrap();
        let a = |kind: &str, dedupe: &str| NewAlert {
            day: "2026-12-04".into(),
            at: t("2026-12-04T12:00:00Z"),
            symbol: "ABCD".into(),
            kind: kind.into(),
            price: Some(6.4),
            detail: String::new(),
            dedupe: dedupe.into(),
            snapshot: serde_json::json!({"volume": 120000.0}),
            screen_only: false,
        };
        assert!(s.scanner_alert_add(&a("new_high", "m1")).unwrap());
        assert!(!s.scanner_alert_add(&a("new_high", "m1")).unwrap());
        assert!(s.scanner_alert_add(&a("new_high", "m2")).unwrap());
        assert!(s.scanner_alert_add(&a("news", "n1")).unwrap());
        assert_eq!(s.scanner_alerts("2026-12-04", &[], 50).unwrap().len(), 3);
        assert_eq!(
            s.scanner_alerts("2026-12-04", &[], 1).unwrap()[0].snapshot["volume"],
            120000.0
        );
        let off = vec!["news".to_string()];
        assert_eq!(s.scanner_alerts("2026-12-04", &off, 50).unwrap().len(), 2);
        assert!(s.scanner_alerts("2026-12-05", &[], 50).unwrap().is_empty());
    }

    #[test]
    fn screen_only_flag_and_source_round_trip_on_scanner_alerts() {
        let s = Store::open_in_memory().unwrap();
        s.scanner_alert_add(&NewAlert {
            day: "2026-12-07".into(),
            at: t("2026-12-07T13:00:00Z"),
            symbol: "ALPA".into(),
            kind: "news".into(),
            price: Some(4.5),
            detail: "custom display text without suffix".into(),
            dedupe: "n_alp".into(),
            snapshot: serde_json::json!({}),
            screen_only: true,
        })
        .unwrap();
        s.scanner_alert_add(&NewAlert {
            day: "2026-12-07".into(),
            at: t("2026-12-07T13:01:00Z"),
            symbol: "MIXC".into(),
            kind: "news".into(),
            price: Some(5.0),
            detail: "mixed case source".into(),
            dedupe: "n_mix".into(),
            snapshot: serde_json::json!({"news": {"state": "found", "source": "Alpaca"}}),
            screen_only: false,
        })
        .unwrap();
        s.scanner_alert_add(&NewAlert {
            day: "2026-12-07".into(),
            at: t("2026-12-07T13:02:00Z"),
            symbol: "SECO".into(),
            kind: "news".into(),
            price: Some(6.0),
            detail: "Headline ending with (ALPACA)".into(),
            dedupe: "n_sec".into(),
            snapshot: serde_json::json!({"news": {"state": "found", "source": "SEC"}}),
            screen_only: false,
        })
        .unwrap();

        let rows = s.scanner_alerts("2026-12-07", &[], 20).unwrap();
        assert_eq!(rows.len(), 3);
        let by_sym = |sym: &str| rows.iter().find(|r| r.symbol == sym).unwrap();
        assert!(by_sym("ALPA").screen_only);
        assert!(by_sym("MIXC").screen_only);
        assert!(!by_sym("SECO").screen_only);
    }

    #[test]
    fn the_prune_takes_old_alerts_and_their_snapshots_and_keeps_recent_ones() {
        let s = Store::open_in_memory().unwrap();
        let a = |day: &str, dedupe: &str| NewAlert {
            day: day.into(),
            at: t("2026-12-04T12:00:00Z"),
            symbol: "ABCD".into(),
            kind: "news".into(),
            price: None,
            detail: String::new(),
            dedupe: dedupe.into(),
            snapshot: serde_json::json!({"v": 1}),
            screen_only: false,
        };
        s.scanner_alert_add(&a("2025-01-01", "old")).unwrap();
        s.scanner_alert_add(&a("2026-12-01", "new")).unwrap();
        s.scanner_hits_prune(NaiveDate::from_ymd_opt(2026, 12, 4).unwrap())
            .unwrap();
        assert!(s.scanner_alerts("2025-01-01", &[], 50).unwrap().is_empty());
        assert_eq!(s.scanner_alerts("2026-12-01", &[], 50).unwrap().len(), 1);
        let n: i64 = s
            .conn()
            .query_row("SELECT COUNT(*) FROM scanner_alert_snapshots", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(n, 1, "the old alert's snapshot goes with it");
    }

    #[test]
    fn a_float_of_yours_is_kept_per_symbol_and_can_be_taken_away() {
        let s = Store::open_in_memory().unwrap();
        let d = NaiveDate::from_ymd_opt(2026, 12, 4).unwrap();
        s.scanner_float_set("ABCD", 8.1e6, d, "jeszie").unwrap();
        s.scanner_float_set("ABCD", 7.0e6, d, "jeszie").unwrap();
        s.scanner_float_set("WXYZ", 2.0e7, d, "jeszie").unwrap();
        let mut f = s.scanner_floats().unwrap();
        f.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(f.len(), 2);
        assert_eq!(f[0], ("ABCD".to_string(), 7.0e6, d));
        assert!(s.scanner_float_clear("ABCD").unwrap());
        assert!(!s.scanner_float_clear("ABCD").unwrap());
        assert_eq!(s.scanner_floats().unwrap().len(), 1);
        s.set_scanner_setting("float.BAD", "not json", "x").unwrap();
        assert_eq!(
            s.scanner_floats().unwrap().len(),
            1,
            "an unreadable row is left out"
        );
    }

    #[test]
    fn the_alert_kinds_switched_off_are_read_back() {
        let s = Store::open_in_memory().unwrap();
        assert!(s.scanner_alerts_off().is_empty());
        s.set_scanner_setting("alerts_off", "news,halt", "jeszie")
            .unwrap();
        assert_eq!(s.scanner_alerts_off(), vec!["news", "halt"]);
        s.set_scanner_setting("alerts_off", "", "jeszie").unwrap();
        assert!(s.scanner_alerts_off().is_empty());
    }

    #[test]
    fn former_momo_finds_runs_within_window_only() {
        let s = Store::open_in_memory().unwrap();
        let add = |sym: &str, day: &str, pct: f64| {
            s.scanner_hit_add(&Hit {
                day: day.into(),
                symbol: sym.into(),
                at: t(&format!("{day}T14:00:00Z")),
                rank: Some(1),
                change_pct: Some(pct),
                met: 4,
                is_hit: true,
                shown: "4 / 5".into(),
                price: Some(5.0),
                snapshot: serde_json::json!({}),
            })
            .unwrap();
        };
        add("RECENT", "2026-12-01", 34.0);
        add("STALE", "2026-11-10", 80.0);
        add("SMALL", "2026-12-02", 29.0);
        assert_eq!(
            s.scanner_former_momo("RECENT", "2026-12-07", 30.0, 14)
                .unwrap(),
            Some(("2026-12-01".into(), 34.0))
        );
        assert_eq!(
            s.scanner_former_momo("STALE", "2026-12-07", 30.0, 14)
                .unwrap(),
            None
        );
        assert_eq!(
            s.scanner_former_momo("SMALL", "2026-12-07", 30.0, 14)
                .unwrap(),
            None
        );
        let map = s.scanner_former_momo_map("2026-12-07", 30.0, 14).unwrap();
        assert_eq!(map.len(), 1);
        assert_eq!(map.get("RECENT"), Some(&("2026-12-01".into(), 34.0)));
    }

    #[test]
    fn first_hits_of_a_day_skip_near_misses() {
        let s = Store::open_in_memory().unwrap();
        let mut h = hit("2026-12-04", "2026-12-04T15:00:00Z", 20.0);
        h.is_hit = false;
        s.scanner_hit_add(&h).unwrap();
        s.scanner_hit_add(&hit("2026-12-04", "2026-12-04T15:10:00Z", 20.0))
            .unwrap();
        s.scanner_hit_add(&hit("2026-12-04", "2026-12-04T15:20:00Z", 25.0))
            .unwrap();
        assert_eq!(
            s.scanner_first_hits("2026-12-04").unwrap(),
            vec![("ABCD".to_string(), t("2026-12-04T15:10:00Z"))]
        );
        assert!(s.scanner_first_hits("2026-12-05").unwrap().is_empty());
    }

    #[test]
    fn history_queries_ignore_near_misses() {
        let s = Store::open_in_memory().unwrap();
        s.scanner_hit_add(&Hit {
            day: "2026-12-01".into(),
            symbol: "NEAR".into(),
            at: t("2026-12-01T14:00:00Z"),
            rank: Some(1),
            change_pct: Some(60.0),
            met: 3,
            is_hit: false,
            shown: "3 / 5".into(),
            price: Some(5.0),
            snapshot: serde_json::json!({}),
        })
        .unwrap();
        assert_eq!(
            s.scanner_former_momo("NEAR", "2026-12-07", 30.0, 14)
                .unwrap(),
            None
        );
        assert_eq!(
            s.scanner_ran_before("NEAR", "2026-12-07", 30.0).unwrap(),
            None
        );
        assert!(
            s.scanner_former_momo_map("2026-12-07", 30.0, 14)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn migration_38_creates_only_scanner_bars() {
        let sql = crate::MIGRATIONS.iter().find(|(v, _)| *v == 38).unwrap().1;
        let low = sql.to_ascii_lowercase();
        assert!(low.contains("create table if not exists scanner_bars"));
        assert!(!low.contains("alter table"));
        assert!(!low.contains("drop "));
        let s = Store::open_in_memory().unwrap();
        let top = crate::MIGRATIONS.iter().map(|(v, _)| *v).max().unwrap();
        assert_eq!(s.schema_version().unwrap(), top);
    }

    #[test]
    fn scanner_bars_round_trip_prune_and_hits_since() {
        let s = Store::open_in_memory().unwrap();
        let bars = vec![
            ScannerBar {
                symbol: "ABCD".into(),
                day: "2025-01-01".into(),
                at: t("2025-01-01T14:30:00Z"),
                open: 4.0,
                high: 4.5,
                low: 3.9,
                close: 4.4,
                volume: 1000.0,
            },
            ScannerBar {
                symbol: "ABCD".into(),
                day: "2026-12-07".into(),
                at: t("2026-12-07T14:35:00Z"),
                open: 5.0,
                high: 5.5,
                low: 4.9,
                close: 5.4,
                volume: 2000.0,
            },
        ];
        assert_eq!(s.scanner_bars_put(&bars).unwrap(), 2);
        assert_eq!(s.scanner_bars_count("2026-01-01").unwrap(), 1);
        assert_eq!(s.scanner_bars_count("2000-01-01").unwrap(), 2);
        s.scanner_hits_prune(NaiveDate::from_ymd_opt(2026, 12, 8).unwrap())
            .unwrap();
        let all = s.scanner_bars_count("2000-01-01").unwrap();
        assert_eq!(all, 1, "old scanner_bars pruned");

        s.scanner_hit_add(&Hit {
            day: "2026-12-07".into(),
            symbol: "ABCD".into(),
            at: t("2026-12-07T14:30:00Z"),
            rank: Some(1),
            change_pct: Some(25.0),
            met: 5,
            is_hit: true,
            shown: "5 / 5".into(),
            price: Some(5.0),
            snapshot: serde_json::json!({"relvol": 8.0}),
        })
        .unwrap();
        let mut hits = vec![];
        s.scanner_hits_since("2026-12-01", |h| hits.push(h))
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].snapshot["relvol"], 8.0);
    }

    #[test]
    fn saving_the_same_bars_again_changes_nothing_and_a_corrected_one_counts_once() {
        let s = Store::open_in_memory().unwrap();
        let bar = |at: &str, close: f64| ScannerBar {
            symbol: "ABCD".into(),
            day: "2026-12-04".into(),
            at: t(at),
            open: 5.0,
            high: 5.5,
            low: 4.9,
            close,
            volume: 1000.0,
        };
        let mut bars = vec![
            bar("2026-12-04T15:00:00Z", 5.1),
            bar("2026-12-04T15:05:00Z", 5.2),
        ];
        assert_eq!(s.scanner_bars_put(&bars).unwrap(), 2);
        assert_eq!(s.scanner_bars_put(&bars).unwrap(), 0);
        bars[1].close = 5.3;
        bars.push(bar("2026-12-04T15:10:00Z", 5.4));
        assert_eq!(s.scanner_bars_put(&bars).unwrap(), 2);
        let c = s.conn();
        let mut st = c
            .prepare("SELECT close FROM scanner_bars ORDER BY at")
            .unwrap();
        let kept = st.query_map([], |r| r.get::<_, f64>(0)).unwrap();
        assert_eq!(
            kept.collect::<rusqlite::Result<Vec<_>>>().unwrap(),
            [5.1, 5.3, 5.4]
        );
    }

    #[test]
    fn prior_hit_days_and_daily_ohlc_queries_aggregate_existing_tables() {
        let s = Store::open_in_memory().unwrap();
        s.scanner_hit_add(&Hit {
            day: "2026-12-04".into(),
            symbol: "FADE".into(),
            at: t("2026-12-04T15:00:00Z"),
            rank: Some(1),
            change_pct: Some(55.0),
            met: 5,
            is_hit: true,
            shown: "5 / 5".into(),
            price: Some(10.0),
            snapshot: serde_json::json!({}),
        })
        .unwrap();
        s.scanner_hit_add(&Hit {
            day: "2026-12-04".into(),
            symbol: "FADE".into(),
            at: t("2026-12-04T16:30:00Z"),
            rank: Some(1),
            change_pct: Some(110.0),
            met: 4,
            is_hit: false,
            shown: "4 / 5".into(),
            price: Some(14.5),
            snapshot: serde_json::json!({}),
        })
        .unwrap();
        s.scanner_hit_add(&Hit {
            day: "2026-12-03".into(),
            symbol: "NOHIT".into(),
            at: t("2026-12-03T15:00:00Z"),
            rank: Some(2),
            change_pct: Some(8.0),
            met: 2,
            is_hit: false,
            shown: "2 / 5".into(),
            price: Some(9.0),
            snapshot: serde_json::json!({}),
        })
        .unwrap();
        s.scanner_hit_add(&Hit {
            day: "2026-12-07".into(),
            symbol: "FADE".into(),
            at: t("2026-12-07T15:00:00Z"),
            rank: Some(1),
            change_pct: Some(20.0),
            met: 4,
            is_hit: true,
            shown: "4 / 5".into(),
            price: Some(8.0),
            snapshot: serde_json::json!({}),
        })
        .unwrap();
        s.replace_bars(
            "FADE",
            &[station_core::Bar {
                date: "2026-12-07".parse().unwrap(),
                open: 6.5,
                high: 7.0,
                low: 6.0,
                close: 6.2,
                volume: 500_000.0,
            }],
        )
        .unwrap();
        let priors = s
            .scanner_prior_hit_days("2026-12-07", "2026-11-01")
            .unwrap();
        assert_eq!(priors.len(), 1);
        assert_eq!(priors[0].symbol, "FADE");
        assert_eq!(priors[0].day, "2026-12-04");
        assert_eq!(priors[0].peak_price, 14.5);
        assert_eq!(priors[0].max_change_pct, Some(110.0));

        let ohlc = s.daily_ohlc_since("2026-12-01").unwrap();
        let row = ohlc.get(&("FADE".into(), "2026-12-07".into())).unwrap();
        assert_eq!(row.open, 6.5);
        assert_eq!(row.close, 6.2);
    }

    #[test]
    fn batch_hits_and_prior_hit_bars_filter_to_hit_days_before_today() {
        let s = Store::open_in_memory().unwrap();
        let t = |x: &str| DateTime::parse_from_rfc3339(x).unwrap().with_timezone(&Utc);
        let mk_hit = |day: &str, sym: &str, at: &str, is_hit: bool, price: Option<f64>| Hit {
            day: day.into(),
            symbol: sym.into(),
            at: t(at),
            rank: Some(1),
            change_pct: Some(35.0),
            met: if is_hit { 5 } else { 2 },
            is_hit,
            shown: "5 / 5".into(),
            price,
            snapshot: serde_json::json!({}),
        };
        assert_eq!(s.scanner_hits_add_batch(&[]).unwrap(), 0);
        let inserted = s
            .scanner_hits_add_batch(&[
                mk_hit("2026-12-01", "AAA", "2026-12-01T15:00:00Z", true, Some(5.0)),
                mk_hit(
                    "2026-12-02",
                    "AAA",
                    "2026-12-02T15:00:00Z",
                    false,
                    Some(5.5),
                ),
                mk_hit("2026-12-03", "AAA", "2026-12-03T15:00:00Z", true, Some(6.0)),
            ])
            .unwrap();
        assert_eq!(inserted, 3);
        let mk_bar = |sym: &str, day: &str, at: &str| ScannerBar {
            symbol: sym.into(),
            day: day.into(),
            at: t(at),
            open: 5.0,
            high: 5.5,
            low: 4.9,
            close: 5.4,
            volume: 1000.0,
        };
        s.scanner_bars_put(&[
            mk_bar("AAA", "2026-12-01", "2026-12-01T21:00:00Z"),
            mk_bar("AAA", "2026-12-02", "2026-12-02T21:00:00Z"),
            mk_bar("AAA", "2026-12-03", "2026-12-03T21:00:00Z"),
            mk_bar("BBB", "2026-12-01", "2026-12-01T21:00:00Z"),
        ])
        .unwrap();
        let mut bars = vec![];
        s.scanner_bars_for_prior_hit_days("2026-11-01", "2026-12-03", |b| bars.push(b))
            .unwrap();
        assert_eq!(bars.len(), 1);
        assert_eq!(bars[0].symbol, "AAA");
        assert_eq!(bars[0].day, "2026-12-01");
    }

    #[test]
    fn cached_floats_and_short_interest_persist_and_merge() {
        let s = Store::open_in_memory().unwrap();
        let d = NaiveDate::from_ymd_opt(2026, 12, 20).unwrap();
        let now = t("2026-12-28T15:00:00Z");
        s.scanner_float_cache_save(&CachedFloat {
            symbol: "BODI".into(),
            shares: Some(3_200_000.0),
            as_of: Some(d),
            form: "10-Q".into(),
            source: "SEC".into(),
            short_interest: None,
            updated_at: now,
        })
        .unwrap();
        s.scanner_float_cache_save(&CachedFloat {
            symbol: "bodi".into(),
            shares: None,
            as_of: None,
            form: String::new(),
            source: "Schwab".into(),
            short_interest: Some(450_000.0),
            updated_at: now,
        })
        .unwrap();
        let loaded = s.scanner_float_cache_load().unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].symbol, "BODI");
        assert_eq!(loaded[0].shares, Some(3_200_000.0));
        assert_eq!(loaded[0].short_interest, Some(450_000.0));
        assert_eq!(loaded[0].source, "SEC");
    }
}
