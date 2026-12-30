use anyhow::{Context, Result, bail};
use rusqlite::{OptionalExtension, params};
use station_core::{Mode, Side};

use super::{Insert, Store, insert_change_in, now, write_tx};

type Row = serde_json::Map<String, serde_json::Value>;

pub const BOOKS_FOLLOW: &str = "books_follow_broker";
pub const BOOK_CASH: &str = "book_cash";
pub const ADJUSTMENT_UNDONE: &str = "book_adjustment_undone";
pub const ADJUSTMENT_NOTE: &str = "book_adjustment";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CashRule {
    Unchanged,
    ByValue,
    ToMoney,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BookTarget {
    pub strategy: String,
    pub before: f64,
    pub after: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CashHow {
    Add,
    Take,
    Set,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CashReason {
    Deposit,
    Withdrawal,
    Correction,
    Reset,
}

impl CashReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Deposit => "deposit",
            Self::Withdrawal => "withdrawal",
            Self::Correction => "correction",
            Self::Reset => "reset to the starting amount",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "deposit" => Self::Deposit,
            "withdrawal" => Self::Withdrawal,
            "correction" => Self::Correction,
            "reset" => Self::Reset,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone)]
pub struct NewReconcileOrder {
    pub mode: Mode,
    pub version: String,
    pub order_ref: String,
    pub session_day: String,
    pub symbol: String,
    pub side: Side,
    pub shares: f64,
    pub limit_price: f64,
    pub est_price: f64,
    pub books_shares: f64,
    pub broker_shares: f64,
    pub by: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ReconcileOrder {
    pub order_ref: String,
    pub session_day: String,
    pub symbol: String,
    pub side: Side,
    pub shares: f64,
    pub limit_price: f64,
    pub broker_order_id: Option<i64>,
    pub status: String,
    pub detail: String,
    pub created_at: String,
    pub filled: f64,
    pub commission: f64,
    pub commission_unknown: i64,
}

impl ReconcileOrder {
    pub fn is_working(&self) -> bool {
        super::WORKING.contains(&self.status.as_str())
    }
}

fn money(x: f64) -> String {
    format!("${x:.2}")
}

fn book_cash_money(
    tx: &rusqlite::Transaction<'_>,
    strategy: &str,
    mode: Mode,
) -> Result<(f64, f64)> {
    tx.query_row(
        "SELECT cash, money FROM books WHERE strategy = ?1 AND mode = ?2",
        params![strategy, mode.as_str()],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()?
    .with_context(|| format!("{strategy} has no {mode} book"))
}

fn position_in(
    tx: &rusqlite::Transaction<'_>,
    strategy: &str,
    mode: Mode,
    symbol: &str,
) -> Result<(f64, f64)> {
    Ok(tx
        .query_row(
            "SELECT shares, avg_price FROM positions WHERE strategy = ?1 AND mode = ?2 AND symbol = ?3",
            params![strategy, mode.as_str(), symbol],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .unwrap_or((0.0, 0.0)))
}

fn set_position(
    tx: &rusqlite::Transaction<'_>,
    strategy: &str,
    mode: Mode,
    symbol: &str,
    shares: f64,
    avg: f64,
) -> Result<()> {
    tx.execute(
        "INSERT INTO positions (strategy, mode, symbol, shares, avg_price, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
         ON CONFLICT (strategy, mode, symbol) DO UPDATE SET shares = ?4, avg_price = ?5, updated_at = ?6",
        params![strategy, mode.as_str(), symbol, shares, avg, now()],
    )?;
    Ok(())
}

fn next_batch(tx: &rusqlite::Transaction<'_>) -> Result<i64> {
    Ok(tx.query_row(
        "SELECT COALESCE(MAX(batch), 0) + 1 FROM book_adjustments",
        [],
        |r| r.get(0),
    )?)
}

impl Store {
    #[allow(clippy::too_many_arguments)]
    pub fn books_follow_broker(
        &self,
        mode: Mode,
        symbol: &str,
        targets: &[BookTarget],
        price: Option<f64>,
        cash: CashRule,
        why: &str,
        by: &str,
    ) -> Result<(i64, Vec<String>)> {
        let mut c = self.conn();
        let tx = write_tx(&mut c)?;
        let batch = next_batch(&tx)?;
        let mut lines = vec![];
        for t in targets {
            if !t.after.is_finite() || t.after < -1e-9 {
                bail!("{}: shares must be 0 or more; nothing written", t.strategy);
            }
            let (cash_before, money_before) = book_cash_money(&tx, &t.strategy, mode)?;
            let (shares, avg) = position_in(&tx, &t.strategy, mode, symbol)?;
            if (shares - t.before).abs() > 1e-9 {
                bail!(
                    "{}'s {symbol} changed after it was read ({} then, {shares} now); nothing written",
                    t.strategy,
                    t.before
                );
            }
            let added = t.after - shares;
            let (new_avg, value) = if added > 1e-9 {
                let p = price
                    .filter(|p| p.is_finite() && *p > 0.0)
                    .context("a price for the shares added; nothing written")?;
                ((shares * avg + added * p) / t.after, -added * p)
            } else if t.after.abs() < 1e-9 {
                (0.0, shares * avg)
            } else {
                (avg, -added * avg)
            };
            let new_cash = match cash {
                CashRule::Unchanged => cash_before,
                CashRule::ByValue => cash_before + value,
                CashRule::ToMoney => {
                    let others: i64 = tx.query_row(
                        "SELECT COUNT(*) FROM positions WHERE strategy = ?1 AND mode = ?2 AND symbol != ?3 AND shares != 0",
                        params![t.strategy, mode.as_str(), symbol],
                        |r| r.get(0),
                    )?;
                    if t.after.abs() > 1e-9 || others > 0 {
                        bail!(
                            "{}: cash goes to its money only when the book ends holding nothing; nothing written",
                            t.strategy
                        );
                    }
                    money_before
                }
            };
            if cash != CashRule::Unchanged && new_cash < -1e-9 && new_cash < cash_before {
                bail!(
                    "{}: its cash would go to {}, below zero; nothing written (leave the cash as it is, or set it after)",
                    t.strategy,
                    money(new_cash)
                );
            }
            set_position(&tx, &t.strategy, mode, symbol, t.after, new_avg)?;
            tx.execute(
                "UPDATE books SET cash = ?3 WHERE strategy = ?1 AND mode = ?2",
                params![t.strategy, mode.as_str(), new_cash],
            )?;
            let held = |sh: f64, a: f64| {
                if sh.abs() < 1e-9 {
                    format!("no {symbol}")
                } else {
                    format!("{sh} {symbol} at {} average", money(a))
                }
            };
            let before = format!(
                "{} {mode}: {}, cash {}",
                t.strategy,
                held(shares, avg),
                money(cash_before)
            );
            let cash_words = match cash {
                CashRule::Unchanged => "cash unchanged".to_string(),
                CashRule::ByValue => format!(
                    "cash moved by {} (the shares' value at {})",
                    money(new_cash - cash_before),
                    if added > 1e-9 {
                        "the price given"
                    } else {
                        "their average cost"
                    }
                ),
                CashRule::ToMoney => "cash set to its money".to_string(),
            };
            let after = format!(
                "{} {mode}: {}, cash {} ({cash_words}). {why}",
                t.strategy,
                held(t.after, new_avg),
                money(new_cash)
            );
            insert_change_in(&tx, (BOOKS_FOLLOW, &before, &after, by))?;
            tx.execute(
                "INSERT INTO book_adjustments (batch, strategy, mode, kind, symbol, shares_before, shares_after, avg_before, avg_after, price, \
                 cash_before, cash_after, money_before, money_after, reason, words, by, created_at) \
                 VALUES (?1, ?2, ?3, 'position', ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?12, ?13, ?14, ?15, ?16)",
                params![
                    batch,
                    t.strategy,
                    mode.as_str(),
                    symbol,
                    shares,
                    t.after,
                    avg,
                    new_avg,
                    price.filter(|_| added > 1e-9),
                    cash_before,
                    new_cash,
                    money_before,
                    BOOKS_FOLLOW,
                    after,
                    by,
                    now()
                ],
            )?;
            let text = serde_json::json!({
                "symbol": symbol,
                "before": {"shares": shares, "avg_price": avg, "cash": cash_before, "money": money_before},
                "after": {"shares": t.after, "avg_price": new_avg, "cash": new_cash, "money": money_before},
                "price": price.filter(|_| added > 1e-9),
                "why": why,
                "by": by,
            });
            tx.execute(
                "INSERT INTO notes (strategy, mode, kind, ref, text, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![t.strategy, mode.as_str(), ADJUSTMENT_NOTE, batch.to_string(), text.to_string(), now()],
            )?;
            lines.push(after);
        }
        if lines.is_empty() {
            bail!("no book to change; nothing written");
        }
        tx.commit()?;
        Ok((batch, lines))
    }

    pub fn adjust_cash(
        &self,
        strategy: &str,
        mode: Mode,
        how: CashHow,
        amount: f64,
        reason: CashReason,
        by: &str,
    ) -> Result<(i64, String)> {
        if !amount.is_finite() || amount < 0.0 || (how != CashHow::Set && amount <= 0.0) {
            bail!("an amount above $0; nothing changed");
        }
        let mut c = self.conn();
        let tx = write_tx(&mut c)?;
        let (cash, money_was) = book_cash_money(&tx, strategy, mode)?;
        if reason == CashReason::Reset && how != CashHow::Set {
            bail!("a reset sets the cash to the starting amount: use Set to; nothing changed");
        }
        let new_cash = match how {
            CashHow::Add => cash + amount,
            CashHow::Take => cash - amount,
            CashHow::Set => amount,
        };
        let new_money = if reason == CashReason::Reset {
            let held: i64 = tx.query_row(
                "SELECT COUNT(*) FROM positions WHERE strategy = ?1 AND mode = ?2 AND shares != 0",
                params![strategy, mode.as_str()],
                |r| r.get(0),
            )?;
            if held > 0 {
                bail!(
                    "{strategy} holds shares: a reset to the starting amount is for a book that holds nothing; nothing changed"
                );
            }
            amount
        } else {
            money_was + (new_cash - cash)
        };
        if new_cash < cash - 1e-9 {
            let tied: f64 = tx.query_row(
                "SELECT COALESCE(SUM(shares * est_price), 0) FROM orders WHERE strategy = ?1 AND mode = ?2 \
                 AND side = 'BUY' AND order_type != 'STP' AND status IN ('sending', 'working', 'unknown')",
                params![strategy, mode.as_str()],
                |r| r.get(0),
            )?;
            if new_cash < -1e-9 {
                bail!(
                    "{strategy}'s cash would be {}, below zero; nothing changed",
                    money(new_cash)
                );
            }
            if new_cash + 1e-9 < tied {
                bail!(
                    "{strategy}'s cash would be {}, below the {} its working buys need; nothing changed",
                    money(new_cash),
                    money(tied)
                );
            }
        }
        tx.execute(
            "UPDATE books SET cash = ?3, money = ?4 WHERE strategy = ?1 AND mode = ?2",
            params![strategy, mode.as_str(), new_cash, new_money],
        )?;
        let batch = next_batch(&tx)?;
        let before = format!(
            "{strategy} {mode}: cash {}, money {}",
            money(cash),
            money(money_was)
        );
        let after = format!(
            "{strategy} {mode}: cash {}, money {} ({}: a cash adjustment, not a trade and not a gain or loss)",
            money(new_cash),
            money(new_money),
            reason.as_str()
        );
        insert_change_in(&tx, (BOOK_CASH, &before, &after, by))?;
        tx.execute(
            "INSERT INTO book_adjustments (batch, strategy, mode, kind, cash_before, cash_after, money_before, money_after, reason, words, by, created_at) \
             VALUES (?1, ?2, ?3, 'cash', ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                batch,
                strategy,
                mode.as_str(),
                cash,
                new_cash,
                money_was,
                new_money,
                reason.as_str(),
                after,
                by,
                now()
            ],
        )?;
        let text = serde_json::json!({
            "before": {"cash": cash, "money": money_was},
            "after": {"cash": new_cash, "money": new_money},
            "reason": reason.as_str(),
            "by": by,
        });
        tx.execute(
            "INSERT INTO notes (strategy, mode, kind, ref, text, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![strategy, mode.as_str(), ADJUSTMENT_NOTE, batch.to_string(), text.to_string(), now()],
        )?;
        tx.commit()?;
        Ok((batch, after))
    }

    pub fn undoable(&self, strategy: &str, mode: Mode) -> Result<Option<(i64, Vec<String>)>> {
        let c = self.conn();
        let batch: Option<(i64, String)> = c
            .query_row(
                "SELECT batch, created_at FROM book_adjustments WHERE strategy = ?1 AND mode = ?2 AND undone_at IS NULL ORDER BY id DESC LIMIT 1",
                params![strategy, mode.as_str()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((batch, at)) = batch else {
            return Ok(None);
        };
        let books: Vec<String> = {
            let mut st = c.prepare(
                "SELECT DISTINCT strategy FROM book_adjustments WHERE batch = ?1 ORDER BY strategy",
            )?;
            st.query_map([batch], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?
        };
        for b in &books {
            let later: i64 = c.query_row(
                "SELECT COUNT(*) FROM orders WHERE strategy = ?1 AND mode = ?2 AND created_at > ?3",
                params![b, mode.as_str(), at],
                |r| r.get(0),
            )?;
            let newer: i64 = c.query_row(
                "SELECT COUNT(*) FROM book_adjustments WHERE strategy = ?1 AND mode = ?2 AND batch > ?3 AND undone_at IS NULL",
                params![b, mode.as_str(), batch],
                |r| r.get(0),
            )?;
            if later > 0 || newer > 0 {
                return Ok(None);
            }
        }
        let words: Vec<String> = {
            let mut st =
                c.prepare("SELECT words FROM book_adjustments WHERE batch = ?1 ORDER BY id")?;
            st.query_map([batch], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?
        };
        Ok(Some((batch, words)))
    }

    pub fn undo_adjustment(
        &self,
        strategy: &str,
        mode: Mode,
        batch: i64,
        by: &str,
    ) -> Result<Vec<String>> {
        let mut c = self.conn();
        let tx = write_tx(&mut c)?;
        #[allow(clippy::type_complexity)]
        let rows: Vec<(
            i64,
            String,
            String,
            Option<String>,
            Option<f64>,
            Option<f64>,
            Option<f64>,
            Option<f64>,
            f64,
            f64,
            f64,
            f64,
            String,
            String,
        )> = {
            let mut st = tx.prepare(
                "SELECT id, strategy, kind, symbol, shares_before, shares_after, avg_before, avg_after, cash_before, cash_after, \
                 money_before, money_after, created_at, COALESCE(undone_at, '') FROM book_adjustments WHERE batch = ?1 AND mode = ?2 ORDER BY id",
            )?;
            st.query_map(params![batch, mode.as_str()], |r| {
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
                    r.get(10)?,
                    r.get(11)?,
                    r.get(12)?,
                    r.get(13)?,
                ))
            })?
            .collect::<rusqlite::Result<_>>()?
        };
        if rows.is_empty() || !rows.iter().any(|r| r.1 == strategy) {
            bail!("no adjustment {batch} of {strategy} in {mode}; nothing changed");
        }
        if rows.iter().any(|r| !r.13.is_empty()) {
            bail!("that adjustment was already taken back; nothing changed");
        }
        let at = rows[0].12.clone();
        let mut lines = vec![];
        for r in &rows {
            let (id, s, kind, sym) = (r.0, &r.1, &r.2, &r.3);
            let later: i64 = tx.query_row(
                "SELECT COUNT(*) FROM orders WHERE strategy = ?1 AND mode = ?2 AND created_at > ?3",
                params![s, mode.as_str(), at],
                |x| x.get(0),
            )?;
            if later > 0 {
                bail!(
                    "{s} has made an order since that adjustment: it can no longer be taken back; nothing changed"
                );
            }
            let newer: i64 = tx.query_row(
                "SELECT COUNT(*) FROM book_adjustments WHERE strategy = ?1 AND mode = ?2 AND batch > ?3 AND undone_at IS NULL",
                params![s, mode.as_str(), batch],
                |x| x.get(0),
            )?;
            if newer > 0 {
                bail!("{s} has a later adjustment: take that back first; nothing changed");
            }
            let (cash, money_now) = book_cash_money(&tx, s, mode)?;
            if (cash - r.9).abs() > 1e-6 || (money_now - r.11).abs() > 1e-6 {
                bail!("{s}'s cash or money changed since that adjustment; nothing changed");
            }
            if kind == "position" {
                let sym = sym.as_deref().unwrap_or_default();
                let (sh, _) = position_in(&tx, s, mode, sym)?;
                if (sh - r.5.unwrap_or_default()).abs() > 1e-9 {
                    bail!("{s}'s {sym} changed since that adjustment; nothing changed");
                }
                set_position(
                    &tx,
                    s,
                    mode,
                    sym,
                    r.4.unwrap_or_default(),
                    r.6.unwrap_or_default(),
                )?;
            }
            tx.execute(
                "UPDATE books SET cash = ?3, money = ?4 WHERE strategy = ?1 AND mode = ?2",
                params![s, mode.as_str(), r.8, r.10],
            )?;
            tx.execute(
                "UPDATE book_adjustments SET undone_at = ?2, undone_by = ?3 WHERE id = ?1",
                params![id, now(), by],
            )?;
            let held = match (kind.as_str(), sym) {
                ("position", Some(sym)) => format!(
                    "{} {sym} at ${:.2} average, ",
                    r.4.unwrap_or_default(),
                    r.6.unwrap_or_default()
                ),
                _ => String::new(),
            };
            let line = format!(
                "{s} {mode}: adjustment {batch} taken back: {held}cash {}, money {}",
                money(r.8),
                money(r.10)
            );
            insert_change_in(
                &tx,
                (
                    ADJUSTMENT_UNDONE,
                    &format!("{s} {mode}: cash {}, money {}", money(r.9), money(r.11)),
                    &line,
                    by,
                ),
            )?;
            tx.execute(
                "INSERT INTO notes (strategy, mode, kind, ref, text, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![s, mode.as_str(), ADJUSTMENT_UNDONE, batch.to_string(), line, now()],
            )?;
            lines.push(line);
        }
        tx.commit()?;
        Ok(lines)
    }

    pub fn adjustments(&self, mode: Mode) -> Result<Vec<Row>> {
        self.query_json(
            "SELECT id, batch, strategy, kind, symbol, shares_before, shares_after, avg_before, avg_after, price, cash_before, cash_after, \
             money_before, money_after, reason, words, by, created_at, undone_at, undone_by FROM book_adjustments WHERE mode = ?1 ORDER BY id DESC",
            &[&mode.as_str()],
        )
    }

    pub fn cash_put_in(&self, strategy: &str, mode: Mode) -> Result<f64> {
        Ok(self.conn().query_row(
            "SELECT COALESCE(SUM(money_after - money_before), 0) FROM book_adjustments \
             WHERE strategy = ?1 AND mode = ?2 AND kind = 'cash' AND undone_at IS NULL",
            params![strategy, mode.as_str()],
            |r| r.get(0),
        )?)
    }

    pub fn last_set_by_hand(
        &self,
        strategy: &str,
        mode: Mode,
        symbol: &str,
    ) -> Result<Option<(String, f64)>> {
        let c = self.conn();
        let adj: Option<(String, f64)> = c
            .query_row(
                "SELECT created_at, shares_after FROM book_adjustments WHERE strategy = ?1 AND mode = ?2 AND symbol = ?3 \
                 AND kind = 'position' AND undone_at IS NULL ORDER BY id DESC LIMIT 1",
                params![strategy, mode.as_str(), symbol],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let reset: Option<(String, String)> = c
            .query_row(
                "SELECT created_at, text FROM notes WHERE strategy = ?1 AND mode = ?2 AND kind = ?3 ORDER BY id DESC LIMIT 1",
                params![strategy, mode.as_str(), super::BOOKS_RESET],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let reset = reset.filter(|(_, t)| {
            serde_json::from_str::<serde_json::Value>(t).is_ok_and(|v| {
                v["before"]["held"]
                    .as_array()
                    .is_some_and(|h| h.iter().any(|p| p["symbol"] == symbol))
            })
        });
        Ok(match (adj, reset) {
            (Some(a), Some(r)) if r.0 > a.0 => Some((r.0, 0.0)),
            (Some(a), _) => Some(a),
            (None, Some(r)) => Some((r.0, 0.0)),
            (None, None) => None,
        })
    }

    pub fn insert_reconcile_order(&self, o: &NewReconcileOrder) -> Result<Insert> {
        let t = now();
        let c = self.conn();
        let res = c.execute(
            "INSERT INTO reconcile_orders (mode, version, order_ref, session_day, symbol, side, shares, order_type, limit_price, est_price, \
             books_shares, broker_shares, status, by, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'LMT', ?8, ?9, ?10, ?11, 'sending', ?12, ?13, ?13)",
            params![
                o.mode.as_str(),
                o.version,
                o.order_ref,
                o.session_day,
                o.symbol,
                o.side.as_str(),
                o.shares,
                o.limit_price,
                o.est_price,
                o.books_shares,
                o.broker_shares,
                o.by,
                t
            ],
        );
        match res {
            Ok(_) => Ok(Insert::Inserted(c.last_insert_rowid())),
            Err(rusqlite::Error::SqliteFailure(e, _))
                if e.code == rusqlite::ErrorCode::ConstraintViolation =>
            {
                Ok(Insert::Duplicate)
            }
            Err(e) => Err(e.into()),
        }
    }

    pub fn update_reconcile_order(
        &self,
        mode: Mode,
        order_ref: &str,
        status: &str,
        broker_order_id: Option<i64>,
        detail: &str,
    ) -> Result<()> {
        let n = self.conn().execute(
            "UPDATE reconcile_orders SET status = ?3, broker_order_id = COALESCE(?4, broker_order_id), detail = ?5, updated_at = ?6 \
             WHERE mode = ?1 AND order_ref = ?2",
            params![mode.as_str(), order_ref, status, broker_order_id, detail, now()],
        )?;
        if n != 1 {
            bail!("no reconcile order {order_ref} in {mode}");
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record_reconcile_fill(
        &self,
        mode: Mode,
        order_ref: &str,
        exec_id: &str,
        symbol: &str,
        side: Side,
        shares: f64,
        price: f64,
        commission: Option<f64>,
        filled_at: &str,
    ) -> Result<bool> {
        let c = self.conn();
        let n = c.execute(
            "INSERT OR IGNORE INTO reconcile_fills (mode, order_ref, exec_id, symbol, side, shares, price, commission, commission_known, filled_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![mode.as_str(), order_ref, exec_id, symbol, side.as_str(), shares, price, commission.unwrap_or(0.0), i64::from(commission.is_some()), filled_at],
        )?;
        if n == 0
            && let Some(cm) = commission
        {
            c.execute(
                "UPDATE reconcile_fills SET commission = ?3, commission_known = 1 WHERE mode = ?1 AND exec_id = ?2",
                params![mode.as_str(), exec_id, cm],
            )?;
        }
        Ok(n == 1)
    }

    pub fn reconcile_orders(&self, mode: Mode, statuses: &[&str]) -> Result<Vec<ReconcileOrder>> {
        let c = self.conn();
        let mut st = c.prepare(
            "SELECT o.order_ref, o.session_day, o.symbol, o.side, o.shares, o.limit_price, o.broker_order_id, o.status, o.detail, o.created_at, \
             (SELECT COALESCE(SUM(f.shares), 0) FROM reconcile_fills f WHERE f.mode = o.mode AND f.order_ref = o.order_ref), \
             (SELECT COALESCE(SUM(f.commission), 0) FROM reconcile_fills f WHERE f.mode = o.mode AND f.order_ref = o.order_ref AND f.commission_known = 1), \
             (SELECT COUNT(*) FROM reconcile_fills f WHERE f.mode = o.mode AND f.order_ref = o.order_ref AND f.commission_known = 0) \
             FROM reconcile_orders o WHERE o.mode = ?1 ORDER BY o.id",
        )?;
        let rows = st.query_map([mode.as_str()], |r| {
            let side: String = r.get(3)?;
            Ok(ReconcileOrder {
                order_ref: r.get(0)?,
                session_day: r.get(1)?,
                symbol: r.get(2)?,
                side: if side == "BUY" { Side::Buy } else { Side::Sell },
                shares: r.get(4)?,
                limit_price: r.get(5)?,
                broker_order_id: r.get(6)?,
                status: r.get(7)?,
                detail: r.get(8)?,
                created_at: r.get(9)?,
                filled: r.get(10)?,
                commission: r.get(11)?,
                commission_unknown: r.get(12)?,
            })
        })?;
        let all: Vec<ReconcileOrder> = rows.collect::<rusqlite::Result<_>>()?;
        Ok(all
            .into_iter()
            .filter(|o| statuses.is_empty() || statuses.contains(&o.status.as_str()))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> Store {
        let s = Store::open_in_memory().unwrap();
        let mut m = std::collections::BTreeMap::new();
        m.insert("bot1".to_string(), 5000.0);
        m.insert("bot1_ai".to_string(), 5000.0);
        m.insert("me".to_string(), 5000.0);
        s.seed_books(Mode::Paper, &m).unwrap();
        for b in ["bot1", "bot1_ai"] {
            let c = s.conn();
            c.execute(
                "INSERT INTO positions (strategy, mode, symbol, shares, avg_price, updated_at) VALUES (?1, 'paper', 'GLDM', 69, 71.5, 't')",
                [b],
            )
            .unwrap();
            c.execute(
                "UPDATE books SET cash = 65.5 WHERE strategy = ?1 AND mode = 'paper'",
                [b],
            )
            .unwrap();
        }
        s
    }

    fn t(s: &str, before: f64, after: f64) -> BookTarget {
        BookTarget {
            strategy: s.into(),
            before,
            after,
        }
    }

    #[test]
    fn books_follow_the_broker_at_cost_and_undo_puts_them_back() {
        let s = store();
        let orders = s.count("orders").unwrap();
        let fills = s.count("fills").unwrap();
        let (batch, lines) = s
            .books_follow_broker(
                Mode::Paper,
                "GLDM",
                &[t("bot1", 69.0, 50.0), t("bot1_ai", 69.0, 50.0)],
                None,
                CashRule::ByValue,
                "test",
                "Jeszie (screen)",
            )
            .unwrap();
        assert_eq!(lines.len(), 2);
        assert_eq!(s.position("bot1", Mode::Paper, "GLDM").unwrap(), 50.0);
        let p = &s.positions("bot1", Mode::Paper).unwrap()[0];
        assert!((p.avg_price - 71.5).abs() < 1e-9);
        let b = s.book("bot1", Mode::Paper).unwrap().unwrap();
        assert!((b.cash - (65.5 + 19.0 * 71.5)).abs() < 1e-6);
        assert_eq!(b.money, 5000.0, "the money put in does not move");
        assert_eq!(s.count("orders").unwrap(), orders);
        assert_eq!(s.count("fills").unwrap(), fills);
        assert_eq!(
            s.notes(ADJUSTMENT_NOTE, Some(&batch.to_string()))
                .unwrap()
                .len(),
            2
        );
        assert_eq!(s.undoable("bot1", Mode::Paper).unwrap().unwrap().0, batch);
        s.undo_adjustment("bot1", Mode::Paper, batch, "Jeszie (screen)")
            .unwrap();
        for x in ["bot1", "bot1_ai"] {
            assert_eq!(s.position(x, Mode::Paper, "GLDM").unwrap(), 69.0);
            assert!((s.book(x, Mode::Paper).unwrap().unwrap().cash - 65.5).abs() < 1e-9);
        }
        assert!(s.undoable("bot1", Mode::Paper).unwrap().is_none());
        assert!(s.undo_adjustment("bot1", Mode::Paper, batch, "x").is_err());
    }

    #[test]
    fn added_shares_take_the_price_and_a_changed_book_writes_nothing() {
        let s = store();
        let err = s
            .books_follow_broker(
                Mode::Paper,
                "GLDM",
                &[t("bot1", 69.0, 70.0)],
                None,
                CashRule::Unchanged,
                "x",
                "y",
            )
            .unwrap_err();
        assert!(format!("{err:#}").contains("price"), "{err:#}");
        s.books_follow_broker(
            Mode::Paper,
            "GLDM",
            &[t("bot1", 69.0, 70.0)],
            Some(80.0),
            CashRule::Unchanged,
            "x",
            "y",
        )
        .unwrap();
        let p = &s.positions("bot1", Mode::Paper).unwrap()[0];
        assert!((p.avg_price - (69.0 * 71.5 + 80.0) / 70.0).abs() < 1e-9);
        assert!((s.book("bot1", Mode::Paper).unwrap().unwrap().cash - 65.5).abs() < 1e-9);
        let n = s.count("book_adjustments").unwrap();
        assert!(
            s.books_follow_broker(
                Mode::Paper,
                "GLDM",
                &[t("bot1", 69.0, 0.0)],
                None,
                CashRule::Unchanged,
                "x",
                "y"
            )
            .is_err()
        );
        assert_eq!(s.count("book_adjustments").unwrap(), n);
        assert!(
            s.books_follow_broker(
                Mode::Paper,
                "GLDM",
                &[t("bot1", 70.0, 1.0)],
                None,
                CashRule::ToMoney,
                "x",
                "y"
            )
            .is_err()
        );
        s.books_follow_broker(
            Mode::Paper,
            "GLDM",
            &[t("bot1", 70.0, 0.0)],
            None,
            CashRule::ToMoney,
            "x",
            "y",
        )
        .unwrap();
        let b = s.book("bot1", Mode::Paper).unwrap().unwrap();
        assert_eq!((b.cash, b.money), (5000.0, 5000.0));
    }

    #[test]
    fn a_locked_store_is_said_and_nothing_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("station.db");
        let a = Store::open(&path).unwrap();
        let mut m = std::collections::BTreeMap::new();
        m.insert("me".to_string(), 5000.0);
        a.seed_books(Mode::Paper, &m).unwrap();
        let b = Store::open(&path).unwrap();
        let mut held = a.conn();
        let tx = held
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .unwrap();
        let err = b
            .adjust_cash(
                "me",
                Mode::Paper,
                CashHow::Add,
                1.0,
                CashReason::Deposit,
                "y",
            )
            .unwrap_err();
        assert!(format!("{err:#}").contains("the store was busy"), "{err:#}");
        let err = b
            .reset_paper_books("2026-12-01", &[], "why", "by")
            .unwrap_err();
        assert!(format!("{err:#}").contains("the store was busy"), "{err:#}");
        drop(tx);
        drop(held);
        assert_eq!(b.book("me", Mode::Paper).unwrap().unwrap().cash, 5000.0);
    }

    #[test]
    fn set_cash_moves_money_with_it_and_refuses_below_zero_or_working_buys() {
        let s = store();
        let (_, w) = s
            .adjust_cash(
                "me",
                Mode::Paper,
                CashHow::Add,
                1000.0,
                CashReason::Deposit,
                "y",
            )
            .unwrap();
        assert!(w.contains("not a trade"), "{w}");
        let b = s.book("me", Mode::Paper).unwrap().unwrap();
        assert_eq!((b.cash, b.money), (6000.0, 6000.0));
        assert_eq!(s.cash_put_in("me", Mode::Paper).unwrap(), 1000.0);
        assert!(
            s.adjust_cash(
                "me",
                Mode::Paper,
                CashHow::Take,
                6000.01,
                CashReason::Withdrawal,
                "y"
            )
            .is_err()
        );
        s.conn()
            .execute(
                "INSERT INTO orders (strategy, mode, version, order_ref, session_day, symbol, side, shares, order_type, est_price, status, created_at, updated_at) \
                 VALUES ('me', 'paper', 'v', 'r1', '2026-12-01', 'SPY', 'BUY', 10, 'LMT', 100, 'working', 't', 't')",
                [],
            )
            .unwrap();
        let err = s
            .adjust_cash(
                "me",
                Mode::Paper,
                CashHow::Set,
                500.0,
                CashReason::Correction,
                "y",
            )
            .unwrap_err();
        assert!(format!("{err:#}").contains("working buys"), "{err:#}");
        assert!(
            s.adjust_cash(
                "bot1",
                Mode::Paper,
                CashHow::Set,
                5000.0,
                CashReason::Reset,
                "y"
            )
            .is_err()
        );
        s.books_follow_broker(
            Mode::Paper,
            "GLDM",
            &[t("bot1", 69.0, 0.0)],
            None,
            CashRule::Unchanged,
            "x",
            "y",
        )
        .unwrap();
        s.adjust_cash(
            "bot1",
            Mode::Paper,
            CashHow::Set,
            4000.0,
            CashReason::Reset,
            "y",
        )
        .unwrap();
        let b = s.book("bot1", Mode::Paper).unwrap().unwrap();
        assert_eq!((b.cash, b.money), (4000.0, 4000.0));
    }

    fn reconcile_order(s: &Store, r: &str) {
        s.insert_reconcile_order(&NewReconcileOrder {
            mode: Mode::Paper,
            version: "v".into(),
            order_ref: r.into(),
            session_day: "2026-12-01".into(),
            symbol: "GLDM".into(),
            side: Side::Buy,
            shares: 38.0,
            limit_price: 70.7,
            est_price: 70.0,
            books_shares: 138.0,
            broker_shares: 100.0,
            by: "J".into(),
        })
        .unwrap();
    }

    fn money_of(s: &Store) -> Vec<(f64, f64)> {
        let mut v = vec![];
        for b in ["bot1", "bot1_ai", "me"] {
            let k = s.book(b, Mode::Paper).unwrap().unwrap();
            v.push((k.cash, s.position(b, Mode::Paper, "GLDM").unwrap()));
        }
        v
    }

    #[test]
    fn a_reconcile_fills_commission_not_known_yet_is_told_from_none() {
        let s = store();
        let books = money_of(&s);
        reconcile_order(&s, "r1");
        let fill = |x: &str, c: Option<f64>| {
            s.record_reconcile_fill(
                Mode::Paper,
                "r1",
                x,
                "GLDM",
                Side::Buy,
                19.0,
                70.1,
                c,
                "2026-12-01T15:00:00Z",
            )
            .unwrap()
        };
        let one = |s: &Store| s.reconcile_orders(Mode::Paper, &[]).unwrap()[0].clone();
        assert!(fill("x1", None));
        let o = one(&s);
        assert_eq!(
            (o.filled, o.commission, o.commission_unknown),
            (19.0, 0.0, 1)
        );
        assert!(fill("x2", Some(0.0)));
        assert_eq!(one(&s).commission_unknown, 1);
        assert!(!fill("x1", Some(0.0)));
        let o = one(&s);
        assert_eq!(
            (o.filled, o.commission, o.commission_unknown),
            (38.0, 0.0, 0)
        );
        assert!(!fill("x2", Some(1.25)));
        let o = one(&s);
        assert_eq!(
            (o.filled, o.commission, o.commission_unknown),
            (38.0, 1.25, 0)
        );
        assert!(!fill("x2", None));
        assert_eq!(one(&s).commission, 1.25);
        assert_eq!(money_of(&s), books, "no book moves");
    }

    #[test]
    fn migration_26_marks_the_fills_written_before_it() {
        let s = store();
        reconcile_order(&s, "r1");
        s.conn()
            .execute_batch(
                "DELETE FROM schema_migrations WHERE version >= 26 AND version <> 37; DROP TABLE signin_keys; ALTER TABLE reconcile_fills DROP COLUMN commission_known; \
                 INSERT INTO reconcile_fills (mode, order_ref, exec_id, symbol, side, shares, price, commission, filled_at) VALUES \
                 ('paper', 'r1', 'x1', 'GLDM', 'BUY', 19, 70.1, 1.0, 't'), ('paper', 'r1', 'x2', 'GLDM', 'BUY', 19, 70.1, 0, 't');",
            )
            .unwrap();
        s.migrate().unwrap();
        let o = s.reconcile_orders(Mode::Paper, &[]).unwrap()[0].clone();
        assert_eq!(
            (o.filled, o.commission, o.commission_unknown),
            (38.0, 1.0, 1)
        );
    }
}
