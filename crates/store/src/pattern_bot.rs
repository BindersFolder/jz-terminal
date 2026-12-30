use anyhow::Result;
use chrono::{DateTime, Utc};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::{Store, now};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PatternBotConfig {
    pub enabled: bool,
    pub scanners: Vec<String>,
    pub patterns: Vec<String>,
    pub timeframe: String,
    pub brokers: Vec<String>,
    pub size_dollars: f64,
    pub stop_mode: String,
    pub stop_pct: f64,
    pub target_r: f64,
    pub max_open: usize,
    pub daily_loss_dollars: f64,
    pub updated_at: String,
}

impl Default for PatternBotConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            scanners: vec![
                "five_pillars".into(),
                "top_gainers".into(),
                "outside_pillars".into(),
            ],
            patterns: vec![
                "pullback_bull_flag".into(),
                "hammer".into(),
                "inside_bar_break".into(),
                "bullish_engulfing".into(),
            ],
            timeframe: "5m".into(),
            brokers: vec!["wb".into(), "alp".into()],
            size_dollars: 500.0,
            stop_mode: "pattern_low".into(),
            stop_pct: 3.0,
            target_r: 2.0,
            max_open: 3,
            daily_loss_dollars: 200.0,
            updated_at: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PatternBotTrade {
    pub id: i64,
    pub day: String,
    pub symbol: String,
    pub scanner: String,
    pub pattern: String,
    pub timeframe: String,
    pub broker_tag: String,
    pub status: String,
    pub shares: i64,
    pub entry_price: f64,
    pub stop_price: f64,
    pub target_price: f64,
    pub exit_price: Option<f64>,
    pub exit_reason: Option<String>,
    pub pnl_dollars: Option<f64>,
    pub r_multiple: Option<f64>,
    pub mfe_pct: f64,
    pub mae_pct: f64,
    pub opened_at: DateTime<Utc>,
    pub closed_at: Option<DateTime<Utc>>,
    pub bar_at_secs: i64,
}

#[derive(Debug, Clone)]
pub struct ClosePatternTrade<'a> {
    pub id: i64,
    pub status: &'a str,
    pub exit_price: f64,
    pub exit_reason: &'a str,
    pub pnl_dollars: f64,
    pub r_multiple: f64,
    pub mfe_pct: f64,
    pub mae_pct: f64,
    pub closed_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct NewPatternTrade {
    pub day: String,
    pub symbol: String,
    pub scanner: String,
    pub pattern: String,
    pub timeframe: String,
    pub broker_tag: String,
    pub shares: i64,
    pub entry_price: f64,
    pub stop_price: f64,
    pub target_price: f64,
    pub opened_at: DateTime<Utc>,
    pub bar_at_secs: i64,
}

fn parse_dt(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s)
        .map(|t| t.with_timezone(&Utc))
        .unwrap_or_else(|_| Utc::now())
}

fn read_trade(r: &rusqlite::Row<'_>) -> rusqlite::Result<PatternBotTrade> {
    let opened: String = r.get(18)?;
    let closed: Option<String> = r.get(19)?;
    Ok(PatternBotTrade {
        id: r.get(0)?,
        day: r.get(1)?,
        symbol: r.get(2)?,
        scanner: r.get(3)?,
        pattern: r.get(4)?,
        timeframe: r.get(5)?,
        broker_tag: r.get(6)?,
        status: r.get(7)?,
        shares: r.get(8)?,
        entry_price: r.get(9)?,
        stop_price: r.get(10)?,
        target_price: r.get(11)?,
        exit_price: r.get(12)?,
        exit_reason: r.get(13)?,
        pnl_dollars: r.get(14)?,
        r_multiple: r.get(15)?,
        mfe_pct: r.get(16)?,
        mae_pct: r.get(17)?,
        opened_at: parse_dt(&opened),
        closed_at: closed.as_deref().map(parse_dt),
        bar_at_secs: r.get(20)?,
    })
}

const TRADE_COLS: &str = "id, day, symbol, scanner, pattern, timeframe, broker_tag, status, \
    shares, entry_price, stop_price, target_price, exit_price, exit_reason, pnl_dollars, \
    r_multiple, mfe_pct, mae_pct, opened_at, closed_at, bar_at_secs";

impl Store {
    pub fn pattern_bot_config_get(&self) -> Result<PatternBotConfig> {
        let conn = self.conn();
        let row = conn
            .query_row(
                "SELECT enabled, scanners_json, patterns_json, timeframe, brokers_json, \
                 size_dollars, stop_mode, stop_pct, target_r, max_open, daily_loss_dollars, updated_at \
                 FROM scanner_pattern_bot_config WHERE id = 1",
                [],
                |r| {
                    let enabled: i64 = r.get(0)?;
                    let scanners_s: String = r.get(1)?;
                    let patterns_s: String = r.get(2)?;
                    let timeframe: String = r.get(3)?;
                    let brokers_s: String = r.get(4)?;
                    let size_dollars: f64 = r.get(5)?;
                    let stop_mode: String = r.get(6)?;
                    let stop_pct: f64 = r.get(7)?;
                    let target_r: f64 = r.get(8)?;
                    let max_open: i64 = r.get(9)?;
                    let daily_loss_dollars: f64 = r.get(10)?;
                    let updated_at: String = r.get(11)?;
                    Ok(PatternBotConfig {
                        enabled: enabled != 0,
                        scanners: serde_json::from_str(&scanners_s).unwrap_or_default(),
                        patterns: serde_json::from_str(&patterns_s).unwrap_or_default(),
                        timeframe,
                        brokers: serde_json::from_str(&brokers_s).unwrap_or_default(),
                        size_dollars,
                        stop_mode,
                        stop_pct,
                        target_r,
                        max_open: max_open.clamp(1, 20) as usize,
                        daily_loss_dollars,
                        updated_at,
                    })
                },
            )
            .optional()?;
        Ok(row.unwrap_or_default())
    }

    pub fn pattern_bot_config_save(&self, cfg: &PatternBotConfig) -> Result<PatternBotConfig> {
        let mut out = cfg.clone();
        out.updated_at = now();
        out.size_dollars = out.size_dollars.clamp(25.0, 50_000.0);
        out.stop_pct = out.stop_pct.clamp(0.5, 15.0);
        out.target_r = out.target_r.clamp(0.5, 10.0);
        out.max_open = out.max_open.clamp(1, 20);
        out.daily_loss_dollars = out.daily_loss_dollars.clamp(10.0, 50_000.0);
        out.timeframe = match out.timeframe.as_str() {
            "1m" | "5m" | "both" => out.timeframe.clone(),
            _ => "5m".into(),
        };
        out.stop_mode = match out.stop_mode.as_str() {
            "pattern_low" | "percent" => out.stop_mode.clone(),
            _ => "pattern_low".into(),
        };
        self.conn().execute(
            "INSERT INTO scanner_pattern_bot_config \
             (id, enabled, scanners_json, patterns_json, timeframe, brokers_json, \
              size_dollars, stop_mode, stop_pct, target_r, max_open, daily_loss_dollars, updated_at) \
             VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12) \
             ON CONFLICT(id) DO UPDATE SET \
                enabled = ?1, scanners_json = ?2, patterns_json = ?3, timeframe = ?4, \
                brokers_json = ?5, size_dollars = ?6, stop_mode = ?7, stop_pct = ?8, \
                target_r = ?9, max_open = ?10, daily_loss_dollars = ?11, updated_at = ?12",
            params![
                i64::from(out.enabled),
                serde_json::to_string(&out.scanners)?,
                serde_json::to_string(&out.patterns)?,
                out.timeframe,
                serde_json::to_string(&out.brokers)?,
                out.size_dollars,
                out.stop_mode,
                out.stop_pct,
                out.target_r,
                out.max_open as i64,
                out.daily_loss_dollars,
                out.updated_at,
            ],
        )?;
        Ok(out)
    }

    pub fn pattern_bot_trade_open(&self, t: &NewPatternTrade) -> Result<Option<i64>> {
        let conn = self.conn();
        let n = conn.execute(
            "INSERT OR IGNORE INTO scanner_pattern_bot_trades \
             (day, symbol, scanner, pattern, timeframe, broker_tag, status, shares, \
              entry_price, stop_price, target_price, opened_at, bar_at_secs) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'open', ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                t.day,
                t.symbol,
                t.scanner,
                t.pattern,
                t.timeframe,
                t.broker_tag,
                t.shares,
                t.entry_price,
                t.stop_price,
                t.target_price,
                t.opened_at.to_rfc3339(),
                t.bar_at_secs,
            ],
        )?;
        if n == 0 {
            Ok(None)
        } else {
            Ok(Some(conn.last_insert_rowid()))
        }
    }

    pub fn pattern_bot_trade_excursion(&self, id: i64, mfe_pct: f64, mae_pct: f64) -> Result<()> {
        self.conn().execute(
            "UPDATE scanner_pattern_bot_trades SET mfe_pct = ?1, mae_pct = ?2 WHERE id = ?3 AND status = 'open'",
            params![mfe_pct, mae_pct, id],
        )?;
        Ok(())
    }

    pub fn pattern_bot_trade_close(&self, c: &ClosePatternTrade<'_>) -> Result<bool> {
        let n = self.conn().execute(
            "UPDATE scanner_pattern_bot_trades SET status = ?1, exit_price = ?2, exit_reason = ?3, \
             pnl_dollars = ?4, r_multiple = ?5, mfe_pct = ?6, mae_pct = ?7, closed_at = ?8 \
             WHERE id = ?9 AND status = 'open'",
            params![
                c.status,
                c.exit_price,
                c.exit_reason,
                c.pnl_dollars,
                c.r_multiple,
                c.mfe_pct,
                c.mae_pct,
                c.closed_at.to_rfc3339(),
                c.id,
            ],
        )?;
        Ok(n > 0)
    }

    pub fn pattern_bot_trades_open(&self) -> Result<Vec<PatternBotTrade>> {
        let conn = self.conn();
        let sql = format!(
            "SELECT {TRADE_COLS} FROM scanner_pattern_bot_trades WHERE status = 'open' ORDER BY id DESC"
        );
        let mut st = conn.prepare(&sql)?;
        let rows = st
            .query_map([], read_trade)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn pattern_bot_trades_recent(&self, limit: usize) -> Result<Vec<PatternBotTrade>> {
        let lim = limit.clamp(1, 500) as i64;
        let conn = self.conn();
        let sql = format!(
            "SELECT {TRADE_COLS} FROM scanner_pattern_bot_trades ORDER BY id DESC LIMIT ?1"
        );
        let mut st = conn.prepare(&sql)?;
        let rows = st
            .query_map(params![lim], read_trade)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn pattern_bot_day_pnl(&self, day: &str) -> Result<f64> {
        let sum: f64 = self.conn().query_row(
            "SELECT COALESCE(SUM(pnl_dollars), 0.0) FROM scanner_pattern_bot_trades WHERE day = ?1 AND status != 'open'",
            params![day],
            |r| r.get(0),
        )?;
        Ok(sum)
    }

    pub fn pattern_bot_trades_clear(&self) -> Result<usize> {
        let n = self
            .conn()
            .execute("DELETE FROM scanner_pattern_bot_trades", [])?;
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pattern_bot_config_and_trades_roundtrip() {
        let s = Store::open_in_memory().unwrap();
        let def = s.pattern_bot_config_get().unwrap();
        assert!(!def.enabled);
        let mut cfg = def;
        cfg.enabled = true;
        cfg.size_dollars = 750.0;
        let saved = s.pattern_bot_config_save(&cfg).unwrap();
        assert!(saved.enabled);
        assert_eq!(saved.size_dollars, 750.0);

        let now_t = Utc::now();
        let id = s
            .pattern_bot_trade_open(&NewPatternTrade {
                day: "2026-12-28".into(),
                symbol: "CRML".into(),
                scanner: "five_pillars".into(),
                pattern: "pullback_bull_flag".into(),
                timeframe: "5m".into(),
                broker_tag: "wb,alp".into(),
                shares: 100,
                entry_price: 3.50,
                stop_price: 3.40,
                target_price: 3.70,
                opened_at: now_t,
                bar_at_secs: 1_700_000_000,
            })
            .unwrap()
            .expect("inserted");
        // Duplicate same bar is ignored
        assert!(
            s.pattern_bot_trade_open(&NewPatternTrade {
                day: "2026-12-28".into(),
                symbol: "CRML".into(),
                scanner: "five_pillars".into(),
                pattern: "pullback_bull_flag".into(),
                timeframe: "5m".into(),
                broker_tag: "wb,alp".into(),
                shares: 100,
                entry_price: 3.50,
                stop_price: 3.40,
                target_price: 3.70,
                opened_at: now_t,
                bar_at_secs: 1_700_000_000,
            })
            .unwrap()
            .is_none()
        );

        assert_eq!(s.pattern_bot_trades_open().unwrap().len(), 1);
        assert!(
            s.pattern_bot_trade_close(&ClosePatternTrade {
                id,
                status: "won",
                exit_price: 3.70,
                exit_reason: "TARGET",
                pnl_dollars: 20.0,
                r_multiple: 2.0,
                mfe_pct: 5.7,
                mae_pct: -0.5,
                closed_at: now_t,
            })
            .unwrap()
        );
        assert!(s.pattern_bot_trades_open().unwrap().is_empty());
        assert_eq!(s.pattern_bot_day_pnl("2026-12-28").unwrap(), 20.0);
    }
}
