//! What the order stores of the two ticket brokers do alike: a row's life from its Preview's hold
//! to its answer, the trading switch and the live limit. No table and no broker is named here:
//! each comes from the broker's own file, which alone holds the doors to this.

use std::path::Path;

use anyhow::Result;
use rusqlite::types::{FromSql, Value};
use rusqlite::{Connection, OptionalExtension, Params, ToSql, Transaction, params};

use crate::asset::OrderAsset;
use crate::crypto::{CryptoGate, CryptoTicket, SwitchRow, asset_of, passes};
use crate::{TicketGuardFill, insert_change_in, ticket_guard_fill};

/// Whether a live limit, when it was set and its signature are genuine.
pub type CapCheck<'a> = &'a dyn Fn(i64, &str, &str) -> bool;

/// That check, and whether the order fits the limit read.
pub type CapFits<'a> = Option<(CapCheck<'a>, &'a dyn Fn(i64) -> bool)>;

/// The most buys a day an opening is taken under, and the day's start: counted in the take's
/// own transaction.
pub type DayTrades<'a> = Option<(i64, &'a str)>;

/// One book of one broker's orders: its tables, and how its rows are read.
pub struct TicketTables<R> {
    pub orders: &'static str,
    pub trading: &'static str,
    pub live: bool,
    /// The broker as the change log calls it, and what that calls its live limit.
    pub broker: &'static str,
    pub cap_log: &'static str,
    pub cap_default: i64,
    pub coins: CryptoTicket,
    pub cols: &'static str,
    pub row: fn(&rusqlite::Row<'_>) -> rusqlite::Result<R>,
    /// A row's status, and when its Preview expires.
    pub life: fn(&R) -> (&str, &str),
}

/// What a Send's take of a held Preview came to.
#[derive(Debug, Clone, PartialEq)]
pub enum Taken<R> {
    Sending(Box<R>),
    Off,
    Unknown,
    Expired,
    Spent(String),
    NotArmed,
    OverLimit(i64),
    /// The day's buys taken already, and the most a day.
    OverTrades(i64, i64),
}

fn begin(c: &mut Connection) -> rusqlite::Result<Transaction<'_>> {
    c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
}

/// Reading the rows.
impl<R> TicketTables<R> {
    fn rows(&self, c: &Connection, rest: &str, args: impl Params) -> Result<Vec<R>> {
        let (cols, t) = (self.cols, self.orders);
        let mut st = c.prepare(&format!("SELECT {cols} FROM {t} WHERE {rest}"))?;
        let rows = st.query_map(args, self.row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The one row whose `col` is `value`.
    pub fn ticket_row(&self, c: &Connection, col: &str, value: impl ToSql) -> Result<Option<R>> {
        let (cols, t) = (self.cols, self.orders);
        let sql = format!("SELECT {cols} FROM {t} WHERE {col} = ?1");
        Ok(c.query_row(&sql, [value], self.row).optional()?)
    }

    pub fn ticket_rows_with(&self, c: &Connection, status: &str) -> Result<Vec<R>> {
        self.rows(c, "status = ?1 ORDER BY id", [status])
    }

    pub fn ticket_rows_held(&self, c: &Connection, now: &str) -> Result<Vec<R>> {
        let rest = "status = 'previewed' AND expires_at > ?1 ORDER BY id";
        self.rows(c, rest, [now])
    }

    pub fn ticket_rows_recent(&self, c: &Connection, limit: i64) -> Result<Vec<R>> {
        let rest = "status NOT IN ('previewed', 'ended') ORDER BY id DESC LIMIT ?1";
        self.rows(c, rest, [limit])
    }

    /// In one read, newest first: the newest `limit` rows past Preview, every sending or unclear
    /// row, and every sent row whose state is not one of `ended`.
    pub fn ticket_rows_shown(&self, c: &Connection, limit: i64, ended: &[&str]) -> Result<Vec<R>> {
        let marks = vec!["?"; ended.len()].join(", ");
        let rest = format!(
            "id IN (SELECT id FROM {} WHERE status NOT IN ('previewed', 'ended') ORDER BY id DESC LIMIT ?) \
             OR status IN ('sending', 'unclear') \
             OR (status = 'sent' AND (state IS NULL OR state NOT IN ({marks}))) ORDER BY id DESC",
            self.orders
        );
        let mut args: Vec<Value> = vec![limit.into()];
        args.extend(ended.iter().map(|s| Value::from(s.to_string())));
        self.rows(c, &rest, rusqlite::params_from_iter(args))
    }

    /// Each of `books`' share orders of a symbol read in a span, with whether the book is LIVE.
    pub fn ticket_rows_between(
        books: &[Self],
        c: &Connection,
        symbol: &str,
        from: &str,
        to: &str,
    ) -> Result<Vec<(bool, R)>> {
        let rest = "asset='stock' AND UPPER(symbol)=UPPER(?1)
 AND COALESCE(read_at,answered_at,created_at) BETWEEN ?2 AND ?3
 AND (status NOT IN ('previewed','ended','refused','not_sent') OR CAST(filled_qty AS REAL)>0) ORDER BY id";
        let mut out = vec![];
        for b in books {
            let rows = b.rows(c, rest, [symbol, from, to])?;
            out.extend(rows.into_iter().map(|r| (b.live, r)));
        }
        Ok(out)
    }

    /// What the day's risk is counted from: every row, or those of one account.
    pub fn ticket_fills(
        &self,
        c: &Connection,
        account: Option<&str>,
    ) -> Result<Vec<TicketGuardFill>> {
        let of = account.map_or("", |_| "WHERE account_id = ?1 ");
        let mut st = c.prepare(&format!(
            "SELECT symbol, side, status, filled_qty, filled_avg_price, \
             COALESCE(sending_at, created_at), COALESCE(read_at, answered_at, created_at) \
             FROM {} {of}ORDER BY id",
            self.orders
        ))?;
        let rows = st.query_map(rusqlite::params_from_iter(account), ticket_guard_fill)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// A line for each order made outside the regular session that may still be at the broker,
    /// `who` first: made since `since`, or before it, as `cmp` says. `done` are the states, as
    /// SQL, of one that is over.
    pub fn ticket_outside(
        &self,
        path: &Path,
        since: &str,
        cmp: &str,
        who: &str,
        done: &str,
    ) -> Result<Vec<String>> {
        let t = self.orders;
        let sql = format!(
            "SELECT '{who} ' || client_order_id || ' ' || session || ' ' || status || COALESCE(' ' || state, '') \
             FROM {t} WHERE session != 'regular' AND (status IN ('sending', 'unclear') OR (status = 'sent' \
             AND COALESCE(state, '') NOT IN ({done}))) AND created_at {cmp} ?1 ORDER BY id"
        );
        crate::session_lines_since(path, t, &sql, Some(since))
    }

    /// What a Preview's row keeps in `col`; None when it keeps nothing or there is no such row.
    pub fn ticket_kept<T: FromSql>(
        &self,
        c: &Connection,
        col: &str,
        preview_ref: &str,
    ) -> Result<Option<T>> {
        let sql = format!("SELECT {col} FROM {} WHERE preview_ref = ?1", self.orders);
        Ok(
            c.query_row(&sql, [preview_ref], |r| r.get::<_, Option<T>>(0))
                .optional()?
                .flatten(),
        )
    }

    /// A Preview's status and the words kept with it; None for no such ref.
    pub fn ticket_status(
        &self,
        c: &Connection,
        preview_ref: &str,
    ) -> Result<Option<(String, Option<String>)>> {
        let sql = format!(
            "SELECT status, answer FROM {} WHERE preview_ref = ?1",
            self.orders
        );
        Ok(
            c.query_row(&sql, [preview_ref], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?,
        )
    }
}

/// The hold, the confirm and the take.
impl<R> TicketTables<R> {
    /// Holds a Preview as `write` puts it, with the switches read in the same transaction: None,
    /// and nothing held, when `on_ok` reads trading off, or `crypto` a coin's switch.
    pub fn ticket_hold(
        &self,
        c: &mut Connection,
        (asset, sells): (OrderAsset, bool),
        on_ok: impl FnOnce(SwitchRow) -> bool,
        crypto: Option<CryptoGate>,
        write: impl FnOnce(&Transaction<'_>) -> Result<i64>,
    ) -> Result<Option<i64>> {
        let tx = begin(c)?;
        if !on_ok(self.ticket_switch(&tx)?)
            || !passes(&tx, self.coins, self.live, asset, sells, crypto)?
        {
            return Ok(None);
        }
        let id = write(&tx)?;
        tx.commit()?;
        Ok(Some(id))
    }

    /// Whether both switches let the row of `preview_ref` go on.
    fn switches_on(
        &self,
        tx: &Transaction<'_>,
        preview_ref: &str,
        on_ok: impl FnOnce(SwitchRow) -> bool,
        crypto: Option<CryptoGate>,
    ) -> Result<bool> {
        if !on_ok(self.ticket_switch(tx)?) {
            return Ok(false);
        }
        let (asset, sells) = asset_of(tx, self.orders, preview_ref)?;
        passes(tx, self.coins, self.live, asset, sells, crypto)
    }

    /// The confirm of a LIVE Preview, good until `until`. A paper one takes none.
    pub fn ticket_arm(
        &self,
        c: &Connection,
        preview_ref: &str,
        now: &str,
        until: &str,
    ) -> Result<bool> {
        if !self.live {
            return Ok(false);
        }
        let n = c.execute(
            &format!(
                "UPDATE {} SET armed_until = ?3 \
                 WHERE preview_ref = ?1 AND status = 'previewed' AND expires_at > ?2",
                self.orders
            ),
            params![preview_ref, now, until],
        )?;
        Ok(n == 1)
    }

    /// As ticket_arm, with the switches read in the same transaction: None, and nothing armed,
    /// when one is off.
    pub fn ticket_arm_gated(
        &self,
        c: &mut Connection,
        preview_ref: &str,
        now: &str,
        until: &str,
        on_ok: impl FnOnce(SwitchRow) -> bool,
        crypto: Option<CryptoGate>,
    ) -> Result<Option<bool>> {
        let tx = begin(c)?;
        if !self.switches_on(&tx, preview_ref, on_ok, crypto)? {
            return Ok(None);
        }
        let armed = self.ticket_arm(&tx, preview_ref, now, until)?;
        if self.live {
            tx.commit()?;
        }
        Ok(Some(armed))
    }

    /// A Send's take: the row of a held Preview, moved to sending.
    #[allow(clippy::too_many_arguments)]
    pub fn ticket_take(
        &self,
        c: &mut Connection,
        preview_ref: &str,
        now: &str,
        on_ok: impl FnOnce(SwitchRow) -> bool,
        crypto: Option<CryptoGate>,
        limit: CapFits,
        trades: DayTrades,
    ) -> Result<Taken<R>> {
        let tx = begin(c)?;
        let taken = self.ticket_take_in(&tx, preview_ref, now, on_ok, crypto, limit, trades)?;
        tx.commit()?;
        Ok(taken)
    }

    /// The same inside the caller's transaction, which the caller commits: anything that must
    /// start or fall with the order is written beside it.
    #[allow(clippy::too_many_arguments)]
    pub fn ticket_take_in(
        &self,
        tx: &Transaction<'_>,
        preview_ref: &str,
        now: &str,
        on_ok: impl FnOnce(SwitchRow) -> bool,
        crypto: Option<CryptoGate>,
        limit: CapFits,
        trades: DayTrades,
    ) -> Result<Taken<R>> {
        if !self.switches_on(tx, preview_ref, on_ok, crypto)? {
            return Ok(Taken::Off);
        }
        if let Some((genuine, fits)) = limit.filter(|_| self.live) {
            let cap = self.ticket_cap(tx, genuine)?;
            if !fits(cap) {
                return Ok(Taken::OverLimit(cap));
            }
        }
        // Counted as the ticket guard counts sent buys, so two openings at once never both
        // take the day's last one.
        if let Some((most, since)) = trades {
            let n: i64 = tx.query_row(
                &format!(
                    "SELECT COUNT(*) FROM {} WHERE side = 'buy' \
                     AND status IN ('sending', 'sent', 'unclear') \
                     AND COALESCE(sending_at, created_at) >= ?1 AND preview_ref <> ?2",
                    self.orders
                ),
                params![since, preview_ref],
                |r| r.get(0),
            )?;
            if n >= most {
                return Ok(Taken::OverTrades(n, most));
            }
        }
        let armed = if self.live {
            " AND armed_until IS NOT NULL AND armed_until > ?2"
        } else {
            ""
        };
        let moved = tx.execute(
            &format!(
                "UPDATE {} SET status = 'sending', sending_at = ?2 \
                 WHERE preview_ref = ?1 AND status = 'previewed' AND expires_at > ?2{armed}",
                self.orders
            ),
            params![preview_ref, now],
        )?;
        let Some(r) = self.ticket_row(tx, "preview_ref", preview_ref)? else {
            return Ok(Taken::Unknown);
        };
        if moved == 1 {
            return Ok(Taken::Sending(Box::new(r)));
        }
        Ok(match (self.life)(&r) {
            ("previewed", expires_at) if expires_at <= now || !self.live => Taken::Expired,
            ("previewed", _) => Taken::NotArmed,
            (status, _) => Taken::Spent(status.into()),
        })
    }

    /// A row just written, moved to sending with no Preview to be taken from: a stop's sale.
    pub fn ticket_sending(&self, tx: &Transaction<'_>, id: i64, now: &str) -> Result<R> {
        let (cols, t) = (self.cols, self.orders);
        tx.execute(
            &format!("UPDATE {t} SET status = 'sending', sending_at = ?2 WHERE id = ?1"),
            params![id, now],
        )?;
        let sql = format!("SELECT {cols} FROM {t} WHERE id = ?1");
        Ok(tx.query_row(&sql, [id], self.row)?)
    }
}

/// What became of a row.
impl<R> TicketTables<R> {
    /// A Preview that never went, kept as `status`: 'not_sent' when its Send was refused, 'ended'
    /// when it was ended on the screen. False when it was no longer held.
    pub fn ticket_close(
        &self,
        c: &Connection,
        preview_ref: &str,
        status: &str,
        words: &str,
        at: &str,
    ) -> Result<bool> {
        let n = c.execute(
            &format!(
                "UPDATE {} SET status = '{status}', answer = ?2, answered_at = ?3 \
                 WHERE preview_ref = ?1 AND status = 'previewed'",
                self.orders
            ),
            params![preview_ref, words, at],
        )?;
        Ok(n == 1)
    }

    pub fn ticket_cancel_asked(&self, c: &Connection, id: i64, at: &str) -> Result<()> {
        c.execute(
            &format!(
                "UPDATE {} SET cancel_asked_at = ?2 WHERE id = ?1",
                self.orders
            ),
            params![id, at],
        )?;
        Ok(())
    }

    /// At start-up, in one transaction: every row left in sending (the program stopped between the
    /// take and the answer) becomes unclear, to be read back by its client_order_id; never sent
    /// again.
    pub fn ticket_stopped(&self, c: &mut Connection, words: &str, at: &str) -> Result<Vec<R>> {
        let tx = begin(c)?;
        let rows = self.rows(&tx, "status = 'sending' ORDER BY id", [])?;
        tx.execute(
            &format!(
                "UPDATE {} SET status = 'unclear', answer = ?1, answered_at = ?2 WHERE status = 'sending'",
                self.orders
            ),
            params![words, at],
        )?;
        tx.commit()?;
        Ok(rows)
    }

    /// A SELL of shares whose answer never came, found never to have reached the broker. False
    /// when it was answered or read back meanwhile: nothing is changed.
    pub fn ticket_never_sent(
        &self,
        c: &Connection,
        id: i64,
        words: &str,
        at: &str,
    ) -> Result<bool> {
        let n = c.execute(
            &format!(
                "UPDATE {} SET status = 'not_sent', answer = ?2, answered_at = ?3 \
                 WHERE id = ?1 AND status = 'unclear' AND side = 'sell' AND asset = 'stock'",
                self.orders
            ),
            params![id, words, at],
        )?;
        Ok(n == 1)
    }
}

/// The trading switch and the live limit.
impl<R> TicketTables<R> {
    pub fn ticket_switch(&self, c: &Connection) -> Result<SwitchRow> {
        Ok(c.query_row(
            &format!(
                "SELECT is_on, set_by, set_at, sig FROM {} WHERE id = 1",
                self.trading
            ),
            [],
            |r| Ok((r.get::<_, i64>(0)? != 0, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?)
    }

    pub fn set_ticket_switch(
        &self,
        c: &mut Connection,
        on: bool,
        (by, at, sig): (&str, &str, &str),
    ) -> Result<()> {
        let t = self.trading;
        let tx = c.transaction()?;
        let sql = format!("SELECT is_on FROM {t} WHERE id = 1");
        let before: Option<i64> = tx.query_row(&sql, [], |r| r.get(0)).optional()?;
        tx.execute(
            &format!(
                "INSERT INTO {t} (id, is_on, set_by, set_at, sig) VALUES (1, ?1, ?2, ?3, ?4) \
                 ON CONFLICT (id) DO UPDATE SET is_on = ?1, set_by = ?2, set_at = ?3, sig = ?4"
            ),
            params![on as i64, by, at, sig],
        )?;
        let book = if self.live { "live" } else { "paper" };
        let words = |on: bool| {
            let on = if on { "on" } else { "off" };
            format!("{} {book} trading {on}", self.broker)
        };
        insert_change_in(&tx, (t, &words(before == Some(1)), &words(on), by))?;
        tx.commit()?;
        Ok(())
    }

    /// The live limit as kept, when `genuine` reads it so; the broker's usual one otherwise.
    pub fn ticket_cap(&self, c: &Connection, genuine: CapCheck) -> Result<i64> {
        let kept: Option<(i64, String, String)> = c
            .query_row(
                &format!(
                    "SELECT cap_dollars, cap_at, cap_sig FROM {} WHERE id = 1",
                    self.trading
                ),
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        Ok(match kept {
            Some((d, at, sig)) if d >= 1 && genuine(d, &at, &sig) => d,
            _ => self.cap_default,
        })
    }

    /// Sets the live limit: lower or the same, or higher when it is still `raise_from`. False, and
    /// nothing changed, otherwise.
    pub fn set_ticket_cap(
        &self,
        c: &mut Connection,
        dollars: i64,
        raise_from: Option<i64>,
        (by, at, sig): (&str, &str, &str),
        genuine: CapCheck,
    ) -> Result<bool> {
        if dollars < 1 {
            return Ok(false);
        }
        let tx = begin(c)?;
        let now = self.ticket_cap(&tx, genuine)?;
        let ok = match raise_from {
            Some(from) => from == now && dollars > now,
            None => dollars <= now,
        };
        if !ok {
            return Ok(false);
        }
        tx.execute(
            &format!(
                "INSERT INTO {} (id, is_on, set_by, set_at, sig, cap_dollars, cap_at, cap_sig) \
                 VALUES (1, 0, ?2, ?3, '', ?1, ?3, ?4) \
                 ON CONFLICT (id) DO UPDATE SET cap_dollars = ?1, cap_at = ?3, cap_sig = ?4",
                self.trading
            ),
            params![dollars, by, at, sig],
        )?;
        let words = |d: i64| format!("{} live per-order limit ${d}", self.broker);
        insert_change_in(&tx, (self.cap_log, &words(now), &words(dollars), by))?;
        tx.commit()?;
        Ok(true)
    }
}
