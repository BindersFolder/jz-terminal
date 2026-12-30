use anyhow::{Context, Result, bail};
use rusqlite::{OptionalExtension, params};
use station_core::{Mode, Side};

use super::{Store, insert_change_in, mode_of, now, side_of, write_tx};

pub const OPTION_SETTINGS: &str = "option_settings";
pub const OPTION_ADJUSTMENT: &str = "option_adjustment";
pub const OPTION_ADJUSTMENT_UNDONE: &str = "option_adjustment_undone";

const WORKING: &str = "('sending', 'working', 'unknown')";

const UNSETTLED: &str = "('sending', 'working', 'unknown', 'filled')";

#[derive(Debug, Clone, PartialEq)]
pub struct OptionContract {
    pub con_id: i64,
    pub underlying: String,
    pub expiry: String,
    pub strike: f64,
    pub right: String,
    pub multiplier: f64,
    pub local_symbol: String,
    pub trading_class: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OptionPosition {
    pub strategy: String,
    pub mode: Mode,
    pub contract: OptionContract,
    pub contracts: f64,
    pub avg_premium: f64,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OptionOrderRow {
    pub id: i64,
    pub strategy: String,
    pub mode: Mode,
    pub version: String,
    pub order_ref: String,
    pub session_day: String,
    pub contract: OptionContract,
    pub side: Side,
    pub contracts: f64,
    pub order_type: String,
    pub limit_price: f64,
    pub est_premium: f64,
    pub broker_order_id: Option<i64>,
    pub status: String,
    pub detail: String,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OptionFill {
    pub mode: Mode,
    pub order_ref: String,
    pub exec_id: String,
    pub con_id: i64,
    pub side: Side,
    pub contracts: f64,
    pub price: f64,
    pub commission: f64,
    pub filled_at: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum OptionFillOutcome {
    Booked,
    AlreadyBooked,
    UnknownOrder,
    NotTheOrders(String),
    WouldGoNegative { held: f64 },
}

#[derive(Debug, Clone, PartialEq)]
pub struct OptionHalt {
    pub id: i64,
    pub strategy: String,
    pub mode: Mode,
    pub con_id: Option<i64>,
    pub reason: String,
    pub detail: String,
    pub since: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OptionSettings {
    pub order_pct_bp: i64,
    pub day_pct_bp: i64,
    pub order_second_bp: i64,
    pub day_second_bp: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptionAdjustKind {
    Position,
    Own,
}

impl OptionAdjustKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Position => "position",
            Self::Own => "own",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct OptionAdjust {
    pub strategy: String,
    pub mode: Mode,
    pub kind: OptionAdjustKind,
    pub con_id: i64,
    pub contracts_before: f64,
    pub contracts_after: f64,
    pub avg_after: f64,
    pub cash_after: Option<f64>,
    pub reason: String,
    pub words: String,
}

const CONTRACT_COLS: &str =
    "con_id, underlying, expiry, strike, right, multiplier, local_symbol, trading_class";

fn contract_at(r: &rusqlite::Row<'_>, i: usize) -> rusqlite::Result<OptionContract> {
    Ok(OptionContract {
        con_id: r.get(i)?,
        underlying: r.get(i + 1)?,
        expiry: r.get(i + 2)?,
        strike: r.get(i + 3)?,
        right: r.get(i + 4)?,
        multiplier: r.get(i + 5)?,
        local_symbol: r.get(i + 6)?,
        trading_class: r.get(i + 7)?,
    })
}

fn order_cols() -> String {
    format!(
        "id, strategy, mode, version, order_ref, session_day, {CONTRACT_COLS}, side, contracts, order_type, \
         limit_price, est_premium, broker_order_id, status, detail, created_at"
    )
}

fn option_order_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<OptionOrderRow> {
    Ok(OptionOrderRow {
        id: r.get(0)?,
        strategy: r.get(1)?,
        mode: mode_of(r.get(2)?)?,
        version: r.get(3)?,
        order_ref: r.get(4)?,
        session_day: r.get(5)?,
        contract: contract_at(r, 6)?,
        side: side_of(r.get(14)?)?,
        contracts: r.get(15)?,
        order_type: r.get(16)?,
        limit_price: r.get(17)?,
        est_premium: r.get(18)?,
        broker_order_id: r.get(19)?,
        status: r.get(20)?,
        detail: r.get(21)?,
        created_at: r.get(22)?,
    })
}

fn held_in(
    tx: &rusqlite::Transaction<'_>,
    strategy: &str,
    mode: Mode,
    con_id: i64,
) -> Result<Option<(f64, f64)>> {
    Ok(tx
        .query_row(
            "SELECT contracts, avg_premium FROM option_positions WHERE strategy = ?1 AND mode = ?2 AND con_id = ?3",
            params![strategy, mode.as_str(), con_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
}

fn own_in(tx: &rusqlite::Transaction<'_>, mode: Mode, con_id: i64) -> Result<f64> {
    Ok(tx
        .query_row(
            "SELECT contracts FROM option_own WHERE mode = ?1 AND con_id = ?2",
            params![mode.as_str(), con_id],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(0.0))
}

fn cash_in(tx: &rusqlite::Transaction<'_>, strategy: &str, mode: Mode) -> Result<f64> {
    tx.query_row(
        "SELECT cash FROM books WHERE strategy = ?1 AND mode = ?2",
        params![strategy, mode.as_str()],
        |r| r.get(0),
    )
    .optional()?
    .with_context(|| format!("{strategy} has no {mode} book"))
}

fn set_held(
    tx: &rusqlite::Transaction<'_>,
    strategy: &str,
    mode: Mode,
    con_id: i64,
    contracts: f64,
    avg: f64,
) -> Result<()> {
    tx.execute(
        "UPDATE option_positions SET contracts = ?4, avg_premium = ?5, updated_at = ?6 \
         WHERE strategy = ?1 AND mode = ?2 AND con_id = ?3",
        params![strategy, mode.as_str(), con_id, contracts, avg, now()],
    )?;
    Ok(())
}

fn set_own(tx: &rusqlite::Transaction<'_>, mode: Mode, con_id: i64, contracts: f64) -> Result<()> {
    tx.execute(
        "INSERT INTO option_own (mode, con_id, contracts, recorded_at) VALUES (?1, ?2, ?3, ?4) \
         ON CONFLICT (mode, con_id) DO UPDATE SET contracts = ?3, recorded_at = ?4",
        params![mode.as_str(), con_id, contracts, now()],
    )?;
    Ok(())
}

impl Store {
    pub fn record_option_fill(&self, f: &OptionFill) -> Result<OptionFillOutcome> {
        let mut c = self.conn();
        let tx = write_tx(&mut c)?;
        let out = option_fill_in(&tx, f)?;
        if out == OptionFillOutcome::Booked {
            tx.commit()?;
        }
        Ok(out)
    }
}

fn option_fill_in(tx: &rusqlite::Transaction<'_>, f: &OptionFill) -> Result<OptionFillOutcome> {
    {
        if !(f.contracts.is_finite() && f.contracts > 0.0)
            || !(f.price.is_finite() && f.price >= 0.0)
            || !f.commission.is_finite()
        {
            bail!(
                "an option fill of {} at {} (commission {}) is not a fill; nothing booked",
                f.contracts,
                f.price,
                f.commission
            );
        }
        let order = tx
            .query_row(
                &format!(
                    "SELECT {} FROM option_orders WHERE mode = ?1 AND order_ref = ?2",
                    order_cols()
                ),
                params![f.mode.as_str(), f.order_ref],
                option_order_row,
            )
            .optional()?;
        let Some(order) = order else {
            return Ok(OptionFillOutcome::UnknownOrder);
        };
        if order.contract.con_id != f.con_id || order.side != f.side {
            return Ok(OptionFillOutcome::NotTheOrders(format!(
                "the execution is {} con id {}, the order {} con id {}",
                f.side.as_str(),
                f.con_id,
                order.side.as_str(),
                order.contract.con_id
            )));
        }
        let k = &order.contract;
        let (old, old_avg) = held_in(tx, &order.strategy, f.mode, k.con_id)?.unwrap_or((0.0, 0.0));
        let inserted = tx.execute(
            "INSERT OR IGNORE INTO option_fills (strategy, mode, version, order_ref, exec_id, con_id, multiplier, side, contracts, price, \
             commission, filled_at, contracts_before, avg_before, status_before) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
            params![
                order.strategy,
                f.mode.as_str(),
                order.version,
                f.order_ref,
                f.exec_id,
                k.con_id,
                k.multiplier,
                f.side.as_str(),
                f.contracts,
                f.price,
                f.commission,
                f.filled_at,
                old,
                old_avg,
                order.status
            ],
        )?;
        if inserted == 0 {
            return Ok(OptionFillOutcome::AlreadyBooked);
        }
        let dollars = f.contracts * f.price * k.multiplier;
        let (new, new_avg, cash_change) = match f.side {
            Side::Buy => {
                let n = old + f.contracts;
                (
                    n,
                    (old * old_avg + f.contracts * f.price) / n,
                    -dollars - f.commission,
                )
            }
            Side::Sell => {
                let n = old - f.contracts;
                if n < -1e-9 {
                    return Ok(OptionFillOutcome::WouldGoNegative { held: old });
                }
                let n = n.max(0.0);
                (
                    n,
                    if n == 0.0 { 0.0 } else { old_avg },
                    dollars - f.commission,
                )
            }
        };
        let t = now();
        tx.execute(
            &format!(
                "INSERT INTO option_positions (strategy, mode, {CONTRACT_COLS}, contracts, avg_premium, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13) \
                 ON CONFLICT (strategy, mode, con_id) DO UPDATE SET contracts = ?11, avg_premium = ?12, updated_at = ?13"
            ),
            params![
                order.strategy,
                f.mode.as_str(),
                k.con_id,
                k.underlying,
                k.expiry,
                k.strike,
                k.right,
                k.multiplier,
                k.local_symbol,
                k.trading_class,
                new,
                new_avg,
                t
            ],
        )?;
        let n = tx.execute(
            "UPDATE books SET cash = cash + ?3 WHERE strategy = ?1 AND mode = ?2",
            params![order.strategy, f.mode.as_str(), cash_change],
        )?;
        if n != 1 {
            bail!(
                "option fill for {} has no book in {}; nothing booked",
                order.strategy,
                f.mode
            );
        }
        let filled: f64 = tx.query_row(
            "SELECT COALESCE(SUM(contracts), 0) FROM option_fills WHERE mode = ?1 AND order_ref = ?2",
            params![f.mode.as_str(), f.order_ref],
            |r| r.get(0),
        )?;
        let status = if filled + 1e-9 >= order.contracts {
            "filled"
        } else {
            order.status.as_str()
        };
        tx.execute(
            "UPDATE option_orders SET status = ?3, updated_at = ?4 WHERE mode = ?1 AND order_ref = ?2",
            params![f.mode.as_str(), f.order_ref, status, t],
        )?;
        Ok(OptionFillOutcome::Booked)
    }
}

impl Store {
    pub fn option_positions(&self, strategy: &str, mode: Mode) -> Result<Vec<OptionPosition>> {
        let c = self.conn();
        let mut st = c.prepare(&format!(
            "SELECT strategy, mode, {CONTRACT_COLS}, contracts, avg_premium, updated_at FROM option_positions \
             WHERE strategy = ?1 AND mode = ?2 ORDER BY underlying, expiry, strike, right, con_id"
        ))?;
        let rows = st.query_map(params![strategy, mode.as_str()], |r| {
            Ok(OptionPosition {
                strategy: r.get(0)?,
                mode: mode_of(r.get(1)?)?,
                contract: contract_at(r, 2)?,
                contracts: r.get(10)?,
                avg_premium: r.get(11)?,
                updated_at: r.get(12)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn option_order_by_ref(
        &self,
        mode: Mode,
        order_ref: &str,
    ) -> Result<Option<OptionOrderRow>> {
        Ok(self
            .conn()
            .query_row(
                &format!(
                    "SELECT {} FROM option_orders WHERE mode = ?1 AND order_ref = ?2",
                    order_cols()
                ),
                params![mode.as_str(), order_ref],
                option_order_row,
            )
            .optional()?)
    }

    pub fn option_working_sell_contracts(
        &self,
        strategy: &str,
        mode: Mode,
        con_id: i64,
    ) -> Result<f64> {
        Ok(self.conn().query_row(
            &format!(
                "SELECT COALESCE(SUM(contracts), 0) FROM option_orders \
                 WHERE strategy = ?1 AND mode = ?2 AND con_id = ?3 AND side = 'SELL' AND status IN {WORKING}"
            ),
            params![strategy, mode.as_str(), con_id],
            |r| r.get(0),
        )?)
    }

    pub fn set_option_halt(
        &self,
        strategy: &str,
        mode: Mode,
        con_id: Option<i64>,
        reason: &str,
        detail: &str,
    ) -> Result<bool> {
        let mut c = self.conn();
        let tx = write_tx(&mut c)?;
        let open: i64 = tx.query_row(
            "SELECT COUNT(*) FROM option_halts WHERE strategy = ?1 AND mode = ?2 AND con_id IS ?3 \
             AND reason = ?4 AND cleared_at IS NULL",
            params![strategy, mode.as_str(), con_id, reason],
            |r| r.get(0),
        )?;
        if open > 0 {
            return Ok(false);
        }
        tx.execute(
            "INSERT INTO option_halts (strategy, mode, con_id, reason, detail, since) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![strategy, mode.as_str(), con_id, reason, detail, now()],
        )?;
        tx.commit()?;
        Ok(true)
    }

    pub fn clear_option_halt(
        &self,
        strategy: &str,
        mode: Mode,
        con_id: Option<i64>,
        reason: &str,
        by: &str,
    ) -> Result<usize> {
        Ok(self.conn().execute(
            "UPDATE option_halts SET cleared_at = ?5, cleared_by = ?6 WHERE strategy = ?1 AND mode = ?2 \
             AND con_id IS ?3 AND reason = ?4 AND cleared_at IS NULL",
            params![strategy, mode.as_str(), con_id, reason, now(), by],
        )?)
    }

    pub fn option_halts(&self, strategy: Option<&str>, mode: Mode) -> Result<Vec<OptionHalt>> {
        let c = self.conn();
        let mut st = c.prepare(
            "SELECT id, strategy, mode, con_id, reason, detail, since FROM option_halts \
             WHERE mode = ?1 AND (?2 IS NULL OR strategy = ?2) AND cleared_at IS NULL ORDER BY id",
        )?;
        let rows = st.query_map(params![mode.as_str(), strategy], |r| {
            Ok(OptionHalt {
                id: r.get(0)?,
                strategy: r.get(1)?,
                mode: mode_of(r.get(2)?)?,
                con_id: r.get(3)?,
                reason: r.get(4)?,
                detail: r.get(5)?,
                since: r.get(6)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn option_own(&self, mode: Mode, con_id: i64) -> Result<f64> {
        Ok(self
            .conn()
            .query_row(
                "SELECT contracts FROM option_own WHERE mode = ?1 AND con_id = ?2",
                params![mode.as_str(), con_id],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(0.0))
    }

    pub fn option_settings(&self) -> Result<Option<(OptionSettings, String, String)>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT order_pct_bp, day_pct_bp, order_second_bp, day_second_bp, set_by, set_at \
                 FROM option_settings WHERE id = 1",
                [],
                |r| {
                    Ok((
                        OptionSettings {
                            order_pct_bp: r.get(0)?,
                            day_pct_bp: r.get(1)?,
                            order_second_bp: r.get(2)?,
                            day_second_bp: r.get(3)?,
                        },
                        r.get(4)?,
                        r.get(5)?,
                    ))
                },
            )
            .optional()?)
    }

    pub fn set_option_settings(&self, s: &OptionSettings, by: &str) -> Result<()> {
        for (name, v) in [
            ("order_pct_bp", s.order_pct_bp),
            ("day_pct_bp", s.day_pct_bp),
            ("order_second_bp", s.order_second_bp),
            ("day_second_bp", s.day_second_bp),
        ] {
            if !(1..=10000).contains(&v) {
                bail!("{name} must be 1 to 10000 basis points, not {v}; nothing written");
            }
        }
        if s.order_pct_bp > s.order_second_bp {
            bail!(
                "the order line ({}) is above its second line ({}); nothing written",
                s.order_pct_bp,
                s.order_second_bp
            );
        }
        if s.day_pct_bp > s.day_second_bp {
            bail!(
                "the day line ({}) is above its second line ({}); nothing written",
                s.day_pct_bp,
                s.day_second_bp
            );
        }
        let before = self
            .option_settings_seal_lines()?
            .join(", ")
            .replace("option_settings.", "");
        let mut c = self.conn();
        let tx = write_tx(&mut c)?;
        tx.execute(
            "INSERT INTO option_settings (id, order_pct_bp, day_pct_bp, order_second_bp, day_second_bp, set_by, set_at) \
             VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6) ON CONFLICT (id) DO UPDATE SET order_pct_bp = ?1, day_pct_bp = ?2, \
             order_second_bp = ?3, day_second_bp = ?4, set_by = ?5, set_at = ?6",
            params![
                s.order_pct_bp,
                s.day_pct_bp,
                s.order_second_bp,
                s.day_second_bp,
                by,
                now()
            ],
        )?;
        let after = settings_lines(s).join(", ").replace("option_settings.", "");
        insert_change_in(&tx, (OPTION_SETTINGS, &before, &after, by))?;
        tx.commit()?;
        Ok(())
    }

    pub fn option_settings_seal_lines(&self) -> Result<Vec<String>> {
        Ok(self
            .option_settings()?
            .map(|(s, _, _)| settings_lines(&s))
            .unwrap_or_default())
    }

    pub fn adjust_option(&self, a: &OptionAdjust, by: &str) -> Result<i64> {
        if !(a.contracts_after.is_finite() && a.contracts_after >= 0.0) {
            bail!("contracts must be 0 or more; nothing written");
        }
        if !a.avg_after.is_finite() || a.cash_after.is_some_and(|c| !c.is_finite()) {
            bail!("the average or the cash is not a number; nothing written");
        }
        let mut c = self.conn();
        let tx = write_tx(&mut c)?;
        let cash_before = cash_in(&tx, &a.strategy, a.mode)?;
        let (now_held, avg_before) = match a.kind {
            OptionAdjustKind::Position => held_in(&tx, &a.strategy, a.mode, a.con_id)?
                .with_context(|| {
                    format!(
                        "{} {} holds no row for con id {}; nothing written",
                        a.strategy, a.mode, a.con_id
                    )
                })?,
            OptionAdjustKind::Own => (own_in(&tx, a.mode, a.con_id)?, 0.0),
        };
        if (now_held - a.contracts_before).abs() > 1e-9 {
            bail!(
                "con id {} changed after it was read ({} then, {now_held} now); nothing written",
                a.con_id,
                a.contracts_before
            );
        }
        let (avg_after, cash_after) = match a.kind {
            OptionAdjustKind::Position => {
                set_held(
                    &tx,
                    &a.strategy,
                    a.mode,
                    a.con_id,
                    a.contracts_after,
                    a.avg_after,
                )?;
                let cash = a.cash_after.unwrap_or(cash_before);
                tx.execute(
                    "UPDATE books SET cash = ?3 WHERE strategy = ?1 AND mode = ?2",
                    params![a.strategy, a.mode.as_str(), cash],
                )?;
                (a.avg_after, cash)
            }
            OptionAdjustKind::Own => {
                set_own(&tx, a.mode, a.con_id, a.contracts_after)?;
                (0.0, cash_before)
            }
        };
        let batch: i64 = tx.query_row(
            "SELECT COALESCE(MAX(batch), 0) + 1 FROM option_adjustments",
            [],
            |r| r.get(0),
        )?;
        tx.execute(
            "INSERT INTO option_adjustments (batch, strategy, mode, kind, con_id, contracts_before, contracts_after, avg_before, avg_after, \
             cash_before, cash_after, reason, words, by, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
            params![
                batch,
                a.strategy,
                a.mode.as_str(),
                a.kind.as_str(),
                a.con_id,
                now_held,
                a.contracts_after,
                avg_before,
                avg_after,
                cash_before,
                cash_after,
                a.reason,
                a.words,
                by,
                now()
            ],
        )?;
        let what = |n: f64, avg: f64, cash: f64| match a.kind {
            OptionAdjustKind::Position => format!(
                "{} {}: con id {}: {n} contracts at {avg} average, cash ${cash:.2}",
                a.strategy, a.mode, a.con_id
            ),
            OptionAdjustKind::Own => {
                format!("{}: con id {}: {n} of your own", a.mode, a.con_id)
            }
        };
        insert_change_in(
            &tx,
            (
                OPTION_ADJUSTMENT,
                &what(now_held, avg_before, cash_before),
                &format!(
                    "{}. {}",
                    what(a.contracts_after, avg_after, cash_after),
                    a.words
                ),
                by,
            ),
        )?;
        tx.commit()?;
        Ok(batch)
    }

    pub fn option_adjustments(
        &self,
        mode: Mode,
    ) -> Result<Vec<serde_json::Map<String, serde_json::Value>>> {
        self.query_json(
            "SELECT id, batch, strategy, mode, kind, con_id, contracts_before, contracts_after, avg_before, avg_after, cash_before, \
             cash_after, reason, words, by, created_at, undone_at, undone_by FROM option_adjustments WHERE mode = ?1 ORDER BY id DESC",
            &[&mode.as_str()],
        )
    }

    pub fn option_undoable(&self, strategy: &str, mode: Mode) -> Result<Option<i64>> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        let last: Option<(i64, String, String)> = tx
            .query_row(
                "SELECT batch, created_at, reason FROM option_adjustments WHERE strategy = ?1 AND mode = ?2 \
                 AND undone_at IS NULL ORDER BY id DESC LIMIT 1",
                params![strategy, mode.as_str()],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let Some((batch, at, reason)) = last else {
            return Ok(None);
        };
        if reason.starts_with(MISSED_FILL) {
            return Ok(None);
        }
        Ok((orders_since(&tx, strategy, mode, &at)? == 0).then_some(batch))
    }

    pub fn undo_option_adjustment(
        &self,
        strategy: &str,
        mode: Mode,
        batch: i64,
        by: &str,
    ) -> Result<String> {
        let mut c = self.conn();
        let tx = write_tx(&mut c)?;
        let (n, by_hand): (i64, i64) = tx.query_row(
            "SELECT COUNT(*), COALESCE(SUM(reason LIKE 'missed_fill:%'), 0) FROM option_adjustments \
             WHERE batch = ?1 AND strategy = ?2 AND mode = ?3",
            params![batch, strategy, mode.as_str()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if by_hand > 0 {
            bail!(
                "option adjustment {batch} is a fill booked by hand: take it back on Missed fill; nothing changed"
            );
        }
        if n > 1 {
            bail!(
                "option adjustment {batch} changed more than one thing: it is not undone here; nothing changed"
            );
        }
        #[allow(clippy::type_complexity)]
        let row: Option<(i64, String, i64, f64, f64, f64, f64, f64, String, Option<String>)> = tx
            .query_row(
                "SELECT id, kind, con_id, contracts_before, contracts_after, avg_before, cash_before, cash_after, created_at, undone_at \
                 FROM option_adjustments WHERE batch = ?1 AND strategy = ?2 AND mode = ?3",
                params![batch, strategy, mode.as_str()],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                        r.get(7)?,
                        r.get(8)?,
                        r.get(9)?,
                    ))
                },
            )
            .optional()?;
        let Some((
            id,
            kind,
            con_id,
            before,
            after,
            avg_before,
            cash_before,
            cash_after,
            at,
            undone,
        )) = row
        else {
            bail!("no option adjustment {batch} of {strategy} in {mode}; nothing changed");
        };
        if undone.is_some() {
            bail!("that option adjustment was already taken back; nothing changed");
        }
        if orders_since(&tx, strategy, mode, &at)? > 0 {
            bail!(
                "{strategy} has made an order since that option adjustment: it can no longer be taken back; nothing changed"
            );
        }
        let newer: i64 = tx.query_row(
            "SELECT COUNT(*) FROM option_adjustments WHERE strategy = ?1 AND mode = ?2 AND batch > ?3 AND undone_at IS NULL",
            params![strategy, mode.as_str(), batch],
            |r| r.get(0),
        )?;
        if newer > 0 {
            bail!(
                "{strategy} has a later option adjustment: take that back first; nothing changed"
            );
        }
        let cash = cash_in(&tx, strategy, mode)?;
        if (cash - cash_after).abs() > 1e-6 {
            bail!("{strategy}'s cash changed since that option adjustment; nothing changed");
        }
        let line = if kind == "position" {
            let (held, _) = held_in(&tx, strategy, mode, con_id)?.unwrap_or((0.0, 0.0));
            if (held - after).abs() > 1e-9 {
                bail!(
                    "{strategy}'s con id {con_id} changed since that option adjustment; nothing changed"
                );
            }
            set_held(&tx, strategy, mode, con_id, before, avg_before)?;
            tx.execute(
                "UPDATE books SET cash = ?3 WHERE strategy = ?1 AND mode = ?2",
                params![strategy, mode.as_str(), cash_before],
            )?;
            format!(
                "{strategy} {mode}: option adjustment {batch} taken back: con id {con_id}: {before} contracts at {avg_before} average, cash ${cash_before:.2}"
            )
        } else {
            if (own_in(&tx, mode, con_id)? - after).abs() > 1e-9 {
                bail!(
                    "Your own count of con id {con_id} changed since that option adjustment; nothing changed"
                );
            }
            set_own(&tx, mode, con_id, before)?;
            format!(
                "{mode}: option adjustment {batch} taken back: con id {con_id}: {before} of your own"
            )
        };
        tx.execute(
            "UPDATE option_adjustments SET undone_at = ?2, undone_by = ?3 WHERE id = ?1",
            params![id, now(), by],
        )?;
        insert_change_in(
            &tx,
            (
                OPTION_ADJUSTMENT_UNDONE,
                &format!("con id {con_id}: {after}"),
                &line,
                by,
            ),
        )?;
        tx.commit()?;
        Ok(line)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct OwnWrite {
    pub before: f64,
    pub after: f64,
    pub words: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MissedOptionFill {
    pub fill: OptionFill,
    pub own_before: f64,
    pub own_taken: f64,
    pub words: String,
}

pub const MISSED_FILL: &str = "missed_fill:";

pub const OPTION_MISSED_FILL: &str = "option_missed_fill";
pub const OPTION_MISSED_FILL_TAKEN_BACK: &str = "option_missed_fill_taken_back";

impl Store {
    pub fn insert_option_order_with_own(
        &self,
        o: &NewOptionOrder,
        own: Option<&OwnWrite>,
        by: &str,
    ) -> Result<OptionInsert> {
        if let Some(why) = order_refusal(o) {
            return Ok(OptionInsert::Refused(why));
        }
        if let Some(w) = own
            && !(w.after.is_finite() && w.after >= 0.0)
        {
            bail!("Your own count must be 0 or more; nothing written");
        }
        let k = &o.contract;
        let t = now();
        let mut c = self.conn();
        let tx = write_tx(&mut c)?;
        let res = tx.execute(
            &format!(
                "INSERT INTO option_orders (strategy, mode, version, order_ref, session_day, {CONTRACT_COLS}, side, \
                 contracts, order_type, limit_price, est_premium, status, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, 'LMT', ?16, ?16, 'sending', ?17, ?17)"
            ),
            params![
                o.strategy,
                o.mode.as_str(),
                o.version,
                o.order_ref,
                o.session_day,
                k.con_id,
                k.underlying,
                k.expiry,
                k.strike,
                k.right,
                k.multiplier,
                k.local_symbol,
                k.trading_class,
                o.side.as_str(),
                o.contracts,
                o.limit_price,
                t
            ],
        );
        let id = match res {
            Ok(_) => tx.last_insert_rowid(),
            Err(rusqlite::Error::SqliteFailure(e, _))
                if e.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE =>
            {
                return Ok(OptionInsert::Duplicate);
            }
            Err(e) => return Err(e.into()),
        };
        if let Some(w) = own {
            let was = own_in(&tx, o.mode, k.con_id)?;
            if (was - w.before).abs() > 1e-9 {
                bail!(
                    "Your own count of con id {} changed after it was read ({} then, {was} now); nothing written",
                    k.con_id,
                    w.before
                );
            }
            set_own(&tx, o.mode, k.con_id, w.after)?;
            let cash = cash_in(&tx, &o.strategy, o.mode)?;
            adjustment_in(
                &tx,
                AdjRow {
                    batch: next_batch(&tx)?,
                    strategy: &o.strategy,
                    mode: o.mode,
                    kind: OptionAdjustKind::Own,
                    con_id: k.con_id,
                    before: (was, 0.0, cash),
                    after: (w.after, 0.0, cash),
                    reason: "held_outside",
                    words: &w.words,
                    by,
                },
            )?;
            insert_change_in(
                &tx,
                (
                    OPTION_ADJUSTMENT,
                    &format!("{}: con id {}: {was} of your own", o.mode, k.con_id),
                    &format!(
                        "{}: con id {}: {} of your own, with order {}. {}",
                        o.mode, k.con_id, w.after, o.order_ref, w.words
                    ),
                    by,
                ),
            )?;
        }
        tx.commit()?;
        Ok(OptionInsert::Inserted(id))
    }

    pub fn book_missed_option_fill(&self, m: &MissedOptionFill, by: &str) -> Result<i64> {
        let f = &m.fill;
        if !(m.own_taken.is_finite() && m.own_taken >= 0.0 && m.own_taken <= m.own_before + 1e-9) {
            bail!("the contracts taken out of your own count are not a count; nothing written");
        }
        let mut c = self.conn();
        let tx = write_tx(&mut c)?;
        let order = tx
            .query_row(
                &format!(
                    "SELECT {} FROM option_orders WHERE mode = ?1 AND order_ref = ?2",
                    order_cols()
                ),
                params![f.mode.as_str(), f.order_ref],
                option_order_row,
            )
            .optional()?
            .with_context(|| {
                format!(
                    "no option order {} in {}; nothing written",
                    f.order_ref, f.mode
                )
            })?;
        let booked: f64 = tx.query_row(
            "SELECT COALESCE(SUM(contracts), 0) FROM option_fills WHERE mode = ?1 AND order_ref = ?2",
            params![f.mode.as_str(), f.order_ref],
            |r| r.get(0),
        )?;
        if booked + f.contracts > order.contracts + 1e-9 {
            bail!(
                "{} is for {} contracts and {booked} are booked: {} more is more than the order; nothing written",
                f.order_ref,
                order.contracts,
                f.contracts
            );
        }
        let con = order.contract.con_id;
        let own_was = own_in(&tx, f.mode, con)?;
        if (own_was - m.own_before).abs() > 1e-9 {
            bail!(
                "Your own count of con id {con} changed after it was read ({} then, {own_was} now); nothing written",
                m.own_before
            );
        }
        let cash_before = cash_in(&tx, &order.strategy, f.mode)?;
        let (held_before, avg_before) =
            held_in(&tx, &order.strategy, f.mode, con)?.unwrap_or((0.0, 0.0));
        match option_fill_in(&tx, f)? {
            OptionFillOutcome::Booked => {}
            OptionFillOutcome::AlreadyBooked => {
                bail!("execution {} is booked already; nothing written", f.exec_id)
            }
            other => bail!("not booked ({other:?}); nothing written"),
        }
        let cash_after = cash_in(&tx, &order.strategy, f.mode)?;
        let (held_after, avg_after) =
            held_in(&tx, &order.strategy, f.mode, con)?.unwrap_or((0.0, 0.0));
        let batch = next_batch(&tx)?;
        let reason = format!("{MISSED_FILL}{}", f.exec_id);
        adjustment_in(
            &tx,
            AdjRow {
                batch,
                strategy: &order.strategy,
                mode: f.mode,
                kind: OptionAdjustKind::Position,
                con_id: con,
                before: (held_before, avg_before, cash_before),
                after: (held_after, avg_after, cash_after),
                reason: &reason,
                words: &m.words,
                by,
            },
        )?;
        if m.own_taken > 0.0 {
            let own_after = own_was - m.own_taken;
            set_own(&tx, f.mode, con, own_after.max(0.0))?;
            adjustment_in(
                &tx,
                AdjRow {
                    batch,
                    strategy: &order.strategy,
                    mode: f.mode,
                    kind: OptionAdjustKind::Own,
                    con_id: con,
                    before: (own_was, 0.0, cash_after),
                    after: (own_after.max(0.0), 0.0, cash_after),
                    reason: &reason,
                    words: &m.words,
                    by,
                },
            )?;
        }
        insert_change_in(
            &tx,
            (
                OPTION_MISSED_FILL,
                &format!(
                    "{} {}: con id {con}: {held_before} contracts, cash ${cash_before:.2}, {own_was} of your own",
                    order.strategy, f.mode
                ),
                &format!(
                    "{} {} {} at {} (commission ${:.2}) booked by hand under {} as execution {}: {held_after} contracts, cash ${cash_after:.2}, {} of your own. {}",
                    f.side.as_str(),
                    f.contracts,
                    order.contract.local_symbol,
                    f.price,
                    f.commission,
                    f.order_ref,
                    f.exec_id,
                    (own_was - m.own_taken).max(0.0),
                    m.words
                ),
                by,
            ),
        )?;
        tx.commit()?;
        Ok(batch)
    }

    pub fn take_back_missed_option_fill(
        &self,
        mode: Mode,
        exec_id: &str,
        by: &str,
    ) -> Result<String> {
        let mut c = self.conn();
        let tx = write_tx(&mut c)?;
        let reason = format!("{MISSED_FILL}{exec_id}");
        #[allow(clippy::type_complexity)]
        let rows: Vec<(i64, String, String, i64, f64, f64, f64, f64, f64)> = {
            let mut st = tx.prepare(
                "SELECT id, strategy, kind, con_id, contracts_before, contracts_after, avg_before, cash_before, cash_after \
                 FROM option_adjustments WHERE mode = ?1 AND reason = ?2 AND undone_at IS NULL ORDER BY id",
            )?;
            st.query_map(params![mode.as_str(), reason], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                    r.get(8)?,
                ))
            })?
            .collect::<rusqlite::Result<_>>()?
        };
        let Some(pos) = rows.iter().find(|r| r.2 == "position") else {
            bail!(
                "no fill booked by hand as execution {exec_id} in {mode} to take back; nothing changed"
            );
        };
        let (order_ref, status_before): (String, String) = tx
            .query_row(
                "SELECT order_ref, status_before FROM option_fills WHERE mode = ?1 AND exec_id = ?2",
                params![mode.as_str(), exec_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .with_context(|| format!("execution {exec_id} is not booked in {mode}; nothing changed"))?;
        let (strategy, con) = (pos.1.clone(), pos.3);
        let (held, _) = held_in(&tx, &strategy, mode, con)?.unwrap_or((0.0, 0.0));
        if (held - pos.5).abs() > 1e-9 {
            bail!("{strategy}'s con id {con} changed since that fill was booked; nothing changed");
        }
        let cash = cash_in(&tx, &strategy, mode)?;
        if (cash - pos.8).abs() > 1e-6 {
            bail!("{strategy}'s cash changed since that fill was booked; nothing changed");
        }
        for r in rows.iter().filter(|r| r.2 == "own") {
            if (own_in(&tx, mode, con)? - r.5).abs() > 1e-9 {
                bail!(
                    "Your own count of con id {con} changed since that fill was booked; nothing changed"
                );
            }
            set_own(&tx, mode, con, r.4)?;
        }
        set_held(&tx, &strategy, mode, con, pos.4, pos.6)?;
        tx.execute(
            "UPDATE books SET cash = cash + ?3 WHERE strategy = ?1 AND mode = ?2",
            params![strategy, mode.as_str(), pos.7 - pos.8],
        )?;
        tx.execute(
            "DELETE FROM option_fills WHERE mode = ?1 AND exec_id = ?2",
            params![mode.as_str(), exec_id],
        )?;
        tx.execute(
            "UPDATE option_orders SET status = ?3, updated_at = ?4 WHERE mode = ?1 AND order_ref = ?2",
            params![mode.as_str(), order_ref, status_before, now()],
        )?;
        let t = now();
        for r in &rows {
            tx.execute(
                "UPDATE option_adjustments SET undone_at = ?2, undone_by = ?3 WHERE id = ?1",
                params![r.0, t, by],
            )?;
        }
        let line = format!(
            "{strategy} {mode}: the fill booked by hand as execution {exec_id} under {order_ref} is taken back: con id {con}: {} contracts, cash ${:.2}; the order is {status_before} again",
            pos.4, pos.7
        );
        insert_change_in(
            &tx,
            (
                OPTION_MISSED_FILL_TAKEN_BACK,
                &format!("con id {con}: {held} contracts, cash ${cash:.2}"),
                &line,
                by,
            ),
        )?;
        tx.commit()?;
        Ok(line)
    }

    pub fn swap_hand_fill(
        &self,
        mode: Mode,
        hand_id: &str,
        real: &OptionFill,
        words: &str,
        by: &str,
    ) -> Result<String> {
        self.swap_hand_fill_marked(mode, hand_id, real, words, by, None)
    }

    pub fn swap_hand_fill_marked(
        &self,
        mode: Mode,
        hand_id: &str,
        real: &OptionFill,
        words: &str,
        by: &str,
        dealt: Option<&HandDealt>,
    ) -> Result<String> {
        if !(real.contracts.is_finite() && real.contracts > 0.0)
            || !(real.price.is_finite() && real.price > 0.0)
            || !(real.commission.is_finite() && real.commission >= 0.0)
        {
            bail!("execution {} is not a fill; nothing changed", real.exec_id);
        }
        let mut c = self.conn();
        let tx = write_tx(&mut c)?;
        #[allow(clippy::type_complexity)]
        let hand: Option<(String, String, f64, f64, f64, f64, String)> = tx
            .query_row(
                "SELECT order_ref, side, contracts, price, commission, avg_before, status_before \
                 FROM option_fills WHERE mode = ?1 AND exec_id = ?2",
                params![mode.as_str(), hand_id],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                    ))
                },
            )
            .optional()?;
        let Some((order_ref, _, hc, hp, hcomm, h_avg_before, h_status_before)) = hand else {
            bail!("no fill booked by hand as {hand_id} in {mode}; nothing changed");
        };
        let by_hand: i64 = tx.query_row(
            "SELECT COUNT(*) FROM option_adjustments WHERE mode = ?1 AND reason = ?2 \
             AND kind = 'position' AND undone_at IS NULL",
            params![mode.as_str(), format!("{MISSED_FILL}{hand_id}")],
            |r| r.get(0),
        )?;
        if by_hand == 0 {
            bail!("{hand_id} is not a fill booked by hand in {mode}; nothing changed");
        }
        if order_ref != real.order_ref {
            bail!(
                "{hand_id} is booked under {order_ref}, execution {} under {}; nothing changed",
                real.exec_id,
                real.order_ref
            );
        }
        let order = tx.query_row(
            &format!(
                "SELECT {} FROM option_orders WHERE mode = ?1 AND order_ref = ?2",
                order_cols()
            ),
            params![mode.as_str(), order_ref],
            option_order_row,
        )?;
        let k = &order.contract;
        if k.con_id != real.con_id || order.side != real.side {
            bail!(
                "execution {} is {} con id {}, the order {} con id {}; nothing changed",
                real.exec_id,
                real.side.as_str(),
                real.con_id,
                order.side.as_str(),
                k.con_id
            );
        }
        let there: i64 = tx.query_row(
            "SELECT COUNT(*) FROM option_fills WHERE mode = ?1 AND exec_id = ?2",
            params![mode.as_str(), real.exec_id],
            |r| r.get(0),
        )?;
        if there > 0 {
            bail!(
                "execution {} is booked already; nothing changed",
                real.exec_id
            );
        }
        let booked: f64 = tx.query_row(
            "SELECT COALESCE(SUM(contracts), 0) FROM option_fills WHERE mode = ?1 AND order_ref = ?2",
            params![mode.as_str(), order_ref],
            |r| r.get(0),
        )?;
        let filled = booked - hc + real.contracts;
        if filled > order.contracts + 1e-9 {
            bail!(
                "{order_ref} is for {} contracts: with execution {} in the place of {hand_id} it would hold {filled}; nothing changed",
                order.contracts,
                real.exec_id
            );
        }
        let strategy = order.strategy.clone();
        let (held, avg) = held_in(&tx, &strategy, mode, k.con_id)?.unwrap_or((0.0, 0.0));
        let cash = cash_in(&tx, &strategy, mode)?;
        let m = k.multiplier;
        let (end, end_avg, cash_change) = match order.side {
            Side::Buy => {
                let n = held - hc + real.contracts;
                let cost = held * avg - hc * hp + real.contracts * real.price;
                (
                    n,
                    if n > 1e-9 { (cost / n).max(0.0) } else { 0.0 },
                    (hc * hp * m + hcomm) - (real.contracts * real.price * m + real.commission),
                )
            }
            Side::Sell => {
                let n = held + hc - real.contracts;
                (
                    n,
                    if n <= 1e-9 {
                        0.0
                    } else if held <= 1e-9 {
                        h_avg_before
                    } else {
                        avg
                    },
                    -(hc * hp * m - hcomm) + (real.contracts * real.price * m - real.commission),
                )
            }
        };
        if end < -1e-9 {
            bail!(
                "{strategy}'s con id {} would go to {end} contracts; nothing changed",
                k.con_id
            );
        }
        let end = end.max(0.0);
        tx.execute(
            "DELETE FROM option_fills WHERE mode = ?1 AND exec_id = ?2",
            params![mode.as_str(), hand_id],
        )?;
        tx.execute(
            "INSERT INTO option_fills (strategy, mode, version, order_ref, exec_id, con_id, multiplier, side, contracts, price, \
             commission, filled_at, contracts_before, avg_before, status_before) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
            params![
                strategy,
                mode.as_str(),
                order.version,
                order_ref,
                real.exec_id,
                k.con_id,
                m,
                real.side.as_str(),
                real.contracts,
                real.price,
                real.commission,
                real.filled_at,
                held,
                avg,
                h_status_before
            ],
        )?;
        set_held(&tx, &strategy, mode, k.con_id, end, end_avg)?;
        tx.execute(
            "UPDATE books SET cash = cash + ?3 WHERE strategy = ?1 AND mode = ?2",
            params![strategy, mode.as_str(), cash_change],
        )?;
        let status = if filled + 1e-9 >= order.contracts {
            "filled".to_string()
        } else if order.status == "filled" {
            h_status_before.clone()
        } else {
            order.status.clone()
        };
        let t = now();
        tx.execute(
            "UPDATE option_orders SET status = ?3, updated_at = ?4 WHERE mode = ?1 AND order_ref = ?2",
            params![mode.as_str(), order_ref, status, t],
        )?;
        tx.execute(
            "UPDATE option_adjustments SET undone_at = ?3, undone_by = ?4 \
             WHERE mode = ?1 AND reason = ?2 AND kind = 'position' AND undone_at IS NULL",
            params![mode.as_str(), format!("{MISSED_FILL}{hand_id}"), t, by],
        )?;
        let cash_after = cash + cash_change;
        let reason = format!("{MISSED_FILL}swap:{}", real.exec_id);
        adjustment_in(
            &tx,
            AdjRow {
                batch: next_batch(&tx)?,
                strategy: &strategy,
                mode,
                kind: OptionAdjustKind::Position,
                con_id: k.con_id,
                before: (held, avg, cash),
                after: (end, end_avg, cash_after),
                reason: &reason,
                words,
                by,
            },
        )?;
        let line = format!(
            "{strategy} {mode}: execution {} ({} {} at {}, commission ${:.2}) put in the place of {hand_id} ({hc} at {hp}, commission ${hcomm:.2}, booked by hand) under {order_ref}: con id {}: {end} contracts, cash ${cash_after:.2}",
            real.exec_id,
            real.side.as_str(),
            real.contracts,
            real.price,
            real.commission,
            k.con_id
        );
        insert_change_in(
            &tx,
            (
                OPTION_HAND_FILL_SWAPPED,
                &format!(
                    "con id {}: {held} contracts, cash ${cash:.2}, {hand_id} booked by hand",
                    k.con_id
                ),
                &format!("{line}. {words}"),
                by,
            ),
        )?;
        if let Some(d) = dealt {
            dealt_in(&tx, &strategy, mode, d, by)?;
        }
        tx.commit()?;
        Ok(line)
    }

    pub fn book_beside_marked(
        &self,
        real: &OptionFill,
        change: &str,
        by: &str,
        dealt: &HandDealt,
    ) -> Result<OptionFillOutcome> {
        let mut c = self.conn();
        let tx = write_tx(&mut c)?;
        let out = option_fill_in(&tx, real)?;
        if out != OptionFillOutcome::Booked {
            return Ok(out);
        }
        let strategy: String = tx.query_row(
            "SELECT strategy FROM option_orders WHERE mode = ?1 AND order_ref = ?2",
            params![real.mode.as_str(), real.order_ref],
            |r| r.get(0),
        )?;
        insert_change_in(&tx, (OPTION_HAND_FILL_BESIDE, "", change, by))?;
        dealt_in(&tx, &strategy, real.mode, dealt, by)?;
        tx.commit()?;
        Ok(out)
    }

    pub fn mark_dealt(
        &self,
        strategy: &str,
        mode: Mode,
        dealt: &HandDealt,
        change: (&str, &str, &str),
        by: &str,
    ) -> Result<()> {
        let mut c = self.conn();
        let tx = write_tx(&mut c)?;
        insert_change_in(&tx, (change.0, change.1, change.2, by))?;
        dealt_in(&tx, strategy, mode, dealt, by)?;
        tx.commit()?;
        Ok(())
    }

    pub fn end_gone_buy_unfilled(
        &self,
        mode: Mode,
        order_ref: &str,
        text: &str,
        by: &str,
    ) -> Result<()> {
        let mut c = self.conn();
        let tx = write_tx(&mut c)?;
        let t = now();
        let n = tx.execute(
            "UPDATE option_orders SET status = 'cancelled', detail = ?3, updated_at = ?4 \
             WHERE mode = ?1 AND order_ref = ?2 AND status = 'gone'",
            params![mode.as_str(), order_ref, text, t],
        )?;
        if n != 1 {
            bail!("{order_ref} is not a gone option order in {mode}; nothing changed");
        }
        let strategy: String = tx.query_row(
            "SELECT strategy FROM option_orders WHERE mode = ?1 AND order_ref = ?2",
            params![mode.as_str(), order_ref],
            |r| r.get(0),
        )?;
        tx.execute(
            "INSERT INTO notes (strategy, mode, kind, ref, text, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                strategy,
                mode.as_str(),
                OPTION_GONE_UNFILLED,
                order_ref,
                text,
                t
            ],
        )?;
        insert_change_in(&tx, (OPTION_DID_NOT_FILL, "gone", text, by))?;
        tx.commit()?;
        Ok(())
    }

    pub fn take_out_hand_fill(
        &self,
        mode: Mode,
        hand_id: &str,
        real_id: &str,
        words: &str,
        by: &str,
    ) -> Result<String> {
        if !hand_id.starts_with("manual-") {
            bail!("{hand_id} is not a fill booked by hand; nothing changed");
        }
        let mut c = self.conn();
        let tx = write_tx(&mut c)?;
        #[allow(clippy::type_complexity)]
        let hand: Option<(String, f64, f64, f64, f64, String)> = tx
            .query_row(
                "SELECT order_ref, contracts, price, commission, avg_before, status_before \
                 FROM option_fills WHERE mode = ?1 AND exec_id = ?2",
                params![mode.as_str(), hand_id],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                    ))
                },
            )
            .optional()?;
        let Some((order_ref, hc, hp, hcomm, h_avg_before, h_status_before)) = hand else {
            bail!("no fill booked by hand as {hand_id} in {mode}; nothing changed");
        };
        let reason = format!("{MISSED_FILL}{hand_id}");
        #[allow(clippy::type_complexity)]
        let adj: Vec<(i64, String, f64, f64)> = {
            let mut st = tx.prepare(
                "SELECT id, kind, contracts_before, contracts_after FROM option_adjustments \
                 WHERE mode = ?1 AND reason = ?2 AND undone_at IS NULL ORDER BY id",
            )?;
            st.query_map(params![mode.as_str(), reason], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })?
            .collect::<rusqlite::Result<_>>()?
        };
        if !adj.iter().any(|a| a.1 == "position") {
            bail!("{hand_id} is not a fill booked by hand in {mode}; nothing changed");
        }
        let real_order: Option<String> = tx
            .query_row(
                "SELECT order_ref FROM option_fills WHERE mode = ?1 AND exec_id = ?2",
                params![mode.as_str(), real_id],
                |r| r.get(0),
            )
            .optional()?;
        if real_order.as_deref() != Some(order_ref.as_str()) {
            bail!(
                "IBKR's execution {real_id} is not booked under {order_ref}; nothing changed (Swap is for one held back)"
            );
        }
        let order = tx.query_row(
            &format!(
                "SELECT {} FROM option_orders WHERE mode = ?1 AND order_ref = ?2",
                order_cols()
            ),
            params![mode.as_str(), order_ref],
            option_order_row,
        )?;
        let k = &order.contract;
        let strategy = order.strategy.clone();
        let (held, avg) = held_in(&tx, &strategy, mode, k.con_id)?.unwrap_or((0.0, 0.0));
        let cash = cash_in(&tx, &strategy, mode)?;
        let m = k.multiplier;
        let (end, end_avg, cash_change) = match order.side {
            Side::Buy => {
                let n = held - hc;
                let cost = held * avg - hc * hp;
                (
                    n,
                    if n > 1e-9 { (cost / n).max(0.0) } else { 0.0 },
                    hc * hp * m + hcomm,
                )
            }
            Side::Sell => (
                held + hc,
                if held <= 1e-9 { h_avg_before } else { avg },
                -(hc * hp * m - hcomm),
            ),
        };
        if end < -1e-9 {
            bail!(
                "{strategy}'s con id {} would go to {end} contracts; nothing changed",
                k.con_id
            );
        }
        let end = end.max(0.0);
        let own_back: f64 = adj.iter().filter(|a| a.1 == "own").map(|a| a.2 - a.3).sum();
        if own_back.abs() > 1e-9 {
            let own = own_in(&tx, mode, k.con_id)?;
            set_own(&tx, mode, k.con_id, (own + own_back).max(0.0))?;
        }
        tx.execute(
            "DELETE FROM option_fills WHERE mode = ?1 AND exec_id = ?2",
            params![mode.as_str(), hand_id],
        )?;
        set_held(&tx, &strategy, mode, k.con_id, end, end_avg)?;
        tx.execute(
            "UPDATE books SET cash = cash + ?3 WHERE strategy = ?1 AND mode = ?2",
            params![strategy, mode.as_str(), cash_change],
        )?;
        let booked: f64 = tx.query_row(
            "SELECT COALESCE(SUM(contracts), 0) FROM option_fills WHERE mode = ?1 AND order_ref = ?2",
            params![mode.as_str(), order_ref],
            |r| r.get(0),
        )?;
        let status = if booked + 1e-9 >= order.contracts {
            "filled".to_string()
        } else if order.status == "filled" {
            h_status_before
        } else {
            order.status.clone()
        };
        let t = now();
        tx.execute(
            "UPDATE option_orders SET status = ?3, updated_at = ?4 WHERE mode = ?1 AND order_ref = ?2",
            params![mode.as_str(), order_ref, status, t],
        )?;
        for a in &adj {
            tx.execute(
                "UPDATE option_adjustments SET undone_at = ?2, undone_by = ?3 WHERE id = ?1",
                params![a.0, t, by],
            )?;
        }
        let cash_after = cash + cash_change;
        adjustment_in(
            &tx,
            AdjRow {
                batch: next_batch(&tx)?,
                strategy: &strategy,
                mode,
                kind: OptionAdjustKind::Position,
                con_id: k.con_id,
                before: (held, avg, cash),
                after: (end, end_avg, cash_after),
                reason: &format!("{MISSED_FILL}takeout:{hand_id}"),
                words,
                by,
            },
        )?;
        let line = format!(
            "{strategy} {mode}: the fill booked by hand as {hand_id} ({hc} at {hp}, commission ${hcomm:.2}) is taken out of {order_ref}, IBKR's execution {real_id} of it being booked: con id {}: {end} contracts, cash ${cash_after:.2}",
            k.con_id
        );
        insert_change_in(
            &tx,
            (
                OPTION_HAND_FILL_TAKEN_OUT,
                &format!("con id {}: {held} contracts, cash ${cash:.2}", k.con_id),
                &format!("{line}. {words}"),
                by,
            ),
        )?;
        tx.commit()?;
        Ok(line)
    }
}

#[derive(Debug, Clone)]
pub struct HandDealt {
    pub exec_id: String,
    pub note_kind: String,
    pub note: String,
    pub clear: Option<(i64, String)>,
}

fn dealt_in(
    tx: &rusqlite::Transaction<'_>,
    strategy: &str,
    mode: Mode,
    d: &HandDealt,
    by: &str,
) -> Result<()> {
    let t = now();
    tx.execute(
        "INSERT INTO notes (strategy, mode, kind, ref, text, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![strategy, mode.as_str(), d.note_kind, d.exec_id, d.note, t],
    )?;
    if let Some((con, reason)) = &d.clear {
        tx.execute(
            "UPDATE option_halts SET cleared_at = ?5, cleared_by = ?6 WHERE strategy = ?1 AND mode = ?2 \
             AND con_id IS ?3 AND reason = ?4 AND cleared_at IS NULL",
            params![strategy, mode.as_str(), con, reason, t, by],
        )?;
    }
    Ok(())
}

pub const OPTION_HAND_FILL_SWAPPED: &str = "option_hand_fill_swapped";

pub const OPTION_HAND_FILL_BESIDE: &str = "option_hand_fill_beside";

pub const OPTION_HAND_FILL_TAKEN_OUT: &str = "option_hand_fill_taken_out";

pub const OPTION_DID_NOT_FILL: &str = "option_did_not_fill";

pub const OPTION_GONE_UNFILLED: &str = "option_gone_unfilled";

struct AdjRow<'a> {
    batch: i64,
    strategy: &'a str,
    mode: Mode,
    kind: OptionAdjustKind,
    con_id: i64,
    before: (f64, f64, f64),
    after: (f64, f64, f64),
    reason: &'a str,
    words: &'a str,
    by: &'a str,
}

fn next_batch(tx: &rusqlite::Transaction<'_>) -> Result<i64> {
    Ok(tx.query_row(
        "SELECT COALESCE(MAX(batch), 0) + 1 FROM option_adjustments",
        [],
        |r| r.get(0),
    )?)
}

fn adjustment_in(tx: &rusqlite::Transaction<'_>, a: AdjRow<'_>) -> Result<()> {
    tx.execute(
        "INSERT INTO option_adjustments (batch, strategy, mode, kind, con_id, contracts_before, contracts_after, avg_before, avg_after, \
         cash_before, cash_after, reason, words, by, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
        params![
            a.batch,
            a.strategy,
            a.mode.as_str(),
            a.kind.as_str(),
            a.con_id,
            a.before.0,
            a.after.0,
            a.before.1,
            a.after.1,
            a.before.2,
            a.after.2,
            a.reason,
            a.words,
            a.by,
            now()
        ],
    )?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewOptionOrder {
    pub strategy: String,
    pub mode: Mode,
    pub version: String,
    pub order_ref: String,
    pub session_day: String,
    pub contract: OptionContract,
    pub side: Side,
    pub contracts: f64,
    pub limit_price: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum OptionInsert {
    Inserted(i64),
    Duplicate,
    Refused(String),
}

fn ymd(s: &str) -> bool {
    chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok() && s.len() == 10
}

fn order_refusal(o: &NewOptionOrder) -> Option<String> {
    let k = &o.contract;
    if o.strategy != "me" {
        return Some(format!(
            "an option order is the me book's only, not {}'s",
            o.strategy
        ));
    }
    if !o.order_ref.starts_with("meopt-") {
        return Some(format!("{} is not an option reference", o.order_ref));
    }
    if k.multiplier != 100.0 {
        return Some(format!(
            "a multiplier of {} is not 100: not built",
            k.multiplier
        ));
    }
    if !(o.limit_price.is_finite() && o.limit_price > 0.0) {
        return Some(format!("a limit of {} is not a price", o.limit_price));
    }
    if !(k.strike.is_finite() && k.strike > 0.0) {
        return Some(format!("a strike of {} is not a price", k.strike));
    }
    if k.right != "C" && k.right != "P" {
        return Some(format!("right '{}' is not C or P", k.right));
    }
    if !(o.contracts.is_finite() && o.contracts >= 1.0 && o.contracts.fract() == 0.0) {
        return Some(format!(
            "{} contracts is not a whole number of 1 or more",
            o.contracts
        ));
    }
    if k.con_id <= 0 {
        return Some(format!("con id {} is not a contract", k.con_id));
    }
    if !ymd(&k.expiry) || !ymd(&o.session_day) {
        return Some(format!(
            "expiry '{}' or session day '{}' is not YYYY-MM-DD",
            k.expiry, o.session_day
        ));
    }
    None
}

impl Store {
    pub fn update_option_order(
        &self,
        mode: Mode,
        order_ref: &str,
        status: &str,
        broker_order_id: Option<i64>,
        detail: &str,
    ) -> Result<()> {
        if !crate::STATUSES.contains(&status) {
            bail!("'{status}' is not an order status");
        }
        let n = self.conn().execute(
            "UPDATE option_orders SET status = ?3, broker_order_id = COALESCE(?4, broker_order_id), detail = ?5, \
             updated_at = ?6 WHERE mode = ?1 AND order_ref = ?2",
            params![mode.as_str(), order_ref, status, broker_order_id, detail, now()],
        )?;
        if n != 1 {
            bail!("no option order {order_ref} in {mode}");
        }
        Ok(())
    }

    pub fn option_orders_with_status(
        &self,
        mode: Mode,
        statuses: &[&str],
    ) -> Result<Vec<OptionOrderRow>> {
        let c = self.conn();
        let mut st = c.prepare(&format!(
            "SELECT {} FROM option_orders WHERE mode = ?1 ORDER BY id",
            order_cols()
        ))?;
        let rows = st.query_map(params![mode.as_str()], option_order_row)?;
        Ok(rows
            .collect::<rusqlite::Result<Vec<_>>>()?
            .into_iter()
            .filter(|o| statuses.contains(&o.status.as_str()))
            .collect())
    }

    pub fn option_fills(&self, mode: Mode, order_ref: &str) -> Result<Vec<OptionFill>> {
        let c = self.conn();
        let mut st = c.prepare(
            "SELECT exec_id, con_id, side, contracts, price, commission, filled_at FROM option_fills \
             WHERE mode = ?1 AND order_ref = ?2 ORDER BY id",
        )?;
        let rows = st.query_map(params![mode.as_str(), order_ref], |r| {
            Ok(OptionFill {
                mode,
                order_ref: order_ref.to_string(),
                exec_id: r.get(0)?,
                con_id: r.get(1)?,
                side: side_of(r.get(2)?)?,
                contracts: r.get(3)?,
                price: r.get(4)?,
                commission: r.get(5)?,
                filled_at: r.get(6)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn option_tied_buy_value(&self, strategy: &str, mode: Mode) -> Result<f64> {
        Ok(self
            .option_tied_buys(strategy, mode)?
            .iter()
            .map(|(_, _, v)| v)
            .sum())
    }

    pub fn option_tied_buys(
        &self,
        strategy: &str,
        mode: Mode,
    ) -> Result<Vec<(String, String, f64)>> {
        let c = self.conn();
        let mut st = c.prepare(&format!(
            "SELECT o.order_ref, o.status, MAX(o.contracts - (SELECT COALESCE(SUM(f.contracts), 0) FROM option_fills f \
               WHERE f.mode = o.mode AND f.order_ref = o.order_ref), 0) * o.limit_price * o.multiplier \
             FROM option_orders o WHERE o.strategy = ?1 AND o.mode = ?2 AND o.side = 'BUY' \
             AND (o.status IN {UNSETTLED} OR o.status = 'gone') ORDER BY o.id"
        ))?;
        let rows = st.query_map(params![strategy, mode.as_str()], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?;
        let all: Vec<(String, String, f64)> = rows.collect::<rusqlite::Result<_>>()?;
        Ok(all.into_iter().filter(|(_, _, v)| *v > 0.0).collect())
    }

    pub fn option_day_line_value(
        &self,
        strategy: &str,
        mode: Mode,
        session_day: &str,
    ) -> Result<f64> {
        Ok(self.conn().query_row(
            &format!(
                "SELECT \
                 (SELECT COALESCE(SUM(f.contracts * f.price * f.multiplier), 0) FROM option_fills f \
                  JOIN option_orders o ON o.mode = f.mode AND o.order_ref = f.order_ref \
                  WHERE o.strategy = ?1 AND o.mode = ?2 AND o.session_day = ?3 AND o.side = 'BUY') \
                 + (SELECT COALESCE(SUM(MAX(o.contracts - (SELECT COALESCE(SUM(f.contracts), 0) FROM option_fills f \
                    WHERE f.mode = o.mode AND f.order_ref = o.order_ref), 0) * o.limit_price * o.multiplier), 0) \
                  FROM option_orders o WHERE o.strategy = ?1 AND o.mode = ?2 AND o.session_day = ?3 \
                  AND o.side = 'BUY' AND (o.status IN {UNSETTLED} OR o.status = 'gone'))"
            ),
            params![strategy, mode.as_str(), session_day],
            |r| r.get(0),
        )?)
    }

    pub fn option_orders_since_adjustment(&self, strategy: &str, mode: Mode) -> Result<i64> {
        let c = self.conn();
        let last: Option<(i64, String)> = c
            .query_row(
                "SELECT batch, created_at FROM book_adjustments WHERE strategy = ?1 AND mode = ?2 \
                 AND undone_at IS NULL ORDER BY id DESC LIMIT 1",
                params![strategy, mode.as_str()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((batch, at)) = last else {
            return Ok(0);
        };
        Ok(c.query_row(
            "SELECT COUNT(*) FROM option_orders WHERE mode = ?2 AND created_at >= ?3 \
             AND strategy IN (SELECT DISTINCT strategy FROM book_adjustments WHERE batch = ?1)",
            params![batch, mode.as_str(), at],
            |r| r.get(0),
        )?)
    }

    pub fn other_books_symbols(&self) -> Result<std::collections::BTreeSet<String>> {
        let c = self.conn();
        let mut st = c.prepare(
            "SELECT DISTINCT UPPER(symbol) FROM orders WHERE strategy != 'me' \
             UNION SELECT DISTINCT UPPER(symbol) FROM positions WHERE strategy != 'me' AND shares != 0",
        )?;
        let rows = st.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

fn settings_lines(s: &OptionSettings) -> Vec<String> {
    vec![
        format!("option_settings.order_pct_bp = {}", s.order_pct_bp),
        format!("option_settings.day_pct_bp = {}", s.day_pct_bp),
        format!("option_settings.order_second_bp = {}", s.order_second_bp),
        format!("option_settings.day_second_bp = {}", s.day_second_bp),
    ]
}

fn orders_since(
    tx: &rusqlite::Transaction<'_>,
    strategy: &str,
    mode: Mode,
    at: &str,
) -> Result<i64> {
    Ok(tx.query_row(
        "SELECT (SELECT COUNT(*) FROM orders WHERE strategy = ?1 AND mode = ?2 AND created_at > ?3) \
         + (SELECT COUNT(*) FROM option_orders WHERE strategy = ?1 AND mode = ?2 AND created_at > ?3)",
        params![strategy, mode.as_str(), at],
        |r| r.get(0),
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Fill, FillOutcome, MIGRATIONS, NewOrder};
    use rusqlite::Connection;
    use std::collections::BTreeMap;

    const NEW_TABLES: [&str; 7] = [
        "option_adjustments",
        "option_fills",
        "option_halts",
        "option_orders",
        "option_own",
        "option_positions",
        "option_settings",
    ];

    fn spy_call() -> OptionContract {
        OptionContract {
            con_id: 756733123,
            underlying: "SPY".into(),
            expiry: "2026-12-18".into(),
            strike: 600.0,
            right: "C".into(),
            multiplier: 100.0,
            local_symbol: "SPY   261218C00600000".into(),
            trading_class: "SPY".into(),
        }
    }

    fn store_with_me(cash: f64) -> Store {
        let s = Store::open_in_memory().unwrap();
        s.seed_books(Mode::Paper, &BTreeMap::from([("me".to_string(), cash)]))
            .unwrap();
        s
    }

    fn put_order(s: &Store, order_ref: &str, side: Side, contracts: f64, limit: f64, day: &str) {
        let k = spy_call();
        s.conn()
            .execute(
                &format!(
                    "INSERT INTO option_orders (strategy, mode, version, order_ref, session_day, {CONTRACT_COLS}, side, contracts, \
                     order_type, limit_price, est_premium, status, created_at, updated_at) \
                     VALUES ('me', 'paper', 'v', ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, 'LMT', ?13, ?13, 'working', ?14, ?14)"
                ),
                params![
                    order_ref,
                    day,
                    k.con_id,
                    k.underlying,
                    k.expiry,
                    k.strike,
                    k.right,
                    k.multiplier,
                    k.local_symbol,
                    k.trading_class,
                    side.as_str(),
                    contracts,
                    limit,
                    now()
                ],
            )
            .unwrap();
    }

    fn fill(order_ref: &str, exec: &str, side: Side, contracts: f64, price: f64) -> OptionFill {
        OptionFill {
            mode: Mode::Paper,
            order_ref: order_ref.into(),
            exec_id: exec.into(),
            con_id: spy_call().con_id,
            side,
            contracts,
            price,
            commission: 1.30,
            filled_at: "2026-12-02T15:00:00.000Z".into(),
        }
    }

    fn cash(s: &Store) -> f64 {
        s.book("me", Mode::Paper).unwrap().unwrap().cash
    }

    fn held(s: &Store) -> (f64, f64) {
        s.option_positions("me", Mode::Paper)
            .unwrap()
            .first()
            .map(|p| (p.contracts, p.avg_premium))
            .unwrap_or((0.0, 0.0))
    }

    fn rows(s: &Store, table: &str) -> Vec<serde_json::Map<String, serde_json::Value>> {
        s.query_json(&format!("SELECT * FROM {table} ORDER BY rowid"), &[])
            .unwrap()
    }

    fn everything(c: &Connection) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        let mut st = c
            .prepare("SELECT type, name, COALESCE(sql, '') FROM sqlite_master ORDER BY name")
            .unwrap();
        let items: Vec<(String, String, String)> = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        for (kind, name, sql) in items {
            let mut text = sql;
            if kind == "table" {
                let mut q = c
                    .prepare(&format!("SELECT * FROM \"{name}\" ORDER BY rowid"))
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
                text = format!("{text}\n{rows:?}");
            }
            out.insert(name, text);
        }
        out
    }

    fn store_at_27(path: &std::path::Path) {
        let c = Connection::open(path).unwrap();
        c.execute_batch(
            "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL);",
        )
        .unwrap();
        for (v, sql) in MIGRATIONS.iter().filter(|(v, _)| *v <= 27) {
            c.execute_batch(sql).unwrap();
            c.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, 'then')",
                [v],
            )
            .unwrap();
        }
        c.execute_batch(
            "INSERT INTO books (strategy, mode, money, cash, created_at) VALUES ('me', 'paper', 5000, 4000, 't');
             INSERT INTO books (strategy, mode, money, cash, created_at) VALUES ('bot1', 'paper', 5000, 65.5, 't');
             INSERT INTO positions (strategy, mode, symbol, shares, avg_price, updated_at) VALUES ('bot1', 'paper', 'GLDM', 69, 71.5, 't');
             INSERT INTO orders (strategy, mode, version, order_ref, session_day, symbol, side, shares, order_type, est_price, status, created_at, updated_at) \
               VALUES ('bot1', 'paper', 'v', 'bot1-20261130-GLDM-BUY', '2026-11-30', 'GLDM', 'BUY', 69, 'MOO', 71.5, 'filled', 't', 't');
             INSERT INTO fills (strategy, mode, version, order_ref, exec_id, symbol, side, shares, price, commission, filled_at) \
               VALUES ('bot1', 'paper', 'v', 'bot1-20261130-GLDM-BUY', 'e1', 'GLDM', 'BUY', 69, 71.5, 1, 't');
             INSERT INTO limit_settings (key, value, set_by, set_at) VALUES ('limits.me', '{\"per_order\":7500,\"per_day\":20000}', 'seed', 't');
             INSERT INTO host_state (strategy, mode, key, value, updated_at) VALUES ('host', 'paper', 'pre_open:2026-11-30', 'done', 't');
             INSERT INTO changes (what, before, after, by, created_at) VALUES ('x', 'a', 'b', 'screen', 't');",
        )
        .unwrap();
    }

    #[test]
    fn migration_28_only_creates() {
        let sql = MIGRATIONS.iter().find(|(v, _)| *v == 28).unwrap().1;
        let text: String = sql
            .lines()
            .map(|l| l.split("--").next().unwrap())
            .collect::<Vec<_>>()
            .join("\n");
        let statements: Vec<&str> = text
            .split(';')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        assert_eq!(statements.len(), 10);
        for st in statements {
            assert!(
                st.starts_with("CREATE TABLE IF NOT EXISTS option_")
                    || st.starts_with("CREATE INDEX IF NOT EXISTS option_"),
                "{st}"
            );
        }
    }

    #[test]
    fn migration_28_adds_its_tables_and_leaves_everything_else_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("station.db");
        store_at_27(&path);
        let before = everything(&Connection::open(&path).unwrap());
        let s = Store::open(&path).unwrap();
        assert_eq!(s.schema_version().unwrap(), MIGRATIONS.last().unwrap().0);
        s.conn().execute_batch(crate::UNDO_37).unwrap();
        let mut after = everything(&s.conn());
        after.retain(|n, _| {
            !n.contains("alpaca_")
                && !n.contains("webull_")
                && !crate::replays::SCHEMA_57.contains(&n.as_str())
                && !crate::askj_memory::SCHEMA_58.contains(&n.as_str())
                && !crate::askj_evals::SCHEMA_59.contains(&n.as_str())
                && !crate::bots::SCHEMA_64.contains(&n.as_str())
                && !crate::picks::SCHEMA_66.contains(&n.as_str())
                && !n.contains("moomoo_")
                && !n.starts_with("layout")
                && !n.contains("scanner_")
                && n != "news_by_source_time"
                && n != "chart_settings"
                && !n.contains("ticket_guard")
                && !n.contains("kalshi_event_caps")
                && !n.contains("futures_caps")
        });
        let new: BTreeMap<String, String> = after
            .clone()
            .into_iter()
            .filter(|(n, _)| n.contains("option_"))
            .collect();
        after.retain(|n, _| !n.contains("option_"));
        let (version_row_before, version_row_after) = (
            before.get("schema_migrations").cloned(),
            after.remove("schema_migrations"),
        );
        let mut before = before;
        before.remove("schema_migrations");
        assert_eq!(after, before, "an object or a row from before moved");
        assert!(version_row_after.unwrap().contains("Integer(28)"));
        assert!(!version_row_before.unwrap().contains("Integer(28)"));
        for t in NEW_TABLES {
            assert!(new[t].ends_with("\n[]"), "{t} is not empty");
        }
        let mut named: Vec<&str> = NEW_TABLES.to_vec();
        named.extend([
            "option_adjustments_by_book",
            "option_halts_open",
            "option_orders_by_book",
        ]);
        named.sort();
        let got: Vec<&str> = new
            .keys()
            .map(String::as_str)
            .filter(|n| !n.starts_with("sqlite_"))
            .collect();
        assert_eq!(got, named);
    }

    fn refused_by_check(r: rusqlite::Result<usize>) -> bool {
        matches!(&r, Err(e) if e.to_string().contains("CHECK constraint failed"))
    }

    #[test]
    fn the_option_orders_table_refuses_a_limit_premium_or_strike_not_above_0() {
        let s = store_with_me(5000.0);
        let k = spy_call();
        let put = |r: &str, strike: f64, limit: f64, est: f64| {
            s.conn().execute(
                &format!(
                    "INSERT INTO option_orders (strategy, mode, version, order_ref, session_day, {CONTRACT_COLS}, side, contracts, \
                     order_type, limit_price, est_premium, status, created_at, updated_at) \
                     VALUES ('me', 'paper', 'v', ?1, '2026-12-02', ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'BUY', 1, 'LMT', ?10, ?11, 'working', ?12, ?12)"
                ),
                params![
                    r,
                    k.con_id,
                    k.underlying,
                    k.expiry,
                    strike,
                    k.right,
                    k.multiplier,
                    k.local_symbol,
                    k.trading_class,
                    limit,
                    est,
                    now()
                ],
            )
        };
        for bad in [0.0, -1.0] {
            assert!(refused_by_check(put("a", 600.0, bad, 3.10)), "limit {bad}");
            assert!(refused_by_check(put("b", 600.0, 3.10, bad)), "est {bad}");
            assert!(refused_by_check(put("c", bad, 3.10, 3.10)), "strike {bad}");
        }
        assert!(rows(&s, "option_orders").is_empty());
        put("good", 600.0, 0.01, 0.01).unwrap();
        assert_eq!(rows(&s, "option_orders").len(), 1);
    }

    #[test]
    fn the_option_positions_table_refuses_a_strike_not_above_0() {
        let s = store_with_me(5000.0);
        let k = spy_call();
        let put = |con_id: i64, strike: f64| {
            s.conn().execute(
                &format!(
                    "INSERT INTO option_positions (strategy, mode, {CONTRACT_COLS}, contracts, avg_premium, updated_at) \
                     VALUES ('me', 'paper', ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 1, 3.10, ?9)"
                ),
                params![
                    con_id,
                    k.underlying,
                    k.expiry,
                    strike,
                    k.right,
                    k.multiplier,
                    k.local_symbol,
                    k.trading_class,
                    now()
                ],
            )
        };
        assert!(refused_by_check(put(1, 0.0)));
        assert!(refused_by_check(put(2, -600.0)));
        assert!(rows(&s, "option_positions").is_empty());
        put(3, 600.0).unwrap();
        assert_eq!(rows(&s, "option_positions").len(), 1);
    }

    #[test]
    fn a_buy_and_a_sale_book_premium_times_multiplier_with_commission() {
        let s = store_with_me(5000.0);
        put_order(
            &s,
            "meopt-20261202-756733123-BUY",
            Side::Buy,
            2.0,
            3.10,
            "2026-12-02",
        );
        let f = fill("meopt-20261202-756733123-BUY", "x1", Side::Buy, 2.0, 3.10);
        assert_eq!(s.record_option_fill(&f).unwrap(), OptionFillOutcome::Booked);
        assert!((cash(&s) - (5000.0 - 621.30)).abs() < 1e-9, "{}", cash(&s));
        assert_eq!(held(&s), (2.0, 3.10));
        let o = s
            .option_order_by_ref(Mode::Paper, "meopt-20261202-756733123-BUY")
            .unwrap()
            .unwrap();
        assert_eq!(o.status, "filled");
        assert_eq!(o.contract, spy_call());
        let r = &rows(&s, "option_fills")[0];
        assert_eq!(r["contracts_before"], 0.0);
        assert_eq!(r["avg_before"], 0.0);
        assert_eq!(r["status_before"], "working");
        assert_eq!(r["multiplier"], 100.0);
        assert_eq!(
            s.record_option_fill(&f).unwrap(),
            OptionFillOutcome::AlreadyBooked
        );
        assert!((cash(&s) - 4378.70).abs() < 1e-9);

        put_order(
            &s,
            "meopt-20261203-756733123-SELL",
            Side::Sell,
            2.0,
            3.40,
            "2026-12-03",
        );
        let f = fill("meopt-20261203-756733123-SELL", "x2", Side::Sell, 2.0, 3.40);
        assert_eq!(s.record_option_fill(&f).unwrap(), OptionFillOutcome::Booked);
        assert!((cash(&s) - (4378.70 + 678.70)).abs() < 1e-9, "{}", cash(&s));
        assert_eq!(held(&s), (0.0, 0.0));
        let r = &rows(&s, "option_fills")[1];
        assert_eq!(r["contracts_before"], 2.0);
        assert_eq!(r["avg_before"], 3.10);
    }

    #[test]
    fn two_buys_average_the_premium_and_a_part_fill_leaves_the_order_working() {
        let s = store_with_me(5000.0);
        put_order(&s, "r", Side::Buy, 3.0, 3.20, "2026-12-02");
        let mut f = fill("r", "x1", Side::Buy, 1.0, 3.00);
        f.commission = 0.0;
        s.record_option_fill(&f).unwrap();
        assert_eq!(
            s.option_order_by_ref(Mode::Paper, "r")
                .unwrap()
                .unwrap()
                .status,
            "working"
        );
        let mut f = fill("r", "x2", Side::Buy, 2.0, 3.15);
        f.commission = 0.0;
        s.record_option_fill(&f).unwrap();
        let (n, avg) = held(&s);
        assert_eq!(n, 3.0);
        assert!((avg - 3.10).abs() < 1e-9, "{avg}");
        assert!((cash(&s) - (5000.0 - 930.0)).abs() < 1e-9);
        assert_eq!(
            s.option_order_by_ref(Mode::Paper, "r")
                .unwrap()
                .unwrap()
                .status,
            "filled"
        );
    }

    #[test]
    fn a_sale_below_zero_contracts_books_nothing() {
        let s = store_with_me(5000.0);
        put_order(&s, "b", Side::Buy, 2.0, 3.10, "2026-12-02");
        s.record_option_fill(&fill("b", "x1", Side::Buy, 2.0, 3.10))
            .unwrap();
        put_order(&s, "s", Side::Sell, 3.0, 3.40, "2026-12-02");
        let cash_then = cash(&s);
        let fills_then = rows(&s, "option_fills");
        assert_eq!(
            s.record_option_fill(&fill("s", "x2", Side::Sell, 3.0, 3.40))
                .unwrap(),
            OptionFillOutcome::WouldGoNegative { held: 2.0 }
        );
        assert_eq!(cash(&s), cash_then);
        assert_eq!(held(&s), (2.0, 3.10));
        assert_eq!(rows(&s, "option_fills"), fills_then);
        assert_eq!(
            s.option_order_by_ref(Mode::Paper, "s")
                .unwrap()
                .unwrap()
                .status,
            "working"
        );
        let s = store_with_me(5000.0);
        put_order(&s, "s", Side::Sell, 1.0, 3.40, "2026-12-02");
        assert_eq!(
            s.record_option_fill(&fill("s", "x", Side::Sell, 1.0, 3.40))
                .unwrap(),
            OptionFillOutcome::WouldGoNegative { held: 0.0 }
        );
        assert!(s.option_positions("me", Mode::Paper).unwrap().is_empty());
        assert_eq!(cash(&s), 5000.0);
    }

    #[test]
    fn a_fill_not_of_the_orders_contract_or_side_or_with_no_order_books_nothing() {
        let s = store_with_me(5000.0);
        put_order(&s, "b", Side::Buy, 1.0, 3.10, "2026-12-02");
        let mut f = fill("b", "x1", Side::Buy, 1.0, 3.10);
        f.con_id = 1;
        assert!(matches!(
            s.record_option_fill(&f).unwrap(),
            OptionFillOutcome::NotTheOrders(_)
        ));
        let f = fill("b", "x2", Side::Sell, 1.0, 3.10);
        assert!(matches!(
            s.record_option_fill(&f).unwrap(),
            OptionFillOutcome::NotTheOrders(_)
        ));
        let f = fill("me-20261202-SPY-BUY", "x3", Side::Buy, 1.0, 3.10);
        assert_eq!(
            s.record_option_fill(&f).unwrap(),
            OptionFillOutcome::UnknownOrder
        );
        assert!(rows(&s, "option_fills").is_empty());
        assert!(s.option_positions("me", Mode::Paper).unwrap().is_empty());
        assert_eq!(cash(&s), 5000.0);
    }

    #[test]
    fn an_option_fill_with_no_book_writes_nothing() {
        let s = Store::open_in_memory().unwrap();
        put_order(&s, "b", Side::Buy, 1.0, 3.10, "2026-12-02");
        assert!(
            s.record_option_fill(&fill("b", "x1", Side::Buy, 1.0, 3.10))
                .is_err()
        );
        assert!(rows(&s, "option_fills").is_empty());
        assert!(rows(&s, "option_positions").is_empty());
    }

    #[test]
    fn an_option_fill_touches_no_stock_table_or_sum() {
        let s = store_with_me(5000.0);
        s.insert_order(&NewOrder {
            strategy: "me".into(),
            mode: Mode::Paper,
            version: "v".into(),
            order_ref: "me-20261202-SPY-BUY".into(),
            parent_ref: None,
            session_day: "2026-12-02".into(),
            symbol: "SPY".into(),
            side: Side::Buy,
            shares: 2.0,
            order_type: "LMT".into(),
            limit_price: Some(600.0),
            stop_price: None,
            est_price: 600.0,
        })
        .unwrap();
        assert_eq!(
            s.record_fill(&Fill {
                mode: Mode::Paper,
                order_ref: "me-20261202-SPY-BUY".into(),
                exec_id: "s1".into(),
                symbol: "SPY".into(),
                side: Side::Buy,
                shares: 1.0,
                price: 600.0,
                commission: 1.0,
                filled_at: "t".into(),
            })
            .unwrap(),
            FillOutcome::Booked
        );
        let stock = |s: &Store| {
            (
                rows(s, "positions"),
                rows(s, "orders"),
                rows(s, "fills"),
                s.day_value("me", Mode::Paper, "2026-12-02").unwrap(),
                s.working_buy_value("me", Mode::Paper).unwrap(),
                s.working_sell_shares("me", Mode::Paper, "SPY").unwrap(),
                s.position("me", Mode::Paper, "SPY").unwrap(),
                s.all_positions(Mode::Paper).unwrap(),
            )
        };
        let then = stock(&s);
        put_order(&s, "meopt-b", Side::Buy, 2.0, 3.10, "2026-12-02");
        put_order(&s, "meopt-w", Side::Buy, 1.0, 2.00, "2026-12-02");
        s.record_option_fill(&fill("meopt-b", "x1", Side::Buy, 2.0, 3.10))
            .unwrap();
        assert_eq!(stock(&s), then);
        assert_eq!(s.position("me", Mode::Paper, "SPY").unwrap(), 1.0);
    }

    #[test]
    fn working_values_and_the_day_total_count_the_multiplier() {
        let s = store_with_me(5000.0);
        assert_eq!(s.option_tied_buy_value("me", Mode::Paper).unwrap(), 0.0);
        assert_eq!(
            s.option_day_line_value("me", Mode::Paper, "2026-12-02")
                .unwrap(),
            0.0
        );
        put_order(&s, "b1", Side::Buy, 2.0, 3.10, "2026-12-02");
        put_order(&s, "b2", Side::Buy, 1.0, 1.50, "2026-12-02");
        put_order(&s, "s1", Side::Sell, 3.0, 4.00, "2026-12-02");
        put_order(&s, "s2", Side::Sell, 1.0, 4.00, "2026-12-01");
        s.conn()
            .execute_batch(
                "UPDATE option_orders SET status = 'cancelled' WHERE order_ref = 'b2';
                 UPDATE option_orders SET status = 'rejected' WHERE order_ref = 's2';",
            )
            .unwrap();
        assert!((s.option_tied_buy_value("me", Mode::Paper).unwrap() - 620.0).abs() < 1e-9);
        assert_eq!(
            s.option_working_sell_contracts("me", Mode::Paper, spy_call().con_id)
                .unwrap(),
            3.0
        );
        assert_eq!(
            s.option_working_sell_contracts("me", Mode::Paper, 1)
                .unwrap(),
            0.0
        );
        assert!(
            (s.option_day_line_value("me", Mode::Paper, "2026-12-02")
                .unwrap()
                - 620.0)
                .abs()
                < 1e-9
        );
        assert_eq!(
            s.option_day_line_value("me", Mode::Paper, "2026-12-01")
                .unwrap(),
            0.0
        );
        assert_eq!(s.option_tied_buy_value("me", Mode::Live).unwrap(), 0.0);
        assert_eq!(s.option_tied_buy_value("bot1", Mode::Paper).unwrap(), 0.0);
    }

    #[test]
    fn option_halts_are_per_contract_or_all_and_clear() {
        let s = store_with_me(5000.0);
        let id = spy_call().con_id;
        assert!(
            s.set_option_halt(
                "me",
                Mode::Paper,
                Some(id),
                "options_mismatch",
                "books 2, IBKR 1"
            )
            .unwrap()
        );
        assert!(
            !s.set_option_halt("me", Mode::Paper, Some(id), "options_mismatch", "again")
                .unwrap()
        );
        assert!(
            s.set_option_halt("me", Mode::Paper, None, "books_mismatch", "")
                .unwrap()
        );
        let h = s.option_halts(Some("me"), Mode::Paper).unwrap();
        assert_eq!(h.len(), 2);
        assert_eq!(h[0].con_id, Some(id));
        assert_eq!(h[1].con_id, None);
        assert!(s.option_halts(None, Mode::Live).unwrap().is_empty());
        assert!(
            s.option_halts(Some("bot1"), Mode::Paper)
                .unwrap()
                .is_empty()
        );
        assert!(
            s.halts(None, Mode::Paper).unwrap().is_empty(),
            "no stock halt"
        );
        assert_eq!(
            s.clear_option_halt("me", Mode::Paper, Some(id), "options_mismatch", "reconcile")
                .unwrap(),
            1
        );
        let h = s.option_halts(None, Mode::Paper).unwrap();
        assert_eq!(h.len(), 1);
        assert_eq!(h[0].con_id, None);
    }

    #[test]
    fn option_settings_have_no_row_and_no_seal_lines_until_set() {
        let s = Store::open_in_memory().unwrap();
        assert_eq!(s.option_settings().unwrap(), None);
        assert!(s.option_settings_seal_lines().unwrap().is_empty());
        let o = jeszies_lines();
        s.set_option_settings(&o, "Jeszie (screen)").unwrap();
        let (got, by, _) = s.option_settings().unwrap().unwrap();
        assert_eq!(got, o);
        assert_eq!(by, "Jeszie (screen)");
        let lines = s.option_settings_seal_lines().unwrap();
        assert_eq!(
            lines,
            vec![
                "option_settings.order_pct_bp = 1000",
                "option_settings.day_pct_bp = 3500",
                "option_settings.order_second_bp = 2500",
                "option_settings.day_second_bp = 6500",
            ]
        );
        let cols: Vec<String> = s
            .query_json("SELECT name FROM pragma_table_info('option_settings')", &[])
            .unwrap()
            .iter()
            .map(|r| r["name"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(
            cols,
            vec![
                "id",
                "order_pct_bp",
                "day_pct_bp",
                "order_second_bp",
                "day_second_bp",
                "set_by",
                "set_at"
            ]
        );
        for l in &lines {
            assert_eq!(l.matches(" = ").count(), 1, "{l}");
            assert!(!l.starts_with("password"), "{l}");
        }
        s.conn()
            .execute("UPDATE option_settings SET order_pct_bp = 2000", [])
            .unwrap();
        assert_eq!(
            s.option_settings_seal_lines().unwrap()[0],
            "option_settings.order_pct_bp = 2000"
        );
        let ch = s
            .query_json(
                "SELECT before, after, by FROM changes WHERE what = 'option_settings'",
                &[],
            )
            .unwrap();
        assert_eq!(ch.len(), 1);
        assert_eq!(ch[0]["before"], "");
        assert!(
            ch[0]["after"]
                .as_str()
                .unwrap()
                .contains("order_pct_bp = 1000")
        );
    }

    fn jeszies_lines() -> OptionSettings {
        OptionSettings {
            order_pct_bp: 1000,
            day_pct_bp: 3500,
            order_second_bp: 2500,
            day_second_bp: 6500,
        }
    }

    #[test]
    fn option_lines_are_1_to_10000_bp_and_a_first_line_not_above_its_second() {
        let s = Store::open_in_memory().unwrap();
        let o = jeszies_lines();
        let refused = [
            OptionSettings {
                order_pct_bp: 0,
                ..o
            },
            OptionSettings {
                day_pct_bp: -5,
                ..o
            },
            OptionSettings {
                order_second_bp: 10001,
                ..o
            },
            OptionSettings {
                day_second_bp: 0,
                ..o
            },
            OptionSettings {
                order_pct_bp: 3000,
                ..o
            },
            OptionSettings {
                day_pct_bp: 7000,
                ..o
            },
        ];
        for bad in refused {
            assert!(s.set_option_settings(&bad, "x").is_err(), "{bad:?}");
            assert_eq!(s.option_settings().unwrap(), None, "{bad:?}");
            assert!(
                s.conn()
                    .execute(
                        "INSERT INTO option_settings (id, order_pct_bp, day_pct_bp, order_second_bp, day_second_bp, set_by, set_at) \
                         VALUES (1, ?1, ?2, ?3, ?4, 'x', 't')",
                        params![
                            bad.order_pct_bp,
                            bad.day_pct_bp,
                            bad.order_second_bp,
                            bad.day_second_bp
                        ],
                    )
                    .is_err(),
                "{bad:?}"
            );
        }
        assert!(
            s.query_json("SELECT id FROM changes WHERE what = 'option_settings'", &[])
                .unwrap()
                .is_empty()
        );
        let edge = OptionSettings {
            order_pct_bp: 1,
            day_pct_bp: 10000,
            order_second_bp: 1,
            day_second_bp: 10000,
        };
        s.set_option_settings(&edge, "x").unwrap();
        assert_eq!(s.option_settings().unwrap().unwrap().0, edge);
        s.set_option_settings(&o, "x").unwrap();
        assert_eq!(s.option_settings().unwrap().unwrap().0, o);
    }

    fn adjust(con_before: f64, after: f64, cash_after: Option<f64>) -> OptionAdjust {
        OptionAdjust {
            strategy: "me".into(),
            mode: Mode::Paper,
            kind: OptionAdjustKind::Position,
            con_id: spy_call().con_id,
            contracts_before: con_before,
            contracts_after: after,
            avg_after: 0.0,
            cash_after,
            reason: "expiry".into(),
            words: "lapsed: the 2 contracts leave at $0.00".into(),
        }
    }

    #[test]
    fn an_option_adjustment_is_marked_and_undo_puts_it_back() {
        let s = store_with_me(5000.0);
        put_order(&s, "b", Side::Buy, 2.0, 3.10, "2026-12-02");
        s.record_option_fill(&fill("b", "x1", Side::Buy, 2.0, 3.10))
            .unwrap();
        let cash_then = cash(&s);
        assert!(
            s.adjust_option(&adjust(3.0, 0.0, None), "Jeszie (screen)")
                .is_err()
        );
        assert!(
            s.adjust_option(&adjust(2.0, -1.0, None), "Jeszie (screen)")
                .is_err()
        );
        assert!(rows(&s, "option_adjustments").is_empty());
        let batch = s
            .adjust_option(&adjust(2.0, 0.0, None), "Jeszie (screen)")
            .unwrap();
        assert_eq!(held(&s), (0.0, 0.0));
        assert_eq!(cash(&s), cash_then);
        let r = &s.option_adjustments(Mode::Paper).unwrap()[0];
        assert_eq!(r["contracts_before"], 2.0);
        assert_eq!(r["contracts_after"], 0.0);
        assert_eq!(r["avg_before"], 3.10);
        assert_eq!(r["by"], "Jeszie (screen)");
        assert_eq!(r["reason"], "expiry");
        assert_eq!(s.option_undoable("me", Mode::Paper).unwrap(), Some(batch));
        s.undo_option_adjustment("me", Mode::Paper, batch, "Jeszie (screen)")
            .unwrap();
        assert_eq!(held(&s), (2.0, 3.10));
        assert_eq!(cash(&s), cash_then);
        assert_eq!(s.option_undoable("me", Mode::Paper).unwrap(), None);
        assert!(
            s.undo_option_adjustment("me", Mode::Paper, batch, "x")
                .is_err()
        );
        let what: Vec<String> = s
            .query_json(
                "SELECT what FROM changes WHERE what LIKE 'option_adjustment%' ORDER BY id",
                &[],
            )
            .unwrap()
            .iter()
            .map(|r| r["what"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(what, vec![OPTION_ADJUSTMENT, OPTION_ADJUSTMENT_UNDONE]);
    }

    #[test]
    fn an_option_adjustment_with_cash_undoes_the_cash_and_not_after_an_order() {
        let s = store_with_me(5000.0);
        put_order(&s, "b", Side::Buy, 2.0, 3.10, "2026-12-02");
        s.record_option_fill(&fill("b", "x1", Side::Buy, 2.0, 3.10))
            .unwrap();
        let cash_then = cash(&s);
        let batch = s
            .adjust_option(
                &adjust(2.0, 0.0, Some(cash_then + 500.0)),
                "Jeszie (screen)",
            )
            .unwrap();
        assert!((cash(&s) - (cash_then + 500.0)).abs() < 1e-9);
        s.conn()
            .execute("UPDATE books SET cash = cash + 1 WHERE strategy = 'me'", [])
            .unwrap();
        assert!(
            s.undo_option_adjustment("me", Mode::Paper, batch, "x")
                .is_err()
        );
        s.conn()
            .execute("UPDATE books SET cash = cash - 1 WHERE strategy = 'me'", [])
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        put_order(&s, "b2", Side::Buy, 1.0, 1.0, "2026-12-02");
        assert_eq!(s.option_undoable("me", Mode::Paper).unwrap(), None);
        assert!(
            s.undo_option_adjustment("me", Mode::Paper, batch, "x")
                .is_err()
        );
        assert_eq!(held(&s), (0.0, 0.0));
        assert!((cash(&s) - (cash_then + 500.0)).abs() < 1e-9);
    }

    #[test]
    fn jeszies_own_count_moves_only_by_an_adjustment_never_below_zero() {
        let s = store_with_me(5000.0);
        let id = spy_call().con_id;
        assert_eq!(s.option_own(Mode::Paper, id).unwrap(), 0.0);
        let own = |before: f64, after: f64| OptionAdjust {
            kind: OptionAdjustKind::Own,
            reason: "my_trade".into(),
            words: "your own app trade".into(),
            ..adjust(before, after, None)
        };
        assert!(s.adjust_option(&own(0.0, -1.0), "Jeszie (screen)").is_err());
        let batch = s.adjust_option(&own(0.0, 3.0), "Jeszie (screen)").unwrap();
        assert_eq!(s.option_own(Mode::Paper, id).unwrap(), 3.0);
        assert_eq!(s.option_own(Mode::Live, id).unwrap(), 0.0);
        assert_eq!(cash(&s), 5000.0);
        assert!(s.option_positions("me", Mode::Paper).unwrap().is_empty());
        s.undo_option_adjustment("me", Mode::Paper, batch, "Jeszie (screen)")
            .unwrap();
        assert_eq!(s.option_own(Mode::Paper, id).unwrap(), 0.0);
        assert!(
            s.conn()
                .execute(
                    "INSERT INTO option_own (mode, con_id, contracts, recorded_at) VALUES ('paper', 1, -1, 't')",
                    [],
                )
                .is_err(),
            "the table itself refuses below zero"
        );
    }

    #[test]
    fn a_position_adjustment_needs_the_books_row() {
        let s = store_with_me(5000.0);
        assert!(s.adjust_option(&adjust(0.0, 1.0, None), "x").is_err());
        assert!(rows(&s, "option_adjustments").is_empty());
        assert!(rows(&s, "option_positions").is_empty());
    }

    fn tools() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools")
    }

    fn snapshot(db: &std::path::Path, root: &std::path::Path, name: &str) -> serde_json::Value {
        let out = std::process::Command::new("python3")
            .arg("-I")
            .arg(tools().join("install_snapshot.py"))
            .arg(db)
            .arg(root)
            .output()
            .expect("python3");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        std::fs::write(root.join(name), &out.stdout).unwrap();
        serde_json::from_slice(&out.stdout).unwrap()
    }

    fn check(root: &std::path::Path, a: &str, b: &str) -> (i32, String) {
        let out = std::process::Command::new("python3")
            .arg("-I")
            .arg(tools().join("install_check.py"))
            .arg(root.join(a))
            .arg(root.join(b))
            .output()
            .expect("python3");
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).trim().to_string(),
        )
    }

    #[test]
    fn the_install_check_reads_the_old_tables_as_before_and_the_new_ones() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let db = root.join("station.db");
        store_at_27(&db);
        let before = snapshot(&db, root, "before.json");
        drop(Store::open(&db).unwrap());
        let after = snapshot(&db, root, "after.json");
        let old: Vec<&str> = before
            .as_object()
            .unwrap()
            .keys()
            .filter(|k| !k.starts_with("option_"))
            .map(String::as_str)
            .collect();
        assert!(old.contains(&"orders") && old.contains(&"limit_settings"));
        for k in &old {
            assert_eq!(before[k], after[k], "{k}");
        }
        assert_eq!(before["books"].as_array().unwrap().len(), 2);
        for t in NEW_TABLES {
            assert_eq!(before[t], serde_json::json!([]), "{t}");
            assert_eq!(after[t], serde_json::json!([]), "{t}");
        }
        assert_eq!(check(root, "before.json", "after.json"), (0, "same".into()));

        let s = Store::open(&db).unwrap();
        put_order(&s, "meopt-b", Side::Buy, 2.0, 3.10, "2026-12-02");
        s.record_option_fill(&fill("meopt-b", "x1", Side::Buy, 2.0, 3.10))
            .unwrap();
        s.set_option_halt("me", Mode::Paper, None, "books_mismatch", "")
            .unwrap();
        s.set_option_settings(&jeszies_lines(), "t").unwrap();
        let mut own = adjust(0.0, 1.0, None);
        own.kind = OptionAdjustKind::Own;
        s.adjust_option(&own, "t").unwrap();
        drop(s);
        let full = snapshot(&db, root, "full.json");
        for t in NEW_TABLES {
            assert_eq!(full[t].as_array().unwrap().len(), 1, "{t}: {}", full[t]);
        }
        assert_eq!(check(root, "full.json", "full.json"), (0, "same".into()));

        let mut v = full.clone();
        v["option_fills"][0][8] = serde_json::json!(9.99);
        std::fs::write(root.join("fill.json"), v.to_string()).unwrap();
        let (code, said) = check(root, "full.json", "fill.json");
        assert_eq!(code, 3, "{said}");
        assert!(said.contains("option fills"), "{said}");
        let mut v = full.clone();
        v["option_settings"][0][1] = serde_json::json!(500.0);
        std::fs::write(root.join("caps.json"), v.to_string()).unwrap();
        assert_eq!(check(root, "full.json", "caps.json").0, 3);
        let mut v = full.clone();
        v["option_own"][0][2] = serde_json::json!(0.0);
        std::fs::write(root.join("own.json"), v.to_string()).unwrap();
        assert_eq!(check(root, "full.json", "own.json").0, 3);
        let mut v = full.clone();
        let n = v["option_orders"][0].as_array().unwrap().len();
        v["option_orders"][0][n - 1] = serde_json::json!("cancelled");
        std::fs::write(root.join("status.json"), v.to_string()).unwrap();
        let (code, said) = check(root, "full.json", "status.json");
        assert_eq!(code, 4, "{said}");
        assert!(said.contains("option_orders"), "{said}");
        let mut v = full.clone();
        v["option_orders"][0][9] = serde_json::json!(9.0);
        std::fs::write(root.join("price.json"), v.to_string()).unwrap();
        assert_eq!(check(root, "full.json", "price.json").0, 3);
        let o = full["option_orders"][0].as_array().unwrap();
        assert_eq!(o[12], serde_json::json!("SPY"));
        assert_eq!(o[14], serde_json::json!(600.0));
        assert_eq!(o[15], serde_json::json!("C"));
        assert_eq!(o[17], serde_json::json!("SPY"));
        assert_eq!(full["option_positions"][0][7], serde_json::json!(600.0));
        assert_eq!(full["option_fills"][0][13], serde_json::json!("working"));
        let mut v = full.clone();
        v["option_orders"][0][14] = serde_json::json!(605.0);
        std::fs::write(root.join("strike.json"), v.to_string()).unwrap();
        let (code, said) = check(root, "full.json", "strike.json");
        assert_eq!(code, 3, "{said}");
        assert!(said.contains("option orders"), "{said}");
        let mut v = full.clone();
        v["option_fills"][0][11] = serde_json::json!(5.0);
        std::fs::write(root.join("held.json"), v.to_string()).unwrap();
        let (code, said) = check(root, "full.json", "held.json");
        assert_eq!(code, 3, "{said}");
        assert!(said.contains("option fills"), "{said}");
        for i in 5..=11 {
            let mut v = full.clone();
            v["option_positions"][0][i] = serde_json::json!("changed");
            std::fs::write(root.join("pstrike.json"), v.to_string()).unwrap();
            let (code, said) = check(root, "full.json", "pstrike.json");
            assert_eq!(code, 3, "{i}: {said}");
            assert!(
                said.contains("option positions from before lost or changed their contract"),
                "{said}"
            );
        }
        let mut v = full.clone();
        v["option_positions"] = serde_json::json!([]);
        std::fs::write(root.join("pgone.json"), v.to_string()).unwrap();
        assert_eq!(check(root, "full.json", "pgone.json").0, 3);
        let mut v = full.clone();
        v["option_positions"][0][4] = serde_json::json!(9.5);
        std::fs::write(root.join("pavg.json"), v.to_string()).unwrap();
        let (code, said) = check(root, "full.json", "pavg.json");
        assert_eq!(code, 4, "{said}");
        assert!(said.contains("option_positions"), "{said}");
        let mut v = full.clone();
        v["option_positions"][0][3] = serde_json::json!(0.0);
        v["host_state"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!([
                "host",
                "paper",
                "pre_open:2026-12-03",
                "done",
                "t"
            ]));
        std::fs::write(root.join("run.json"), v.to_string()).unwrap();
        let (code, said) = check(root, "full.json", "run.json");
        assert_eq!(code, 0, "{said}");
        assert!(
            said.starts_with("note:") && said.contains("option_positions"),
            "{said}"
        );
    }

    fn door_order(
        order_ref: &str,
        side: Side,
        contracts: f64,
        limit: f64,
        day: &str,
    ) -> NewOptionOrder {
        NewOptionOrder {
            strategy: "me".into(),
            mode: Mode::Paper,
            version: "v".into(),
            order_ref: order_ref.into(),
            session_day: day.into(),
            contract: spy_call(),
            side,
            contracts,
            limit_price: limit,
        }
    }

    fn option_order_count(s: &Store) -> i64 {
        s.conn()
            .query_row("SELECT COUNT(*) FROM option_orders", [], |r| r.get(0))
            .unwrap()
    }

    #[test]
    fn the_option_order_writer_refuses_a_bad_order_itself_with_nothing_written() {
        let s = store_with_me(5000.0);
        let good = door_order(
            "meopt-20261202-756733123-BUY-1",
            Side::Buy,
            2.0,
            3.10,
            "2026-12-02",
        );
        let mut bad: Vec<(&str, NewOptionOrder)> = vec![];
        let mut o = good.clone();
        o.strategy = "bot1".into();
        bad.push(("bot1", o));
        for name in ["meow", "me2", "claude", ""] {
            let mut o = good.clone();
            o.strategy = name.into();
            bad.push(("another book", o));
        }
        let mut o = good.clone();
        o.order_ref = "me-20261202-SPY-BUY".into();
        bad.push(("a stock reference", o));
        for m in [0.0, 50.0, 1000.0, 10.0, f64::NAN] {
            let mut o = good.clone();
            o.contract.multiplier = m;
            bad.push(("multiplier", o));
        }
        for p in [0.0, -1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let mut o = good.clone();
            o.limit_price = p;
            bad.push(("limit", o));
            let mut o = good.clone();
            o.contract.strike = p;
            bad.push(("strike", o));
        }
        for r in ["", "X", "c", "CALL", "PUT"] {
            let mut o = good.clone();
            o.contract.right = r.into();
            bad.push(("right", o));
        }
        for n in [0.0, -1.0, 0.5, 1.5, f64::NAN, f64::INFINITY] {
            let mut o = good.clone();
            o.contracts = n;
            bad.push(("contracts", o));
        }
        let mut o = good.clone();
        o.contract.con_id = 0;
        bad.push(("con id", o));
        let mut o = good.clone();
        o.contract.expiry = "20261218".into();
        bad.push(("expiry", o));
        for (what, o) in bad {
            match s.insert_option_order_with_own(&o, None, "t").unwrap() {
                OptionInsert::Refused(_) => {}
                other => panic!("{what}: {other:?}"),
            }
            assert_eq!(option_order_count(&s), 0, "{what}: nothing written");
        }
        assert!(matches!(
            s.insert_option_order_with_own(&good, None, "t").unwrap(),
            OptionInsert::Inserted(_)
        ));
        let row = s
            .option_order_by_ref(Mode::Paper, &good.order_ref)
            .unwrap()
            .unwrap();
        assert_eq!(row.est_premium, row.limit_price);
        assert_eq!(row.status, "sending");
        assert!(crate::STATUSES.contains(&row.status.as_str()));
        assert_eq!(row.order_type, "LMT");
        assert_eq!(
            s.insert_option_order_with_own(&good, None, "t").unwrap(),
            OptionInsert::Duplicate
        );
        assert_eq!(option_order_count(&s), 1);
        assert!(
            s.update_option_order(Mode::Paper, &good.order_ref, "halfway", None, "")
                .is_err()
        );
        s.update_option_order(
            Mode::Paper,
            &good.order_ref,
            "working",
            Some(7),
            "Submitted",
        )
        .unwrap();
        let row = s
            .option_order_by_ref(Mode::Paper, &good.order_ref)
            .unwrap()
            .unwrap();
        assert_eq!(
            (row.status.as_str(), row.broker_order_id),
            ("working", Some(7))
        );
        assert!(
            s.option_order_by_ref(Mode::Live, &good.order_ref)
                .unwrap()
                .is_none()
        );
    }

    fn day_sum(s: &Store, day: &str) -> f64 {
        s.option_day_line_value("me", Mode::Paper, day).unwrap()
    }

    fn door_put(
        s: &Store,
        r: &str,
        side: Side,
        contracts: f64,
        limit: f64,
        day: &str,
        status: &str,
    ) {
        assert!(matches!(
            s.insert_option_order_with_own(&door_order(r, side, contracts, limit, day), None, "t")
                .unwrap(),
            OptionInsert::Inserted(_)
        ));
        s.update_option_order(Mode::Paper, r, status, Some(1), "")
            .unwrap();
    }

    #[test]
    fn a_filled_buy_counts_in_the_day_line_at_its_fill_premium() {
        let s = store_with_me(5000.0);
        door_put(
            &s,
            "meopt-20261202-756733123-BUY-1",
            Side::Buy,
            2.0,
            3.10,
            "2026-12-02",
            "working",
        );
        s.record_option_fill(&fill(
            "meopt-20261202-756733123-BUY-1",
            "e1",
            Side::Buy,
            2.0,
            3.00,
        ))
        .unwrap();
        assert!((day_sum(&s, "2026-12-02") - 600.0).abs() < 1e-6);
    }

    #[test]
    fn a_working_buy_counts_in_the_day_line_at_its_limit() {
        let s = store_with_me(5000.0);
        door_put(
            &s,
            "meopt-20261202-756733123-BUY-1",
            Side::Buy,
            2.0,
            3.10,
            "2026-12-02",
            "working",
        );
        assert!((day_sum(&s, "2026-12-02") - 620.0).abs() < 1e-6);
        door_put(
            &s,
            "meopt-20261202-756733123-BUY-2",
            Side::Buy,
            1.0,
            1.00,
            "2026-12-02",
            "unknown",
        );
        door_put(
            &s,
            "meopt-20261202-756733123-BUY-3",
            Side::Buy,
            1.0,
            1.00,
            "2026-12-02",
            "sending",
        );
        assert!((day_sum(&s, "2026-12-02") - 820.0).abs() < 1e-6);
    }

    #[test]
    fn a_buy_cancelled_unfilled_counts_nothing_in_the_day_line() {
        let s = store_with_me(5000.0);
        door_put(
            &s,
            "meopt-20261202-756733123-BUY-1",
            Side::Buy,
            2.0,
            3.10,
            "2026-12-02",
            "cancelled",
        );
        door_put(
            &s,
            "meopt-20261202-756733123-BUY-2",
            Side::Buy,
            2.0,
            3.10,
            "2026-12-02",
            "rejected",
        );
        assert_eq!(day_sum(&s, "2026-12-02"), 0.0);
    }

    #[test]
    fn a_part_filled_then_cancelled_buy_counts_its_filled_part_only() {
        let s = store_with_me(5000.0);
        let r = "meopt-20261202-756733123-BUY-1";
        door_put(&s, r, Side::Buy, 3.0, 3.10, "2026-12-02", "working");
        s.record_option_fill(&fill(r, "e1", Side::Buy, 1.0, 3.05))
            .unwrap();
        assert!((day_sum(&s, "2026-12-02") - (305.0 + 620.0)).abs() < 1e-6);
        s.update_option_order(Mode::Paper, r, "cancelled", None, "")
            .unwrap();
        assert!((day_sum(&s, "2026-12-02") - 305.0).abs() < 1e-6);
    }

    #[test]
    fn a_sale_counts_nothing_in_the_day_line() {
        let s = store_with_me(5000.0);
        door_put(
            &s,
            "meopt-20261202-756733123-BUY-1",
            Side::Buy,
            2.0,
            3.00,
            "2026-12-02",
            "working",
        );
        s.record_option_fill(&fill(
            "meopt-20261202-756733123-BUY-1",
            "e1",
            Side::Buy,
            2.0,
            3.00,
        ))
        .unwrap();
        let before = day_sum(&s, "2026-12-02");
        door_put(
            &s,
            "meopt-20261202-756733123-SELL-1",
            Side::Sell,
            2.0,
            3.40,
            "2026-12-02",
            "working",
        );
        assert_eq!(day_sum(&s, "2026-12-02"), before);
        s.record_option_fill(&fill(
            "meopt-20261202-756733123-SELL-1",
            "e2",
            Side::Sell,
            2.0,
            3.40,
        ))
        .unwrap();
        assert_eq!(day_sum(&s, "2026-12-02"), before);
    }

    #[test]
    fn yesterdays_buys_count_nothing_in_the_day_line() {
        let s = store_with_me(5000.0);
        door_put(
            &s,
            "meopt-20261201-756733123-BUY-1",
            Side::Buy,
            2.0,
            3.10,
            "2026-12-01",
            "working",
        );
        door_put(
            &s,
            "meopt-20261201-756733123-BUY-2",
            Side::Buy,
            1.0,
            3.10,
            "2026-12-01",
            "working",
        );
        s.record_option_fill(&fill(
            "meopt-20261201-756733123-BUY-2",
            "e1",
            Side::Buy,
            1.0,
            3.00,
        ))
        .unwrap();
        assert_eq!(day_sum(&s, "2026-12-02"), 0.0);
        assert!(day_sum(&s, "2026-12-01") > 0.0);
    }

    #[test]
    fn option_orders_after_an_adjustment_are_counted_for_its_undo() {
        let s = store_with_me(5000.0);
        assert_eq!(
            s.option_orders_since_adjustment("me", Mode::Paper).unwrap(),
            0
        );
        s.adjust_cash(
            "me",
            Mode::Paper,
            crate::CashHow::Add,
            100.0,
            crate::CashReason::Deposit,
            "test",
        )
        .unwrap();
        assert_eq!(
            s.option_orders_since_adjustment("me", Mode::Paper).unwrap(),
            0
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
        door_put(
            &s,
            "meopt-20261202-756733123-BUY-1",
            Side::Buy,
            1.0,
            1.0,
            "2026-12-02",
            "working",
        );
        assert_eq!(
            s.option_orders_since_adjustment("me", Mode::Paper).unwrap(),
            1
        );
        assert_eq!(
            s.option_orders_since_adjustment("me", Mode::Live).unwrap(),
            0
        );
    }

    #[test]
    fn other_books_symbols_leave_the_me_book_out() {
        let s = store_with_me(5000.0);
        for (strategy, symbol) in [("bot1", "gldm"), ("claude", "XLY"), ("me", "SPY")] {
            s.insert_order(&NewOrder {
                strategy: strategy.into(),
                mode: Mode::Paper,
                version: "v".into(),
                order_ref: format!("{strategy}-x"),
                parent_ref: None,
                session_day: "2026-12-02".into(),
                symbol: symbol.into(),
                side: Side::Buy,
                shares: 1.0,
                order_type: "LMT".into(),
                limit_price: Some(1.0),
                stop_price: None,
                est_price: 1.0,
            })
            .unwrap();
        }
        let got = s.other_books_symbols().unwrap();
        assert!(got.contains("GLDM") && got.contains("XLY"), "{got:?}");
        assert!(!got.contains("SPY"));
    }

    #[test]
    fn a_buy_ties_its_unbooked_rest_until_every_contract_is_booked() {
        let s = store_with_me(5000.0);
        let tied = |s: &Store| s.option_tied_buy_value("me", Mode::Paper).unwrap();
        let line = |s: &Store| {
            s.option_day_line_value("me", Mode::Paper, "2026-12-02")
                .unwrap()
        };
        assert_eq!(tied(&s), 0.0);
        assert_eq!(line(&s), 0.0);
        let a = "meopt-20261202-756733123-BUY-1";
        door_put(&s, a, Side::Buy, 3.0, 3.10, "2026-12-02", "filled");
        assert!((tied(&s) - 930.0).abs() < 1e-6);
        assert!((line(&s) - 930.0).abs() < 1e-6);
        s.record_option_fill(&fill(a, "e1", Side::Buy, 1.0, 3.00))
            .unwrap();
        assert!((tied(&s) - 620.0).abs() < 1e-6);
        assert!((line(&s) - (300.0 + 620.0)).abs() < 1e-6);
        s.record_option_fill(&fill(a, "e2", Side::Buy, 2.0, 3.00))
            .unwrap();
        assert_eq!(tied(&s), 0.0);
        assert!((line(&s) - 900.0).abs() < 1e-6);
        let g = "meopt-20261202-756733123-BUY-2";
        door_put(&s, g, Side::Buy, 1.0, 2.00, "2026-12-02", "gone");
        assert!((tied(&s) - 200.0).abs() < 1e-6);
        assert!((line(&s) - 1100.0).abs() < 1e-6);
        for (r, st) in [
            ("meopt-20261202-756733123-BUY-3", "cancelled"),
            ("meopt-20261202-756733123-BUY-4", "rejected"),
        ] {
            door_put(&s, r, Side::Buy, 5.0, 2.00, "2026-12-02", st);
        }
        door_put(
            &s,
            "meopt-20261202-756733123-SELL-1",
            Side::Sell,
            1.0,
            2.00,
            "2026-12-02",
            "working",
        );
        assert!((tied(&s) - 200.0).abs() < 1e-6);
        assert!((line(&s) - 1100.0).abs() < 1e-6);
        assert_eq!(s.option_tied_buy_value("me", Mode::Live).unwrap(), 0.0);
        assert_eq!(s.option_tied_buy_value("bot1", Mode::Paper).unwrap(), 0.0);
    }
}
