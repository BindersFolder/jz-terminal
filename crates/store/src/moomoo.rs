//! The Moomoo LIVE ticket's own tables: its orders, the MOOMOO LIVE TRADING switch with the
//! LIVE BUY limit, and the salt its account picks are made with.

use std::collections::BTreeMap;

use anyhow::Result;
use rusqlite::{OptionalExtension, params};

use super::{Store, TicketGuardActivity, insert_change_in, risk_activity, ticket_guard_fill};

/// Whether a limit's value, time and signature are the program's own.
pub type CapCheck<'a> = &'a dyn Fn(i64, &str, &str) -> bool;

/// The switch's row as kept: on, by, at and its signature; none when there is no row.
pub type TradingRow = Option<(bool, String, String, String)>;

/// One LIVE order row. `account_id` is the full Moomoo id, kept for Moomoo's own paths only: it
/// is never serialized and never in Debug.
#[derive(Clone, PartialEq, serde::Serialize)]
pub struct MoomooOrderRow {
    pub id: i64,
    pub preview_ref: String,
    pub client_ref: String,
    #[serde(skip)]
    pub account_id: String,
    pub account_pick: String,
    pub account_short: String,
    pub acc_type: String,
    pub symbol: String,
    pub side: String,
    pub order_type: String,
    pub qty: String,
    pub limit_price: Option<String>,
    pub ref_price: Option<String>,
    pub status: String,
    pub moomoo_id: Option<String>,
    pub state: Option<String>,
    pub filled_qty: Option<String>,
    pub filled_avg_price: Option<String>,
    pub answer: Option<String>,
    pub created_at: String,
    pub expires_at: String,
    pub sending_at: Option<String>,
    pub answered_at: Option<String>,
    pub read_at: Option<String>,
    pub cancel_asked_at: Option<String>,
    pub session: String,
    pub exchange: Option<String>,
    pub quote_at_ms: Option<i64>,
    pub fees_json: Option<String>,
}

impl std::fmt::Debug for MoomooOrderRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MoomooOrderRow")
            .field("id", &self.id)
            .field("preview_ref", &self.preview_ref)
            .field("client_ref", &self.client_ref)
            .field("account", &self.account_short)
            .field("account_pick", &self.account_pick)
            .field("acc_type", &self.acc_type)
            .field("symbol", &self.symbol)
            .field("side", &self.side)
            .field("order_type", &self.order_type)
            .field("qty", &self.qty)
            .field("limit_price", &self.limit_price)
            .field("status", &self.status)
            .field("state", &self.state)
            .field("session", &self.session)
            .finish_non_exhaustive()
    }
}

#[derive(Clone)]
pub struct NewMoomooOrder<'a> {
    pub preview_ref: &'a str,
    pub client_ref: &'a str,
    pub account_id: &'a str,
    pub account_pick: &'a str,
    pub account_short: &'a str,
    pub acc_type: &'a str,
    pub symbol: &'a str,
    pub side: &'a str,
    pub order_type: &'a str,
    pub qty: &'a str,
    pub limit_price: Option<&'a str>,
    pub ref_price: Option<&'a str>,
    pub created_at: &'a str,
    pub expires_at: &'a str,
    pub session: &'a str,
    pub exchange: Option<&'a str>,
}

/// The account a Preview was held for, by its client ref. The full id is never in Debug.
#[derive(Clone, PartialEq)]
pub struct MoomooKeptAccount {
    pub account_id: String,
    pub account_pick: String,
    pub account_short: String,
    pub acc_type: String,
}

impl std::fmt::Debug for MoomooKeptAccount {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "MoomooKeptAccount({} {} {})",
            self.account_short, self.account_pick, self.acc_type
        )
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Taken {
    Sending(Box<MoomooOrderRow>),
    Off,
    NotArmed,
    Unknown,
    Expired,
    Spent(String),
    /// The LIVE BUY limit a buy did not fit, 0 while it is empty.
    OverLimit(i64),
}

#[derive(Debug, Clone, Default)]
pub struct MoomooAnswer<'a> {
    pub status: &'a str,
    pub moomoo_id: Option<&'a str>,
    pub state: Option<&'a str>,
    pub filled_qty: Option<&'a str>,
    pub filled_avg_price: Option<&'a str>,
    pub answer: &'a str,
}

const COLS: &str = "id, preview_ref, client_ref, account_id, account_pick, account_short, acc_type, symbol, side, order_type, qty, limit_price, ref_price, status, moomoo_id, state, filled_qty, filled_avg_price, answer, created_at, expires_at, sending_at, answered_at, read_at, cancel_asked_at, session, exchange, quote_at_ms, fees_json";

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<MoomooOrderRow> {
    Ok(MoomooOrderRow {
        id: r.get(0)?,
        preview_ref: r.get(1)?,
        client_ref: r.get(2)?,
        account_id: r.get(3)?,
        account_pick: r.get(4)?,
        account_short: r.get(5)?,
        acc_type: r.get(6)?,
        symbol: r.get(7)?,
        side: r.get(8)?,
        order_type: r.get(9)?,
        qty: r.get(10)?,
        limit_price: r.get(11)?,
        ref_price: r.get(12)?,
        status: r.get(13)?,
        moomoo_id: r.get(14)?,
        state: r.get(15)?,
        filled_qty: r.get(16)?,
        filled_avg_price: r.get(17)?,
        answer: r.get(18)?,
        created_at: r.get(19)?,
        expires_at: r.get(20)?,
        sending_at: r.get(21)?,
        answered_at: r.get(22)?,
        read_at: r.get(23)?,
        cancel_asked_at: r.get(24)?,
        session: r.get(25)?,
        exchange: r.get(26)?,
        quote_at_ms: r.get(27)?,
        fees_json: r.get(28)?,
    })
}

fn trading_in(c: &rusqlite::Connection) -> Result<TradingRow> {
    Ok(c.query_row(
        "SELECT is_on, set_by, set_at, sig FROM moomoo_live_trading WHERE id = 1",
        [],
        |r| Ok((r.get::<_, i64>(0)? != 0, r.get(1)?, r.get(2)?, r.get(3)?)),
    )
    .optional()?)
}

type CapRow = (Option<i64>, String, String);

fn cap_in(c: &rusqlite::Connection) -> Result<Option<CapRow>> {
    Ok(c.query_row(
        "SELECT cap_dollars, cap_at, cap_sig FROM moomoo_live_trading WHERE id = 1",
        [],
        |r| {
            let d = match r.get::<_, rusqlite::types::Value>(0)? {
                rusqlite::types::Value::Integer(d) => Some(d),
                _ => None,
            };
            Ok((d, r.get(1)?, r.get(2)?))
        },
    )
    .optional()?)
}

/// The limit when it is set and the program's own; none (empty) otherwise.
fn cap_of(row: Option<CapRow>, genuine: CapCheck) -> Option<i64> {
    match row {
        Some((Some(d), at, sig)) if d >= 1 && genuine(d, &at, &sig) => Some(d),
        _ => None,
    }
}

fn dollars_words(cap: Option<i64>) -> String {
    match cap {
        Some(d) => format!("Moomoo LIVE buy limit ${d}"),
        None => "Moomoo LIVE buy limit not set".into(),
    }
}

impl Store {
    pub(super) fn moomoo_activity(
        &self,
        account_pick: &str,
        since: &str,
        after_close: &str,
        broker_costs: &BTreeMap<String, f64>,
    ) -> Result<TicketGuardActivity> {
        let c = self.conn();
        let mut st = c.prepare(
            "SELECT symbol, side, status, filled_qty, filled_avg_price, \
             COALESCE(sending_at, created_at), COALESCE(read_at, answered_at, created_at) \
             FROM moomoo_live_orders WHERE account_pick = ?1 ORDER BY id",
        )?;
        let rows = st
            .query_map(params![account_pick], ticket_guard_fill)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(risk_activity(rows, since, after_close, broker_costs))
    }

    /// Holds a LIVE Preview with the switch read in the same transaction: None, nothing held,
    /// when `on_ok` reads it off. `quote` is the time (ms) and source of the quote it was priced
    /// or sized from.
    pub fn mlive_hold_while(
        &self,
        o: &NewMoomooOrder,
        quote: Option<(i64, &str)>,
        on_ok: impl FnOnce(TradingRow) -> bool,
    ) -> Result<Option<i64>> {
        let mut c = self.conn();
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if !on_ok(trading_in(&tx)?) {
            return Ok(None);
        }
        tx.execute(
            "INSERT INTO moomoo_live_orders (preview_ref, client_ref, account_id, account_pick, account_short, acc_type, \
             symbol, side, order_type, qty, limit_price, ref_price, status, created_at, expires_at, session, exchange, \
             quote_at_ms, quote_src) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, 'previewed', ?13, ?14, ?15, ?16, ?17, ?18)",
            params![
                o.preview_ref,
                o.client_ref,
                o.account_id,
                o.account_pick,
                o.account_short,
                o.acc_type,
                o.symbol,
                o.side,
                o.order_type,
                o.qty,
                o.limit_price,
                o.ref_price,
                o.created_at,
                o.expires_at,
                o.session,
                o.exchange,
                quote.map(|q| q.0),
                quote.map(|q| q.1),
            ],
        )?;
        let id = tx.last_insert_rowid();
        tx.commit()?;
        Ok(Some(id))
    }

    /// The time (ms) of the quote kept with a Preview's hold, if any.
    pub fn mlive_quote_at(&self, preview_ref: &str) -> Result<Option<i64>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT quote_at_ms FROM moomoo_live_orders WHERE preview_ref = ?1",
                [preview_ref],
                |r| r.get::<_, Option<i64>>(0),
            )
            .optional()?
            .flatten())
    }

    /// The account a Preview was held for, by its client ref.
    pub fn mlive_kept_account(&self, client_ref: &str) -> Result<Option<MoomooKeptAccount>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT account_id, account_pick, account_short, acc_type FROM moomoo_live_orders WHERE client_ref = ?1",
                [client_ref],
                |r| {
                    Ok(MoomooKeptAccount {
                        account_id: r.get(0)?,
                        account_pick: r.get(1)?,
                        account_short: r.get(2)?,
                        acc_type: r.get(3)?,
                    })
                },
            )
            .optional()?)
    }

    /// A Preview's status and the words kept with it; None for no such ref.
    pub fn mlive_status(&self, preview_ref: &str) -> Result<Option<(String, Option<String>)>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT status, answer FROM moomoo_live_orders WHERE preview_ref = ?1",
                [preview_ref],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    }

    /// Arms the real-money confirm with the switch read in the same transaction: None, nothing
    /// armed, when `on_ok` reads it off; else whether it was armed.
    pub fn mlive_arm_while(
        &self,
        preview_ref: &str,
        now: &str,
        until: &str,
        on_ok: impl FnOnce(TradingRow) -> bool,
    ) -> Result<Option<bool>> {
        let mut c = self.conn();
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if !on_ok(trading_in(&tx)?) {
            return Ok(None);
        }
        let n = tx.execute(
            "UPDATE moomoo_live_orders SET armed_until = ?3 \
             WHERE preview_ref = ?1 AND status = 'previewed' AND expires_at > ?2",
            params![preview_ref, now, until],
        )?;
        tx.commit()?;
        Ok(Some(n == 1))
    }

    /// Takes an armed Preview to sending, in one transaction with the switch and, for a buy
    /// still previewed, the LIVE BUY limit: an empty limit is OverLimit(0), a buy that does not
    /// `fit` is OverLimit(limit). A sale never reads the limit.
    pub fn mlive_take_while(
        &self,
        preview_ref: &str,
        now: &str,
        on_ok: impl FnOnce(TradingRow) -> bool,
        genuine: CapCheck,
        fits: &dyn Fn(i64) -> bool,
    ) -> Result<Taken> {
        let mut c = self.conn();
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if !on_ok(trading_in(&tx)?) {
            return Ok(Taken::Off);
        }
        let kept: Option<(String, String)> = tx
            .query_row(
                "SELECT side, status FROM moomoo_live_orders WHERE preview_ref = ?1",
                [preview_ref],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if let Some((side, status)) = &kept
            && side != "sell"
            && status == "previewed"
        {
            match cap_of(cap_in(&tx)?, genuine) {
                None => return Ok(Taken::OverLimit(0)),
                Some(cap) if !fits(cap) => return Ok(Taken::OverLimit(cap)),
                Some(_) => {}
            }
        }
        let moved = tx.execute(
            "UPDATE moomoo_live_orders SET status = 'sending', sending_at = ?2 \
             WHERE preview_ref = ?1 AND status = 'previewed' AND expires_at > ?2 \
             AND armed_until IS NOT NULL AND armed_until > ?2",
            params![preview_ref, now],
        )?;
        let found = tx
            .query_row(
                &format!("SELECT {COLS} FROM moomoo_live_orders WHERE preview_ref = ?1"),
                [preview_ref],
                row,
            )
            .optional()?;
        tx.commit()?;
        Ok(match found {
            None => Taken::Unknown,
            Some(r) if moved == 1 => Taken::Sending(Box::new(r)),
            Some(r) if r.status == "previewed" && r.expires_at.as_str() <= now => Taken::Expired,
            Some(r) if r.status == "previewed" => Taken::NotArmed,
            Some(r) => Taken::Spent(r.status),
        })
    }

    pub fn mlive_spend(&self, preview_ref: &str, words: &str, at: &str) -> Result<bool> {
        self.mlive_close(preview_ref, "not_sent", words, at)
    }

    /// An unsent Preview ended on the screen: 'ended', left out of the lists of past orders.
    pub fn mlive_end(&self, preview_ref: &str, words: &str, at: &str) -> Result<bool> {
        self.mlive_close(preview_ref, "ended", words, at)
    }

    fn mlive_close(&self, preview_ref: &str, status: &str, words: &str, at: &str) -> Result<bool> {
        let n = self.conn().execute(
            "UPDATE moomoo_live_orders SET status = ?2, answer = ?3, answered_at = ?4 \
             WHERE preview_ref = ?1 AND status = 'previewed'",
            params![preview_ref, status, words, at],
        )?;
        Ok(n == 1)
    }

    pub fn mlive_answer(&self, id: i64, a: &MoomooAnswer, at: &str) -> Result<()> {
        self.conn().execute(
            "UPDATE moomoo_live_orders SET status = ?2, moomoo_id = COALESCE(?3, moomoo_id), state = COALESCE(?4, state), \
             filled_qty = COALESCE(?5, filled_qty), filled_avg_price = COALESCE(?6, filled_avg_price), \
             answer = ?7, answered_at = ?8 WHERE id = ?1",
            params![
                id,
                a.status,
                a.moomoo_id,
                a.state,
                a.filled_qty,
                a.filled_avg_price,
                a.answer,
                at
            ],
        )?;
        Ok(())
    }

    /// What a read of Moomoo's lists found for a row: its id there, its exchange, its state and
    /// what filled.
    #[allow(clippy::too_many_arguments)]
    pub fn mlive_read(
        &self,
        id: i64,
        moomoo_id: Option<&str>,
        exchange: Option<&str>,
        state: &str,
        filled_qty: &str,
        filled_avg_price: Option<&str>,
        at: &str,
    ) -> Result<()> {
        self.conn().execute(
            "UPDATE moomoo_live_orders SET moomoo_id = COALESCE(?2, moomoo_id), exchange = COALESCE(?3, exchange), \
             state = ?4, filled_qty = ?5, filled_avg_price = COALESCE(?6, filled_avg_price), read_at = ?7 WHERE id = ?1",
            params![id, moomoo_id, exchange, state, filled_qty, filled_avg_price, at],
        )?;
        Ok(())
    }

    /// Moomoo's fees for a filled row, as read once.
    pub fn mlive_fees(&self, id: i64, fees_json: &str) -> Result<()> {
        self.conn().execute(
            "UPDATE moomoo_live_orders SET fees_json = ?2 WHERE id = ?1 AND fees_json IS NULL",
            params![id, fees_json],
        )?;
        Ok(())
    }

    pub fn mlive_cancel_asked(&self, id: i64, at: &str) -> Result<()> {
        self.conn().execute(
            "UPDATE moomoo_live_orders SET cancel_asked_at = ?2 WHERE id = ?1",
            params![id, at],
        )?;
        Ok(())
    }

    pub fn mlive_row(&self, id: i64) -> Result<Option<MoomooOrderRow>> {
        Ok(self
            .conn()
            .query_row(
                &format!("SELECT {COLS} FROM moomoo_live_orders WHERE id = ?1"),
                [id],
                row,
            )
            .optional()?)
    }

    pub fn mlive_ref(&self, preview_ref: &str) -> Result<Option<MoomooOrderRow>> {
        Ok(self
            .conn()
            .query_row(
                &format!("SELECT {COLS} FROM moomoo_live_orders WHERE preview_ref = ?1"),
                [preview_ref],
                row,
            )
            .optional()?)
    }

    pub fn mlive_with(&self, status: &str) -> Result<Vec<MoomooOrderRow>> {
        let c = self.conn();
        let mut st = c.prepare(&format!(
            "SELECT {COLS} FROM moomoo_live_orders WHERE status = ?1 ORDER BY id"
        ))?;
        let rows = st
            .query_map([status], row)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    pub fn mlive_held(&self, now: &str) -> Result<Vec<MoomooOrderRow>> {
        let c = self.conn();
        let mut st = c.prepare(&format!(
            "SELECT {COLS} FROM moomoo_live_orders WHERE status = 'previewed' AND expires_at > ?1 ORDER BY id"
        ))?;
        let rows = st.query_map([now], row)?.collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    /// At start-up, in one transaction: every row left in sending becomes unclear, to be read
    /// back by its client ref; never sent again.
    pub fn mlive_stopped_mid_send(&self, words: &str, at: &str) -> Result<Vec<MoomooOrderRow>> {
        let mut c = self.conn();
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let rows: Vec<MoomooOrderRow> = {
            let mut st = tx.prepare(&format!(
                "SELECT {COLS} FROM moomoo_live_orders WHERE status = 'sending' ORDER BY id"
            ))?;
            st.query_map([], row)?.collect::<rusqlite::Result<_>>()?
        };
        tx.execute(
            "UPDATE moomoo_live_orders SET status = 'unclear', answer = ?1, answered_at = ?2 WHERE status = 'sending'",
            params![words, at],
        )?;
        tx.commit()?;
        Ok(rows)
    }

    pub fn mlive_trading(&self) -> Result<TradingRow> {
        trading_in(&self.conn())
    }

    /// MOOMOO LIVE TRADING on or off: writes only the switch's columns, never the limit's, with
    /// one Changes row.
    pub fn set_mlive_trading(&self, on: bool, by: &str, at: &str, sig: &str) -> Result<()> {
        self.set_mlive_trading_if(on, by, at, sig, "", |_| true)?;
        Ok(())
    }

    /// Like `set_mlive_trading`, but re-checks `test_mark` inside the immediate transaction before
    /// committing and rolls back without writing if `still_ok` returns false.
    pub fn set_mlive_trading_if<F>(
        &self,
        on: bool,
        by: &str,
        at: &str,
        sig: &str,
        test_mark: &str,
        still_ok: F,
    ) -> Result<bool>
    where
        F: FnOnce(Option<&str>) -> bool,
    {
        let mut c = self.conn();
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if !test_mark.is_empty() {
            let mark: Option<String> = tx
                .query_row(
                    "SELECT value FROM screen_marks WHERE key = ?1",
                    params![test_mark],
                    |r| r.get(0),
                )
                .optional()?;
            if !still_ok(mark.as_deref()) {
                return Ok(false);
            }
        }
        let before: Option<i64> = tx
            .query_row(
                "SELECT is_on FROM moomoo_live_trading WHERE id = 1",
                [],
                |r| r.get(0),
            )
            .optional()?;
        tx.execute(
            "INSERT INTO moomoo_live_trading (id, is_on, set_by, set_at, sig) VALUES (1, ?1, ?2, ?3, ?4) \
             ON CONFLICT (id) DO UPDATE SET is_on = ?1, set_by = ?2, set_at = ?3, sig = ?4",
            params![on as i64, by, at, sig],
        )?;
        let word = |b: bool| if b { "on" } else { "off" };
        insert_change_in(
            &tx,
            (
                "moomoo_live_trading",
                &format!("Moomoo LIVE trading {}", word(before == Some(1))),
                &format!("Moomoo LIVE trading {}", word(on)),
                by,
            ),
        )?;
        tx.commit()?;
        Ok(true)
    }

    /// The LIVE BUY limit when it is set and genuinely signed; none (empty) otherwise.
    pub fn mlive_cap(&self, genuine: CapCheck) -> Result<Option<i64>> {
        Ok(cap_of(cap_in(&self.conn())?, genuine))
    }

    /// Sets the limit for the first time, or raises it, only while the store still holds `from`
    /// (none for empty) and `dollars` is above it.
    pub fn mlive_raise_cap(
        &self,
        dollars: i64,
        from: Option<i64>,
        by_at_sig: (&str, &str, &str),
        genuine: CapCheck,
    ) -> Result<bool> {
        self.mlive_cap_to(dollars, Some(from), by_at_sig, genuine)
    }

    /// Lowers the limit, only while one is set at `dollars` or more.
    pub fn mlive_lower_cap(
        &self,
        dollars: i64,
        by_at_sig: (&str, &str, &str),
        genuine: CapCheck,
    ) -> Result<bool> {
        self.mlive_cap_to(dollars, None, by_at_sig, genuine)
    }

    fn mlive_cap_to(
        &self,
        dollars: i64,
        raise_from: Option<Option<i64>>,
        (by, at, sig): (&str, &str, &str),
        genuine: CapCheck,
    ) -> Result<bool> {
        if dollars < 1 {
            return Ok(false);
        }
        let mut c = self.conn();
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let now = cap_of(cap_in(&tx)?, genuine);
        let ok = match (raise_from, now) {
            (Some(from), now) => from == now && now.is_none_or(|n| dollars > n),
            (None, Some(n)) => dollars <= n,
            (None, None) => false,
        };
        if !ok {
            return Ok(false);
        }
        tx.execute(
            "INSERT INTO moomoo_live_trading (id, is_on, set_by, set_at, sig, cap_dollars, cap_at, cap_sig) \
             VALUES (1, 0, ?2, ?3, '', ?1, ?3, ?4) \
             ON CONFLICT (id) DO UPDATE SET cap_dollars = ?1, cap_at = ?3, cap_sig = ?4",
            params![dollars, by, at, sig],
        )?;
        insert_change_in(
            &tx,
            (
                "moomoo_live_cap",
                &dollars_words(now),
                &dollars_words(Some(dollars)),
                by,
            ),
        )?;
        tx.commit()?;
        Ok(true)
    }

    /// The salt Moomoo account picks are made with: `fresh` is kept the first time, the kept one
    /// after.
    pub fn moomoo_scope_salt(&self, fresh: &str) -> Result<String> {
        let c = self.conn();
        c.execute(
            "INSERT OR IGNORE INTO moomoo_scope_salt (id, salt) VALUES (1, ?1)",
            [fresh],
        )?;
        Ok(
            c.query_row("SELECT salt FROM moomoo_scope_salt WHERE id = 1", [], |r| {
                r.get(0)
            })?,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "281756476993718572";
    const T0: &str = "2026-12-15T15:00:00.000Z";

    fn new(r: &str, side: &'static str) -> (String, String, &'static str) {
        (r.to_string(), format!("jz-ml-{r}"), side)
    }

    fn hold(s: &Store, r: &str, side: &'static str) -> i64 {
        let (p, c, side) = new(r, side);
        s.mlive_hold_while(
            &NewMoomooOrder {
                preview_ref: &p,
                client_ref: &c,
                account_id: ID,
                account_pick: "0123456789abcdef",
                account_short: "…8572",
                acc_type: "margin",
                symbol: "AAPL",
                side,
                order_type: "limit",
                qty: "2",
                limit_price: Some("180.00"),
                ref_price: None,
                created_at: T0,
                expires_at: "2026-12-15T15:02:00.000Z",
                session: "regular",
                exchange: None,
            },
            Some((1_765_810_800_000, "schwab")),
            |_| true,
        )
        .unwrap()
        .unwrap()
    }

    fn arm(s: &Store, r: &str) {
        assert_eq!(
            s.mlive_arm_while(r, T0, "2026-12-15T15:01:00.000Z", |_| true)
                .unwrap(),
            Some(true)
        );
    }

    const AT: &str = "2026-12-15T15:00:30.000Z";
    fn yes(_: i64, _: &str, sig: &str) -> bool {
        sig == "good"
    }
    fn no(_: i64, _: &str, _: &str) -> bool {
        false
    }

    #[test]
    fn migration_56_creates_only_its_own_tables() {
        let sql = crate::MIGRATIONS.iter().find(|(v, _)| *v == 56).unwrap().1;
        let text: String = sql
            .lines()
            .filter(|l| !l.trim_start().starts_with("--"))
            .collect::<Vec<_>>()
            .join("\n");
        let statements: Vec<&str> = text
            .split(';')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        assert_eq!(statements.len(), 4);
        for st in statements {
            assert!(
                st.starts_with("CREATE TABLE IF NOT EXISTS moomoo_")
                    || st.starts_with("CREATE INDEX IF NOT EXISTS moomoo_"),
                "{st}"
            );
            for word in ["jump", "confirm", "card"] {
                assert!(!st.contains(word), "{st}");
            }
        }
    }

    #[test]
    fn with_no_row_the_switch_is_off_and_the_limit_empty() {
        let s = Store::open_in_memory().unwrap();
        assert_eq!(s.mlive_trading().unwrap(), None);
        assert_eq!(s.mlive_cap(&yes).unwrap(), None);
    }

    #[test]
    fn a_limit_whose_signature_is_not_the_program_s_reads_empty() {
        let s = Store::open_in_memory().unwrap();
        assert!(
            s.mlive_raise_cap(300, None, ("screen", AT, "good"), &yes)
                .unwrap()
        );
        assert_eq!(s.mlive_cap(&yes).unwrap(), Some(300));
        assert_eq!(s.mlive_cap(&no).unwrap(), None);
        assert!(
            !s.mlive_lower_cap(100, ("screen", AT, "good"), &no).unwrap(),
            "a lower never writes where no limit is trusted"
        );
        s.conn()
            .execute(
                "UPDATE moomoo_live_trading SET cap_dollars = 'x' WHERE id = 1",
                [],
            )
            .unwrap();
        assert_eq!(s.mlive_cap(&yes).unwrap(), None);
    }

    #[test]
    fn a_first_set_leaves_the_switch_off_and_the_switch_leaves_the_limit_alone() {
        let s = Store::open_in_memory().unwrap();
        assert!(
            s.mlive_raise_cap(250, None, ("screen", AT, "good"), &yes)
                .unwrap()
        );
        let (on, _, _, sig) = s.mlive_trading().unwrap().unwrap();
        assert!(!on);
        assert_eq!(sig, "");
        s.set_mlive_trading(true, "screen", AT, "switch-sig")
            .unwrap();
        assert_eq!(s.mlive_cap(&yes).unwrap(), Some(250));
        s.set_mlive_trading(false, "screen", AT, "").unwrap();
        assert_eq!(s.mlive_cap(&yes).unwrap(), Some(250));
        assert!(
            s.mlive_lower_cap(200, ("screen", AT, "good"), &yes)
                .unwrap()
        );
        let (on, by, _, sig) = s.mlive_trading().unwrap().unwrap();
        assert!(!on);
        assert_eq!((by.as_str(), sig.as_str()), ("screen", ""));
        let changes = s
            .query_json(
                "SELECT what, before, after FROM changes WHERE what LIKE 'moomoo_%' ORDER BY id",
                &[],
            )
            .unwrap();
        let said: Vec<String> = changes
            .iter()
            .map(|c| format!("{} {} -> {}", c["what"], c["before"], c["after"]))
            .collect();
        assert_eq!(
            said,
            [
                r#""moomoo_live_cap" "Moomoo LIVE buy limit not set" -> "Moomoo LIVE buy limit $250""#,
                r#""moomoo_live_trading" "Moomoo LIVE trading off" -> "Moomoo LIVE trading on""#,
                r#""moomoo_live_trading" "Moomoo LIVE trading on" -> "Moomoo LIVE trading off""#,
                r#""moomoo_live_cap" "Moomoo LIVE buy limit $250" -> "Moomoo LIVE buy limit $200""#,
            ]
        );
    }

    #[test]
    fn a_raise_naming_the_wrong_from_or_a_lower_above_or_with_none_set_changes_nothing() {
        let s = Store::open_in_memory().unwrap();
        let by = ("screen", AT, "good");
        assert!(!s.mlive_raise_cap(300, Some(100), by, &yes).unwrap());
        assert!(!s.mlive_lower_cap(100, by, &yes).unwrap());
        assert_eq!(s.mlive_cap(&yes).unwrap(), None);
        assert!(s.mlive_raise_cap(300, None, by, &yes).unwrap());
        assert!(!s.mlive_raise_cap(500, None, by, &yes).unwrap());
        assert!(!s.mlive_raise_cap(500, Some(200), by, &yes).unwrap());
        assert!(!s.mlive_raise_cap(300, Some(300), by, &yes).unwrap());
        assert!(!s.mlive_lower_cap(400, by, &yes).unwrap());
        assert!(!s.mlive_lower_cap(0, by, &yes).unwrap());
        assert_eq!(s.mlive_cap(&yes).unwrap(), Some(300));
        assert!(s.mlive_raise_cap(500, Some(300), by, &yes).unwrap());
        assert!(s.mlive_lower_cap(1, by, &yes).unwrap());
        assert_eq!(s.mlive_cap(&yes).unwrap(), Some(1));
    }

    #[test]
    fn a_limit_of_zero_is_refused_by_the_table_itself() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        assert!(
            c.execute(
                "INSERT INTO moomoo_live_trading (id, is_on, set_by, set_at, sig, cap_dollars) VALUES (1, 0, 'x', 't', '', 0)",
                [],
            )
            .is_err()
        );
        c.execute(
            "INSERT INTO moomoo_live_trading (id, is_on, set_by, set_at, sig, cap_dollars) VALUES (1, 0, 'x', 't', '', NULL)",
            [],
        )
        .unwrap();
        assert!(
            c.execute(
                "UPDATE moomoo_live_trading SET cap_dollars = -5 WHERE id = 1",
                []
            )
            .is_err()
        );
    }

    #[test]
    fn a_buy_is_taken_only_within_a_genuine_limit_and_a_sale_never_reads_it() {
        let s = Store::open_in_memory().unwrap();
        let id = hold(&s, "b1", "buy");
        hold(&s, "s1", "sell");
        arm(&s, "b1");
        arm(&s, "s1");
        let fits = |cap: i64| 360 <= cap;
        assert_eq!(
            s.mlive_take_while("b1", AT, |_| true, &yes, &fits).unwrap(),
            Taken::OverLimit(0),
            "an empty limit refuses a buy"
        );
        let Taken::Sending(r) = s.mlive_take_while("s1", AT, |_| true, &no, &fits).unwrap() else {
            panic!("a sale with no limit is taken");
        };
        assert_eq!(r.side, "sell");
        let by = ("screen", AT, "good");
        assert!(s.mlive_raise_cap(300, None, by, &yes).unwrap());
        assert_eq!(
            s.mlive_take_while("b1", AT, |_| true, &yes, &fits).unwrap(),
            Taken::OverLimit(300)
        );
        assert_eq!(
            s.mlive_take_while("b1", AT, |_| true, &no, &fits).unwrap(),
            Taken::OverLimit(0)
        );
        assert_eq!(s.mlive_row(id).unwrap().unwrap().status, "previewed");
        assert!(s.mlive_raise_cap(400, Some(300), by, &yes).unwrap());
        assert_eq!(
            s.mlive_take_while("b1", AT, |_| false, &yes, &fits)
                .unwrap(),
            Taken::Off
        );
        assert!(matches!(
            s.mlive_take_while("b1", AT, |_| true, &yes, &fits).unwrap(),
            Taken::Sending(_)
        ));
        assert!(s.mlive_lower_cap(1, by, &yes).unwrap());
        assert_eq!(
            s.mlive_take_while("b1", AT, |_| true, &yes, &fits).unwrap(),
            Taken::Spent("sending".into()),
            "a repeat Send tells the row's own state"
        );
        assert_eq!(
            s.mlive_take_while("nope", AT, |_| true, &yes, &fits)
                .unwrap(),
            Taken::Unknown
        );
    }

    #[test]
    fn a_hold_and_an_arm_read_the_switch_in_their_own_transaction_and_a_take_needs_the_arm() {
        let s = Store::open_in_memory().unwrap();
        let o = NewMoomooOrder {
            preview_ref: "h1",
            client_ref: "jz-ml-h1",
            account_id: ID,
            account_pick: "p",
            account_short: "…8572",
            acc_type: "margin",
            symbol: "AAPL",
            side: "sell",
            order_type: "market",
            qty: "1",
            limit_price: None,
            ref_price: None,
            created_at: T0,
            expires_at: "2026-12-15T15:02:00.000Z",
            session: "regular",
            exchange: None,
        };
        assert_eq!(s.mlive_hold_while(&o, None, |_| false).unwrap(), None);
        assert_eq!(s.mlive_status("h1").unwrap(), None);
        s.mlive_hold_while(&o, None, |_| true).unwrap().unwrap();
        assert_eq!(s.mlive_quote_at("h1").unwrap(), None);
        let fits = |_: i64| true;
        assert_eq!(
            s.mlive_take_while("h1", AT, |_| true, &yes, &fits).unwrap(),
            Taken::NotArmed
        );
        assert_eq!(
            s.mlive_arm_while("h1", T0, "2026-12-15T15:01:00.000Z", |_| false)
                .unwrap(),
            None
        );
        assert_eq!(
            s.mlive_take_while("h1", AT, |_| true, &yes, &fits).unwrap(),
            Taken::NotArmed
        );
        arm(&s, "h1");
        assert_eq!(
            s.mlive_take_while("h1", "2026-12-15T15:01:30.000Z", |_| true, &yes, &fits)
                .unwrap(),
            Taken::NotArmed,
            "past the confirm's minute"
        );
        assert_eq!(
            s.mlive_take_while("h1", "2026-12-15T15:03:00.000Z", |_| true, &yes, &fits)
                .unwrap(),
            Taken::Expired
        );
    }

    #[test]
    fn a_row_keeps_its_account_and_never_shows_the_full_id() {
        let s = Store::open_in_memory().unwrap();
        let id = hold(&s, "k1", "buy");
        let k = s.mlive_kept_account("jz-ml-k1").unwrap().unwrap();
        assert_eq!(k.account_id, ID);
        assert_eq!(
            (k.account_pick.as_str(), k.acc_type.as_str()),
            ("0123456789abcdef", "margin")
        );
        assert_eq!(s.mlive_kept_account("jz-ml-none").unwrap(), None);
        assert_eq!(s.mlive_quote_at("k1").unwrap(), Some(1_765_810_800_000));
        let r = s.mlive_row(id).unwrap().unwrap();
        assert_eq!(r.account_id, ID);
        let shown = format!("{k:?}{r:?}{}", serde_json::to_string(&r).unwrap());
        assert!(!shown.contains(ID) && !shown.contains("993718"), "{shown}");
        assert!(shown.contains("…8572"));
    }

    #[test]
    fn an_answer_a_read_fees_and_a_restart_are_kept() {
        let s = Store::open_in_memory().unwrap();
        let id = hold(&s, "a1", "sell");
        hold(&s, "a2", "sell");
        arm(&s, "a1");
        let fits = |_: i64| true;
        s.mlive_take_while("a1", AT, |_| true, &no, &fits).unwrap();
        let left = s.mlive_stopped_mid_send("stopped mid-send", AT).unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(s.mlive_row(id).unwrap().unwrap().status, "unclear");
        s.mlive_answer(
            id,
            &MoomooAnswer {
                status: "sent",
                moomoo_id: Some("FH1D5B797DAC864000"),
                state: Some("new"),
                answer: "placed",
                ..Default::default()
            },
            AT,
        )
        .unwrap();
        s.mlive_read(id, None, Some("NASDAQ"), "filled", "2", Some("181.5"), AT)
            .unwrap();
        s.mlive_fees(id, r#"{"total":0.01}"#).unwrap();
        s.mlive_fees(id, r#"{"total":9}"#).unwrap();
        s.mlive_cancel_asked(id, AT).unwrap();
        let r = s.mlive_row(id).unwrap().unwrap();
        assert_eq!(r.moomoo_id.as_deref(), Some("FH1D5B797DAC864000"));
        assert_eq!(r.exchange.as_deref(), Some("NASDAQ"));
        assert_eq!(r.filled_avg_price.as_deref(), Some("181.5"));
        assert_eq!(r.fees_json.as_deref(), Some(r#"{"total":0.01}"#));
        assert!(r.cancel_asked_at.is_some());
        assert_eq!(s.mlive_with("sent").unwrap().len(), 1);
        assert_eq!(s.mlive_held(T0).unwrap().len(), 1);
        assert!(s.mlive_spend("a2", "gone", AT).unwrap());
        assert!(!s.mlive_end("a2", "gone", AT).unwrap());
        assert_eq!(s.mlive_ref("a2").unwrap().unwrap().status, "not_sent");
    }

    #[test]
    fn the_salt_is_kept_the_first_time() {
        let s = Store::open_in_memory().unwrap();
        assert_eq!(s.moomoo_scope_salt("aa").unwrap(), "aa");
        assert_eq!(s.moomoo_scope_salt("bb").unwrap(), "aa");
    }

    #[test]
    fn the_ticket_guard_reads_only_its_own_pick_s_rows() {
        let s = Store::open_in_memory().unwrap();
        hold(&s, "g1", "buy");
        arm(&s, "g1");
        let fits = |_: i64| true;
        s.mlive_raise_cap(1000, None, ("screen", AT, "good"), &yes)
            .unwrap();
        let Taken::Sending(r) = s.mlive_take_while("g1", AT, |_| true, &yes, &fits).unwrap() else {
            panic!("not taken");
        };
        s.mlive_answer(
            r.id,
            &MoomooAnswer {
                status: "sent",
                answer: "placed",
                ..Default::default()
            },
            AT,
        )
        .unwrap();
        let mine = s
            .ticket_guard_activity(
                crate::TicketGuardBook::MoomooLive,
                "0123456789abcdef",
                "2026-12-15T00:00:00.000Z",
                "2026-12-15T21:00:00.000Z",
                &BTreeMap::new(),
            )
            .unwrap();
        assert_eq!(mine.sent_buys, 1);
        let other = s
            .ticket_guard_activity(
                crate::TicketGuardBook::MoomooLive,
                "ffffffffffffffff",
                "2026-12-15T00:00:00.000Z",
                "2026-12-15T21:00:00.000Z",
                &BTreeMap::new(),
            )
            .unwrap();
        assert_eq!(other.sent_buys, 0);
    }

    #[test]
    fn set_mlive_trading_if_refuses_when_guard_fails() {
        let s = Store::open_in_memory().unwrap();
        assert!(
            !s.set_mlive_trading_if(true, "screen", AT, "sig", "mtest", |m| m.is_some())
                .unwrap()
        );
        assert!(s.mlive_trading().unwrap().is_none());
        assert_eq!(
            s.query_json(
                "SELECT id FROM changes WHERE what = 'moomoo_live_trading'",
                &[]
            )
            .unwrap()
            .len(),
            0
        );
        s.set_mark("mtest", Some("ok")).unwrap();
        assert!(
            s.set_mlive_trading_if(true, "screen", AT, "sig", "mtest", |m| m == Some("ok"))
                .unwrap()
        );
        assert!(s.mlive_trading().unwrap().unwrap().0);
        assert_eq!(
            s.query_json(
                "SELECT id FROM changes WHERE what = 'moomoo_live_trading'",
                &[]
            )
            .unwrap()
            .len(),
            1
        );
    }
}
