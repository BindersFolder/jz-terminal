use std::collections::BTreeMap;

use anyhow::Result;
use rusqlite::{OptionalExtension, params};

use super::{Store, TicketGuardActivity, TicketGuardBook, risk_activity};
use crate::asset::OrderAsset;
use crate::crypto::{CryptoGate, CryptoTicket, SwitchRow};
use crate::ticket_orders::{self, CapFits, TicketTables};

pub use crate::exits::Book;
pub use crate::ticket_orders::{CapCheck, DayTrades};

/// Alpaca's crypto time in force: gtc or ioc.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoinTif {
    Gtc,
    Ioc,
}

impl CoinTif {
    pub fn word(self) -> &'static str {
        match self {
            CoinTif::Gtc => "gtc",
            CoinTif::Ioc => "ioc",
        }
    }
}

/// What an Alpaca row is kept as: a stock (day), or a coin with its time in force, together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlpacaKind {
    Stock,
    Crypto(CoinTif),
}

impl AlpacaKind {
    pub fn asset(self) -> OrderAsset {
        match self {
            AlpacaKind::Stock => OrderAsset::Stock,
            AlpacaKind::Crypto(_) => OrderAsset::Crypto,
        }
    }
}

impl Book {
    pub(super) fn orders(self) -> &'static str {
        match self {
            Book::Paper => "alpaca_orders",
            Book::Live => "alpaca_live_orders",
        }
    }

    pub(super) fn order_tables(self) -> TicketTables<AlpacaOrderRow> {
        TicketTables {
            orders: self.orders(),
            trading: match self {
                Book::Paper => "alpaca_trading",
                Book::Live => "alpaca_live_trading",
            },
            live: self == Book::Live,
            broker: "Alpaca",
            cap_log: "alpaca_live_cap",
            cap_default: LIVE_CAP_DEFAULT,
            coins: CryptoTicket::Alpaca,
            cols: COLS,
            row,
            life: |r| (&r.status, &r.expires_at),
        }
    }
}

pub const LIVE_CAP_DEFAULT: i64 = 500;

pub fn outside_session_working(path: &std::path::Path, since: &str) -> Result<Vec<String>> {
    outside_lines(path, since, ">=")
}

pub fn outside_session_stale(path: &std::path::Path, since: &str) -> Result<Vec<String>> {
    outside_lines(path, since, "<")
}

fn outside_lines(path: &std::path::Path, since: &str, cmp: &str) -> Result<Vec<String>> {
    let done = "'filled', 'done_for_day', 'canceled', 'expired', 'replaced', 'rejected'";
    let mut out = vec![];
    for (book, who) in [(Book::Paper, "Alpaca paper"), (Book::Live, "Alpaca LIVE")] {
        out.extend(
            book.order_tables()
                .ticket_outside(path, since, cmp, who, done)?,
        );
    }
    Ok(out)
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct AlpacaOrderRow {
    pub id: i64,
    pub preview_ref: String,
    pub client_order_id: String,
    pub symbol: String,
    pub side: String,
    pub order_type: String,
    pub qty: Option<String>,
    pub notional: Option<String>,
    pub limit_price: Option<String>,
    pub status: String,
    pub alpaca_id: Option<String>,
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
    /// The key of the account a Preview was made in: the key for one that opens, "exit:" and the key for an exit.
    /// Empty: an exit made before exits kept theirs. None: a row made before Previews said which.
    pub account_key: Option<String>,
    pub session: String,
    #[serde(skip)]
    pub asset: OrderAsset,
    /// A crypto row's gtc or ioc; None for a stock row, which goes day.
    #[serde(skip)]
    pub time_in_force: Option<String>,
    /// A crypto row's price per coin its size was checked at; None for a stock row.
    #[serde(skip)]
    pub ref_price: Option<String>,
}

#[derive(Debug, Clone)]
pub struct NewAlpacaOrder<'a> {
    pub preview_ref: &'a str,
    pub client_order_id: &'a str,
    pub symbol: &'a str,
    pub side: &'a str,
    pub order_type: &'a str,
    pub qty: Option<&'a str>,
    pub notional: Option<&'a str>,
    pub limit_price: Option<&'a str>,
    pub created_at: &'a str,
    pub expires_at: &'a str,
    pub session: &'a str,
}

pub type Taken = ticket_orders::Taken<AlpacaOrderRow>;

const COLS: &str = "id, preview_ref, client_order_id, symbol, side, order_type, qty, notional, limit_price, status, alpaca_id, state, filled_qty, filled_avg_price, answer, created_at, expires_at, sending_at, answered_at, read_at, cancel_asked_at, account_key, session, asset, time_in_force, ref_price";

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<AlpacaOrderRow> {
    Ok(AlpacaOrderRow {
        id: r.get(0)?,
        preview_ref: r.get(1)?,
        client_order_id: r.get(2)?,
        symbol: r.get(3)?,
        side: r.get(4)?,
        order_type: r.get(5)?,
        qty: r.get(6)?,
        notional: r.get(7)?,
        limit_price: r.get(8)?,
        status: r.get(9)?,
        alpaca_id: r.get(10)?,
        state: r.get(11)?,
        filled_qty: r.get(12)?,
        filled_avg_price: r.get(13)?,
        answer: r.get(14)?,
        created_at: r.get(15)?,
        expires_at: r.get(16)?,
        sending_at: r.get(17)?,
        answered_at: r.get(18)?,
        read_at: r.get(19)?,
        cancel_asked_at: r.get(20)?,
        account_key: r.get(21)?,
        session: r.get(22)?,
        asset: r.get(23)?,
        time_in_force: r.get(24)?,
        ref_price: r.get(25)?,
    })
}

#[derive(Debug, Clone, Default)]
pub struct AlpacaAnswer<'a> {
    pub status: &'a str,
    pub alpaca_id: Option<&'a str>,
    pub state: Option<&'a str>,
    pub filled_qty: Option<&'a str>,
    pub filled_avg_price: Option<&'a str>,
    pub answer: &'a str,
}

impl Store {
    pub fn alpaca_orders_between(
        &self,
        symbol: &str,
        from: &str,
        to: &str,
        include_live: bool,
    ) -> Result<Vec<(bool, AlpacaOrderRow)>> {
        let books = [Book::Paper, Book::Live].map(Book::order_tables);
        let books = if include_live {
            &books[..]
        } else {
            &books[..1]
        };
        TicketTables::ticket_rows_between(books, &self.conn(), symbol, from, to)
    }

    pub(super) fn alpaca_activity(
        &self,
        book: TicketGuardBook,
        since: &str,
        after_close: &str,
        broker_costs: &BTreeMap<String, f64>,
    ) -> Result<TicketGuardActivity> {
        let book = match book {
            TicketGuardBook::AlpacaPaper => Book::Paper,
            TicketGuardBook::AlpacaReal => Book::Live,
            _ => unreachable!(),
        };
        let rows = book.order_tables().ticket_fills(&self.conn(), None)?;
        Ok(risk_activity(rows, since, after_close, broker_costs))
    }

    pub fn apaper_hold(&self, book: Book, o: &NewAlpacaOrder) -> Result<i64> {
        self.apaper_hold_in(book, o, None)
    }

    /// As apaper_hold, with the key of the account the Preview was made in.
    pub fn apaper_hold_in(
        &self,
        book: Book,
        o: &NewAlpacaOrder,
        account_key: Option<&str>,
    ) -> Result<i64> {
        insert_hold(&self.conn(), book, o, account_key, AlpacaKind::Stock)
    }

    /// As apaper_hold_in, for an order of `kind`, with the switch read in the same transaction: None,
    /// and nothing held, when on_ok reads it off. A crypto order is held only while `crypto`
    /// reads the Alpaca crypto switch of this book on, in the same transaction, and its row keeps
    /// crypto and its time in force together in the same write, with the time (ms) and source of
    /// the quote it was priced or sized from and, for a coin, the price per coin it was checked at.
    #[allow(clippy::too_many_arguments)]
    pub fn apaper_hold_kind_while(
        &self,
        book: Book,
        o: &NewAlpacaOrder,
        account_key: Option<&str>,
        kind: AlpacaKind,
        quote: Option<(i64, &str)>,
        ref_price: Option<&str>,
        on_ok: impl FnOnce(SwitchRow) -> bool,
        crypto: Option<CryptoGate>,
    ) -> Result<Option<i64>> {
        let of = (kind.asset(), o.side == "sell");
        let mut c = self.conn();
        book.order_tables()
            .ticket_hold(&mut c, of, on_ok, crypto, |tx| {
                let id = insert_hold(tx, book, o, account_key, kind)?;
                let t = book.orders();
                if let Some((at, src)) = quote {
                    tx.execute(
                        &format!("UPDATE {t} SET quote_at_ms = ?2, quote_src = ?3 WHERE id = ?1"),
                        params![id, at, src],
                    )?;
                }
                if let Some(p) = ref_price.filter(|_| kind != AlpacaKind::Stock) {
                    tx.execute(
                        &format!("UPDATE {t} SET ref_price = ?2 WHERE id = ?1"),
                        params![id, p],
                    )?;
                }
                Ok(id)
            })
    }

    /// The time (ms) of the quote kept with a Preview's hold, if any.
    pub fn apaper_quote_at(&self, book: Book, preview_ref: &str) -> Result<Option<i64>> {
        book.order_tables()
            .ticket_kept(&self.conn(), "quote_at_ms", preview_ref)
    }

    /// A Preview's status and the words kept with it; None for no such ref.
    pub fn apaper_status(
        &self,
        book: Book,
        preview_ref: &str,
    ) -> Result<Option<(String, Option<String>)>> {
        book.order_tables().ticket_status(&self.conn(), preview_ref)
    }

    /// The salt the Alpaca account binding key and the sizer scope are made with: `fresh` is kept
    /// the first time, the kept one after.
    pub fn alpaca_scope_salt(&self, fresh: &str) -> Result<String> {
        let c = self.conn();
        let kept: Option<String> = c
            .query_row("SELECT salt FROM alpaca_scope_salt WHERE id = 1", [], |r| {
                r.get(0)
            })
            .optional()?;
        if let Some(s) = kept {
            return Ok(s);
        }
        c.execute(
            "INSERT OR IGNORE INTO alpaca_scope_salt (id, salt) VALUES (1, ?1)",
            [fresh],
        )?;
        Ok(
            c.query_row("SELECT salt FROM alpaca_scope_salt WHERE id = 1", [], |r| {
                r.get(0)
            })?,
        )
    }
}

/// A Send's take inside the caller's transaction, which the caller commits: anything that must
/// start or fall with the order is written beside it.
#[allow(clippy::too_many_arguments)]
pub(super) fn take_counted_in(
    tx: &rusqlite::Transaction<'_>,
    book: Book,
    preview_ref: &str,
    now: &str,
    on_ok: impl FnOnce(SwitchRow) -> bool,
    crypto: Option<CryptoGate>,
    limit: CapFits,
    trades: DayTrades,
) -> Result<Taken> {
    book.order_tables()
        .ticket_take_in(tx, preview_ref, now, on_ok, crypto, limit, trades)
}

/// The order row of a sale made for a stop, written as sending: it had no Preview to be taken from.
pub(super) fn exit_sale_in(
    tx: &rusqlite::Transaction<'_>,
    book: Book,
    o: &NewAlpacaOrder,
    account_key: &str,
    now: &str,
) -> Result<AlpacaOrderRow> {
    let key = format!("exit:{account_key}");
    let id = insert_hold(tx, book, o, Some(&key), AlpacaKind::Stock)?;
    book.order_tables().ticket_sending(tx, id, now)
}

fn insert_hold(
    c: &rusqlite::Connection,
    book: Book,
    o: &NewAlpacaOrder,
    account_key: Option<&str>,
    kind: AlpacaKind,
) -> Result<i64> {
    let (asset, tif) = match kind {
        AlpacaKind::Stock => ("stock", None),
        AlpacaKind::Crypto(t) => ("crypto", Some(t.word())),
    };
    c.execute(
        &format!(
            "INSERT INTO {} (preview_ref, client_order_id, symbol, side, order_type, qty, notional, limit_price, status, created_at, expires_at, account_key, asset, time_in_force, session) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'previewed', ?9, ?10, ?11, ?12, ?13, ?14)",
            book.orders()
        ),
        rusqlite::params![
            o.preview_ref,
            o.client_order_id,
            o.symbol,
            o.side,
            o.order_type,
            o.qty,
            o.notional,
            o.limit_price,
            o.created_at,
            o.expires_at,
            account_key,
            asset,
            tif,
            o.session
        ],
    )?;
    Ok(c.last_insert_rowid())
}

impl Store {
    /// Keeps on a held exit whose account was not checked at Preview the account its Send found
    /// it in ("exit:" and that key). Any other row is left as it is.
    pub fn apaper_rebind_exit(&self, book: Book, preview_ref: &str, key: &str) -> Result<()> {
        self.conn().execute(
            &format!(
                "UPDATE {} SET account_key = ?2 \
                 WHERE preview_ref = ?1 AND account_key = 'exit:' AND status = 'previewed'",
                book.orders()
            ),
            params![preview_ref, format!("exit:{key}")],
        )?;
        Ok(())
    }

    /// Makes the live cap row unreadable.
    #[doc(hidden)]
    pub fn alive_break_cap_for_tests(&self) -> Result<()> {
        self.conn().execute(
            &format!(
                "UPDATE {} SET cap_dollars = 'bad' WHERE id = 1",
                Book::Live.order_tables().trading
            ),
            [],
        )?;
        Ok(())
    }

    /// The account key a Preview was made in; None when it has none or no such row.
    pub fn apaper_account_key(&self, book: Book, preview_ref: &str) -> Result<Option<String>> {
        book.order_tables()
            .ticket_kept(&self.conn(), "account_key", preview_ref)
    }

    pub fn apaper_arm(
        &self,
        book: Book,
        preview_ref: &str,
        now: &str,
        until: &str,
    ) -> Result<bool> {
        book.order_tables()
            .ticket_arm(&self.conn(), preview_ref, now, until)
    }

    /// As apaper_arm, with the switch read in the same transaction: None, nothing armed, when on_ok
    /// reads it off. A crypto row is armed only while `crypto` reads its switch on.
    pub fn apaper_arm_gated(
        &self,
        book: Book,
        preview_ref: &str,
        now: &str,
        until: &str,
        on_ok: impl FnOnce(SwitchRow) -> bool,
        crypto: Option<CryptoGate>,
    ) -> Result<Option<bool>> {
        let mut c = self.conn();
        book.order_tables()
            .ticket_arm_gated(&mut c, preview_ref, now, until, on_ok, crypto)
    }

    pub fn apaper_take(&self, book: Book, preview_ref: &str, now: &str) -> Result<Taken> {
        self.apaper_take_counted(book, preview_ref, now, |_| true, None, None, None)
    }

    /// A crypto row is taken only while `crypto` reads its switch on; with `trades`, an opening only
    /// while the book's buys taken today, stock and coin, are under the most a day.
    #[allow(clippy::too_many_arguments)]
    pub fn apaper_take_counted(
        &self,
        book: Book,
        preview_ref: &str,
        now: &str,
        on_ok: impl FnOnce(SwitchRow) -> bool,
        crypto: Option<CryptoGate>,
        limit: CapFits,
        trades: DayTrades,
    ) -> Result<Taken> {
        let mut c = self.conn();
        book.order_tables()
            .ticket_take(&mut c, preview_ref, now, on_ok, crypto, limit, trades)
    }

    pub fn apaper_spend(
        &self,
        book: Book,
        preview_ref: &str,
        words: &str,
        at: &str,
    ) -> Result<bool> {
        book.order_tables()
            .ticket_close(&self.conn(), preview_ref, "not_sent", words, at)
    }

    /// An unsent Preview ended on the screen: 'ended', left out of the recent list.
    pub fn apaper_end(&self, book: Book, preview_ref: &str, words: &str, at: &str) -> Result<bool> {
        book.order_tables()
            .ticket_close(&self.conn(), preview_ref, "ended", words, at)
    }

    pub fn apaper_answer(&self, book: Book, id: i64, a: &AlpacaAnswer, at: &str) -> Result<()> {
        self.conn().execute(
            &format!(
                "UPDATE {} SET status = ?2, alpaca_id = COALESCE(?3, alpaca_id), state = COALESCE(?4, state), \
                 filled_qty = COALESCE(?5, filled_qty), filled_avg_price = COALESCE(?6, filled_avg_price), \
                 answer = ?7, answered_at = ?8 WHERE id = ?1",
                book.orders()
            ),
            params![
                id,
                a.status,
                a.alpaca_id,
                a.state,
                a.filled_qty,
                a.filled_avg_price,
                a.answer,
                at
            ],
        )?;
        Ok(())
    }

    pub fn apaper_read(
        &self,
        book: Book,
        id: i64,
        state: &str,
        filled_qty: &str,
        filled_avg_price: Option<&str>,
        at: &str,
    ) -> Result<()> {
        self.conn().execute(
            &format!(
                "UPDATE {} SET state = ?2, filled_qty = ?3, filled_avg_price = COALESCE(?4, filled_avg_price), read_at = ?5 WHERE id = ?1",
                book.orders()
            ),
            params![id, state, filled_qty, filled_avg_price, at],
        )?;
        Ok(())
    }

    pub fn apaper_cancel_asked(&self, book: Book, id: i64, at: &str) -> Result<()> {
        book.order_tables()
            .ticket_cancel_asked(&self.conn(), id, at)
    }

    pub fn apaper_row(&self, book: Book, id: i64) -> Result<Option<AlpacaOrderRow>> {
        book.order_tables().ticket_row(&self.conn(), "id", id)
    }

    /// The order row of a client order id, which is how a stop names its buys and sales.
    pub fn apaper_by_client(
        &self,
        book: Book,
        client_order_id: &str,
    ) -> Result<Option<AlpacaOrderRow>> {
        book.order_tables()
            .ticket_row(&self.conn(), "client_order_id", client_order_id)
    }

    pub fn apaper_with(&self, book: Book, status: &str) -> Result<Vec<AlpacaOrderRow>> {
        book.order_tables().ticket_rows_with(&self.conn(), status)
    }

    pub fn apaper_recent(&self, book: Book, limit: i64) -> Result<Vec<AlpacaOrderRow>> {
        book.order_tables().ticket_rows_recent(&self.conn(), limit)
    }

    /// In one read, newest first: the newest `limit` rows past Preview, every sending or unclear
    /// row, and every sent row whose state is not one of `ended`.
    pub fn apaper_shown(
        &self,
        book: Book,
        limit: i64,
        ended: &[&str],
    ) -> Result<Vec<AlpacaOrderRow>> {
        book.order_tables()
            .ticket_rows_shown(&self.conn(), limit, ended)
    }

    pub fn apaper_held(&self, book: Book, now: &str) -> Result<Vec<AlpacaOrderRow>> {
        book.order_tables().ticket_rows_held(&self.conn(), now)
    }

    pub fn apaper_stopped_mid_send(
        &self,
        book: Book,
        words: &str,
        at: &str,
    ) -> Result<Vec<AlpacaOrderRow>> {
        book.order_tables()
            .ticket_stopped(&mut self.conn(), words, at)
    }

    /// A SELL of shares whose answer never came, found never to have reached Alpaca. False when it
    /// was answered or read back meanwhile: nothing is changed.
    pub fn apaper_never_sent(&self, book: Book, id: i64, words: &str, at: &str) -> Result<bool> {
        book.order_tables()
            .ticket_never_sent(&self.conn(), id, words, at)
    }

    pub fn apaper_trading(&self, book: Book) -> Result<SwitchRow> {
        book.order_tables().ticket_switch(&self.conn())
    }

    pub fn set_apaper_trading(
        &self,
        book: Book,
        on: bool,
        by: &str,
        at: &str,
        sig: &str,
    ) -> Result<()> {
        let mut c = self.conn();
        book.order_tables()
            .set_ticket_switch(&mut c, on, (by, at, sig))
    }

    pub fn alive_cap(&self, genuine: CapCheck) -> Result<i64> {
        Book::Live.order_tables().ticket_cap(&self.conn(), genuine)
    }

    pub fn alive_lower_cap(
        &self,
        dollars: i64,
        by_at_sig: (&str, &str, &str),
        genuine: CapCheck,
    ) -> Result<bool> {
        let mut c = self.conn();
        Book::Live
            .order_tables()
            .set_ticket_cap(&mut c, dollars, None, by_at_sig, genuine)
    }

    pub fn alive_raise_cap(
        &self,
        dollars: i64,
        from: i64,
        by_at_sig: (&str, &str, &str),
        genuine: CapCheck,
    ) -> Result<bool> {
        let mut c = self.conn();
        Book::Live
            .order_tables()
            .set_ticket_cap(&mut c, dollars, Some(from), by_at_sig, genuine)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOTH: [(Book, &str); 2] = [(Book::Paper, "paper"), (Book::Live, "LIVE")];
    const LONG_AGO: &str = "2000-01-01T00:00:00.000Z";

    fn on_disk() -> (tempfile::TempDir, std::path::PathBuf, Store) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("station.db");
        let s = Store::open(&path).unwrap();
        (dir, path, s)
    }

    fn hold_outside(s: &Store, book: Book, session: &str) -> i64 {
        s.apaper_hold(
            book,
            &NewAlpacaOrder {
                preview_ref: "p1",
                client_order_id: "jz-1",
                symbol: "SOFI",
                side: "buy",
                order_type: "limit",
                qty: Some("10"),
                notional: None,
                limit_price: Some("9.50"),
                created_at: "2026-12-07T02:00:00.000Z",
                expires_at: "2099-01-01T00:00:00.000Z",
                session,
            },
        )
        .unwrap()
    }

    /// The held order, taken as its Send takes it: a LIVE one after its confirm.
    fn take_outside(s: &Store, book: Book) -> AlpacaOrderRow {
        let at = "2026-12-07T02:00:30.000Z";
        s.apaper_arm(book, "p1", at, "2026-12-07T02:01:30.000Z")
            .unwrap();
        match s.apaper_take(book, "p1", at).unwrap() {
            Taken::Sending(r) => *r,
            t => panic!("{t:?}"),
        }
    }

    fn hold_while(
        s: &Store,
        book: Book,
        o: &NewAlpacaOrder,
        on_ok: impl FnOnce(SwitchRow) -> bool,
    ) -> Result<Option<i64>> {
        s.apaper_hold_kind_while(
            book,
            o,
            Some("k"),
            AlpacaKind::Stock,
            None,
            None,
            on_ok,
            None,
        )
    }

    #[test]
    fn an_order_held_for_the_night_keeps_its_session_and_counts_as_working_once_it_is_sending() {
        for (book, w) in BOTH {
            let (_dir, path, s) = on_disk();
            let id = hold_outside(&s, book, "overnight");
            assert!(outside_session_working(&path, LONG_AGO).unwrap().is_empty());
            assert_eq!(take_outside(&s, book).session, "overnight", "{w}");
            assert_eq!(
                s.apaper_row(book, id).unwrap().unwrap().session,
                "overnight"
            );
            assert_eq!(
                outside_session_working(&path, LONG_AGO).unwrap(),
                vec![format!("Alpaca {w} jz-1 overnight sending")]
            );
        }
    }

    #[test]
    fn a_store_from_before_live_rows_kept_a_session_reads_as_none_outside_it() {
        let (_dir, path, s) = on_disk();
        hold_outside(&s, Book::Live, "overnight");
        take_outside(&s, Book::Live);
        assert_eq!(outside_session_working(&path, LONG_AGO).unwrap().len(), 1);
        s.conn()
            .execute("ALTER TABLE alpaca_live_orders DROP COLUMN session", [])
            .unwrap();
        assert!(outside_session_working(&path, LONG_AGO).unwrap().is_empty());
        let later = "2099-01-01T00:00:00.000Z";
        assert!(outside_session_stale(&path, later).unwrap().is_empty());
    }

    #[test]
    fn a_sending_order_older_than_a_day_order_can_last_is_stale_not_working() {
        for (book, w) in BOTH {
            let (_dir, path, s) = on_disk();
            hold_outside(&s, book, "overnight");
            take_outside(&s, book);
            let cut = "2026-12-07T02:10:00.000Z";
            assert!(outside_session_working(&path, cut).unwrap().is_empty());
            assert_eq!(
                outside_session_stale(&path, cut).unwrap(),
                vec![format!("Alpaca {w} jz-1 overnight sending")]
            );
            let cut = "2026-12-07T00:00:00.000Z";
            assert_eq!(outside_session_working(&path, cut).unwrap().len(), 1);
            assert!(outside_session_stale(&path, cut).unwrap().is_empty());
        }
    }

    #[test]
    fn a_finished_outside_session_order_stops_counting_as_working() {
        let states = [
            (Some("filled"), false),
            (Some("done_for_day"), false),
            (Some("canceled"), false),
            (Some("expired"), false),
            (Some("replaced"), false),
            (Some("rejected"), false),
            (Some("new"), true),
            (Some("partially_filled"), true),
            (Some("pending_cancel"), true),
            (Some("something_new"), true),
            (None, true),
        ];
        for (book, w) in BOTH {
            for (state, working) in states {
                let (_dir, path, s) = on_disk();
                let id = hold_outside(&s, book, "extended");
                take_outside(&s, book);
                s.apaper_answer(
                    book,
                    id,
                    &AlpacaAnswer {
                        status: "sent",
                        alpaca_id: Some("a1"),
                        state,
                        filled_qty: None,
                        filled_avg_price: None,
                        answer: "",
                    },
                    "2026-12-07T02:00:31.000Z",
                )
                .unwrap();
                assert_eq!(
                    !outside_session_working(&path, LONG_AGO).unwrap().is_empty(),
                    working,
                    "{w} {state:?}"
                );
            }
        }
    }

    fn held(s: &Store, r: &str, expires: &str) -> i64 {
        s.apaper_hold(
            Book::Paper,
            &NewAlpacaOrder {
                preview_ref: r,
                client_order_id: &format!("jz-{r}"),
                symbol: "SPY",
                side: "buy",
                order_type: "limit",
                qty: Some("2"),
                notional: None,
                limit_price: Some("500.00"),
                created_at: "2026-12-04T15:00:00.000Z",
                expires_at: expires,
                session: "regular",
            },
        )
        .unwrap()
    }

    #[test]
    fn a_preview_is_taken_to_sending_once_and_only_in_its_time() {
        let s = Store::open_in_memory().unwrap();
        let id = held(&s, "r1", "2026-12-04T15:02:00.000Z");
        held(&s, "r2", "2026-12-04T15:02:00.000Z");
        let at = "2026-12-04T15:01:00.000Z";
        let Taken::Sending(r) = s.apaper_take(Book::Paper, "r1", at).unwrap() else {
            panic!("not taken");
        };
        assert_eq!((r.id, r.status.as_str()), (id, "sending"));
        assert_eq!(r.sending_at.as_deref(), Some(at));
        assert_eq!(r.limit_price.as_deref(), Some("500.00"));
        assert_eq!(
            s.apaper_take(Book::Paper, "r1", at).unwrap(),
            Taken::Spent("sending".into())
        );
        assert_eq!(
            s.apaper_take(Book::Paper, "nope", at).unwrap(),
            Taken::Unknown
        );
        assert_eq!(
            s.apaper_take_counted(Book::Paper, "r2", at, |_| false, None, None, None)
                .unwrap(),
            Taken::Off
        );
        assert_eq!(
            s.apaper_take(Book::Paper, "r2", "2026-12-04T15:02:00.000Z")
                .unwrap(),
            Taken::Expired
        );
        assert_eq!(
            s.apaper_row(Book::Paper, id).unwrap().unwrap().status,
            "sending"
        );
        assert_eq!(s.apaper_held(Book::Paper, at).unwrap().len(), 1);
    }

    #[test]
    fn rows_left_sending_become_unclear_at_start() {
        let s = Store::open_in_memory().unwrap();
        let id = held(&s, "r1", "2026-12-04T15:02:00.000Z");
        held(&s, "r2", "2026-12-04T15:02:00.000Z");
        s.apaper_take(Book::Paper, "r1", "2026-12-04T15:01:00.000Z")
            .unwrap();
        let left = s
            .apaper_stopped_mid_send(Book::Paper, "stopped mid-send", "2026-12-04T16:00:00.000Z")
            .unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].id, id);
        let r = s.apaper_row(Book::Paper, id).unwrap().unwrap();
        assert_eq!(r.status, "unclear");
        assert!(s.apaper_with(Book::Paper, "sending").unwrap().is_empty());
        assert_eq!(s.apaper_with(Book::Paper, "previewed").unwrap().len(), 1);
    }

    #[test]
    fn an_answer_and_a_read_are_kept() {
        let s = Store::open_in_memory().unwrap();
        let id = held(&s, "r1", "2026-12-04T15:02:00.000Z");
        s.apaper_take(Book::Paper, "r1", "2026-12-04T15:01:00.000Z")
            .unwrap();
        s.apaper_answer(
            Book::Paper,
            id,
            &AlpacaAnswer {
                status: "sent",
                alpaca_id: Some("abc-1"),
                state: Some("new"),
                filled_qty: Some("0"),
                filled_avg_price: None,
                answer: "accepted",
            },
            "2026-12-04T15:01:01.000Z",
        )
        .unwrap();
        s.apaper_read(
            Book::Paper,
            id,
            "filled",
            "2",
            Some("499.5"),
            "2026-12-04T15:01:11.000Z",
        )
        .unwrap();
        s.apaper_cancel_asked(Book::Paper, id, "2026-12-04T15:01:12.000Z")
            .unwrap();
        let r = s.apaper_row(Book::Paper, id).unwrap().unwrap();
        assert_eq!(r.alpaca_id.as_deref(), Some("abc-1"));
        assert_eq!(r.state.as_deref(), Some("filled"));
        assert_eq!(r.filled_qty.as_deref(), Some("2"));
        assert_eq!(r.filled_avg_price.as_deref(), Some("499.5"));
        assert!(r.cancel_asked_at.is_some());
        assert_eq!(s.apaper_recent(Book::Paper, 10).unwrap().len(), 1);
    }

    #[test]
    fn the_switch_is_off_with_no_row_and_kept_with_a_change_row() {
        let s = Store::open_in_memory().unwrap();
        assert_eq!(s.apaper_trading(Book::Paper).unwrap(), None);
        s.set_apaper_trading(
            Book::Paper,
            true,
            "screen",
            "2026-12-04T15:00:00.000Z",
            "sig",
        )
        .unwrap();
        let (on, by, _, sig) = s.apaper_trading(Book::Paper).unwrap().unwrap();
        assert!(on);
        assert_eq!((by.as_str(), sig.as_str()), ("screen", "sig"));
    }

    #[test]
    fn migration_29_creates_only_its_own_tables() {
        let sql = crate::MIGRATIONS.iter().find(|(v, _)| *v == 29).unwrap().1;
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
        assert_eq!(statements.len(), 3);
        for st in statements {
            assert!(
                st.starts_with("CREATE TABLE IF NOT EXISTS alpaca_")
                    || st.starts_with("CREATE INDEX IF NOT EXISTS alpaca_"),
                "{st}"
            );
        }
    }

    fn held_in(s: &Store, book: Book, r: &str, expires: &str) -> i64 {
        s.apaper_hold(
            book,
            &NewAlpacaOrder {
                preview_ref: r,
                client_order_id: &format!("jz-{r}"),
                symbol: "SPY",
                side: "buy",
                order_type: "market",
                qty: None,
                notional: Some("50"),
                limit_price: None,
                created_at: "2026-12-04T15:00:00.000Z",
                expires_at: expires,
                session: "regular",
            },
        )
        .unwrap()
    }

    #[test]
    fn a_live_preview_is_taken_only_after_its_real_money_confirm_and_before_it_runs_out() {
        let s = Store::open_in_memory().unwrap();
        let exp = "2026-12-04T15:02:00.000Z";
        held_in(&s, Book::Live, "L1", exp);
        let at = "2026-12-04T15:01:00.000Z";
        assert_eq!(
            s.apaper_take(Book::Live, "L1", at).unwrap(),
            Taken::NotArmed
        );
        assert_eq!(s.apaper_held(Book::Live, at).unwrap().len(), 1);
        assert!(
            s.apaper_arm(Book::Live, "L1", at, "2026-12-04T15:01:30.000Z")
                .unwrap()
        );
        assert_eq!(
            s.apaper_take(Book::Live, "L1", "2026-12-04T15:01:31.000Z")
                .unwrap(),
            Taken::NotArmed
        );
        assert!(
            s.apaper_arm(Book::Live, "L1", at, "2026-12-04T15:01:50.000Z")
                .unwrap()
        );
        let Taken::Sending(r) = s.apaper_take(Book::Live, "L1", at).unwrap() else {
            panic!("not taken");
        };
        assert_eq!(r.status, "sending");
        assert_eq!(
            s.apaper_take(Book::Live, "L1", at).unwrap(),
            Taken::Spent("sending".into())
        );
        assert!(!s.apaper_arm(Book::Live, "nope", at, exp).unwrap());
        assert!(!s.apaper_arm(Book::Live, "L1", at, exp).unwrap());
        held_in(&s, Book::Paper, "P1", exp);
        assert!(!s.apaper_arm(Book::Paper, "P1", at, exp).unwrap());
        assert!(matches!(
            s.apaper_take(Book::Paper, "P1", at).unwrap(),
            Taken::Sending(_)
        ));
    }

    #[test]
    fn paper_and_live_rows_and_switches_never_show_in_each_other() {
        let s = Store::open_in_memory().unwrap();
        let exp = "2026-12-04T15:02:00.000Z";
        let at = "2026-12-04T15:00:30.000Z";
        let live = held_in(&s, Book::Live, "same-ref-live", exp);
        let paper = held_in(&s, Book::Paper, "same-ref-paper", exp);
        assert_eq!(live, paper);
        assert_eq!(s.apaper_held(Book::Live, at).unwrap().len(), 1);
        assert_eq!(s.apaper_held(Book::Paper, at).unwrap().len(), 1);
        assert_eq!(
            s.apaper_take(Book::Paper, "same-ref-live", at).unwrap(),
            Taken::Unknown
        );
        assert_eq!(
            s.apaper_take(Book::Live, "same-ref-paper", at).unwrap(),
            Taken::Unknown
        );
        s.apaper_arm(Book::Live, "same-ref-live", at, exp).unwrap();
        assert!(matches!(
            s.apaper_take(Book::Live, "same-ref-live", at).unwrap(),
            Taken::Sending(_)
        ));
        assert_eq!(s.apaper_with(Book::Live, "sending").unwrap().len(), 1);
        assert!(s.apaper_with(Book::Paper, "sending").unwrap().is_empty());
        assert_eq!(s.apaper_held(Book::Paper, at).unwrap().len(), 1);
        assert!(s.apaper_recent(Book::Paper, 10).unwrap().is_empty());
        assert_eq!(s.apaper_recent(Book::Live, 10).unwrap().len(), 1);
        s.apaper_stopped_mid_send(Book::Paper, "x", at).unwrap();
        assert_eq!(s.apaper_with(Book::Live, "sending").unwrap().len(), 1);
        s.set_apaper_trading(Book::Live, true, "screen", at, "sig")
            .unwrap();
        assert_eq!(s.apaper_trading(Book::Paper).unwrap(), None);
        assert!(s.apaper_trading(Book::Live).unwrap().unwrap().0);
        s.set_apaper_trading(Book::Paper, true, "screen", at, "sig")
            .unwrap();
        s.set_apaper_trading(Book::Live, false, "screen", at, "")
            .unwrap();
        assert!(s.apaper_trading(Book::Paper).unwrap().unwrap().0);
        assert!(!s.apaper_trading(Book::Live).unwrap().unwrap().0);
    }

    #[test]
    fn the_live_limit_starts_at_500_moves_either_way_and_reads_only_when_signed() {
        let s = Store::open_in_memory().unwrap();
        let at = "2026-12-04T15:00:00.000Z";
        let ok = |d: i64, a: &str, sig: &str| sig == format!("sig|{d}|{a}");
        let sig = |d: i64| format!("sig|{d}|{at}");
        assert_eq!(s.alive_cap(&ok).unwrap(), 500);
        assert!(!s.alive_lower_cap(0, ("screen", at, &sig(0)), &ok).unwrap());
        assert!(
            !s.alive_lower_cap(-5, ("screen", at, &sig(-5)), &ok)
                .unwrap()
        );
        assert!(
            !s.alive_lower_cap(501, ("screen", at, &sig(501)), &ok)
                .unwrap()
        );
        assert!(
            s.alive_lower_cap(300, ("screen", at, &sig(300)), &ok)
                .unwrap()
        );
        assert_eq!(s.alive_cap(&ok).unwrap(), 300);
        assert!(
            !s.alive_lower_cap(400, ("screen", at, &sig(400)), &ok)
                .unwrap()
        );
        assert!(
            !s.alive_raise_cap(300, 300, ("screen", at, &sig(300)), &ok)
                .unwrap()
        );
        assert!(
            s.alive_raise_cap(5000, 300, ("screen", at, &sig(5000)), &ok)
                .unwrap()
        );
        assert_eq!(s.alive_cap(&ok).unwrap(), 5000);
        s.set_apaper_trading(Book::Live, true, "screen", at, "sig")
            .unwrap();
        assert_eq!(s.alive_cap(&ok).unwrap(), 5000);
        s.conn()
            .execute("UPDATE alpaca_live_trading SET cap_dollars = 99999", [])
            .unwrap();
        assert_eq!(s.alive_cap(&ok).unwrap(), 500);
        s.conn()
            .execute("UPDATE alpaca_live_trading SET cap_dollars = 0", [])
            .ok();
        assert_eq!(s.alive_cap(&ok).unwrap(), 500);
        assert!(
            !s.alive_raise_cap(500, 500, ("screen", at, &sig(500)), &ok)
                .unwrap()
        );
        assert!(
            s.alive_lower_cap(200, ("screen", at, &sig(200)), &ok)
                .unwrap()
        );
        assert_eq!(s.alive_cap(&ok).unwrap(), 200);
    }

    #[test]
    fn a_raise_confirmed_on_a_limit_since_lowered_changes_nothing() {
        let s = Store::open_in_memory().unwrap();
        let at = "2026-12-04T15:00:00.000Z";
        let ok = |d: i64, a: &str, sig: &str| sig == format!("sig|{d}|{at}") && a == at;
        let sig = |d: i64| format!("sig|{d}|{at}");
        assert!(
            s.alive_lower_cap(100, ("screen", at, &sig(100)), &ok)
                .unwrap()
        );
        assert!(
            !s.alive_raise_cap(2000, 500, ("screen", at, &sig(2000)), &ok)
                .unwrap()
        );
        assert_eq!(s.alive_cap(&ok).unwrap(), 100);
        assert!(
            s.alive_raise_cap(2000, 100, ("screen", at, &sig(2000)), &ok)
                .unwrap()
        );
        assert_eq!(s.alive_cap(&ok).unwrap(), 2000);
    }

    #[test]
    fn migration_50_keeps_every_alpaca_order_row_and_takes_ended() {
        let (_dir, s) = crate::status_migration_keeps(
            50,
            "INSERT INTO alpaca_orders (id, preview_ref, client_order_id, symbol, side, order_type, qty, status, created_at, expires_at, session) \
             VALUES (7, 'a', 'ca', 'X', 'buy', 'limit', '1', 'sent', 't', 't', 'extended');
             INSERT INTO alpaca_live_orders (id, preview_ref, client_order_id, symbol, side, order_type, notional, status, created_at, expires_at, armed_until) \
             VALUES (9, 'b', 'cb', 'X', 'buy', 'market', '5', 'previewed', 't', 't', 'z');",
            &["alpaca_orders", "alpaca_live_orders"],
        );
        for (word, ok) in [("limit", true), ("stop", false)] {
            let set = format!("UPDATE alpaca_live_orders SET order_type = '{word}'");
            assert_eq!(s.conn().execute(&set, []).is_ok(), ok, "{word}");
        }
    }

    #[test]
    fn migration_60_keeps_a_whole_live_row_and_an_old_one_reads_as_regular() {
        let (_dir, s) = crate::status_migration_keeps(
            60,
            "INSERT INTO alpaca_live_orders (id, preview_ref, client_order_id, symbol, side, order_type, qty, limit_price, status, \
             alpaca_id, state, filled_qty, filled_avg_price, answer, created_at, expires_at, sending_at, answered_at, read_at, \
             cancel_asked_at, armed_until, account_key, asset, time_in_force, quote_at_ms, quote_src, ref_price) \
             VALUES (9, 'b', 'cb', 'BTC/USD', 'buy', 'limit', '0.5', '90000', 'sent', 'a1', 'new', '0.1', '89999', 'ok', 't1', 't2', \
             't3', 't4', 't5', 't6', 't7', 'k', 'crypto', 'gtc', 1234, 'src', '90001');",
            &["alpaca_live_orders"],
        );
        let r = s.apaper_row(Book::Live, 9).unwrap().unwrap();
        assert_eq!(r.session, "regular");
    }

    #[test]
    fn migration_54_keeps_every_alpaca_row_and_an_old_row_reads_as_a_day_stock() {
        let (_dir, s) = crate::status_migration_keeps(
            54,
            "INSERT INTO alpaca_orders (id, preview_ref, client_order_id, symbol, side, order_type, qty, status, created_at, expires_at, session) \
             VALUES (7, 'a', 'ca', 'X', 'buy', 'limit', '1', 'sent', 't', 't', 'extended');
             INSERT INTO alpaca_live_orders (id, preview_ref, client_order_id, symbol, side, order_type, notional, status, created_at, expires_at, armed_until) \
             VALUES (9, 'b', 'cb', 'X', 'buy', 'market', '5', 'previewed', 't', 't', 'z');",
            &["alpaca_orders", "alpaca_live_orders"],
        );
        for (book, id) in [(Book::Paper, 7), (Book::Live, 9)] {
            let r = s.apaper_row(book, id).unwrap().unwrap();
            assert_eq!((r.asset, r.time_in_force), (OrderAsset::Stock, None));
        }
        let c = s.conn();
        for t in ["alpaca_orders", "alpaca_live_orders"] {
            c.execute(
                &format!("UPDATE {t} SET asset = 'crypto', time_in_force = 'gtc'"),
                [],
            )
            .unwrap();
            for bad in ["asset = 'coin'", "time_in_force = 'day'", "asset = NULL"] {
                assert!(
                    c.execute(&format!("UPDATE {t} SET {bad}"), []).is_err(),
                    "{t} {bad}"
                );
            }
        }
        drop(c);
        for (book, id) in [(Book::Paper, 7), (Book::Live, 9)] {
            let r = s.apaper_row(book, id).unwrap().unwrap();
            assert_eq!(r.asset, OrderAsset::Crypto);
            assert_eq!(r.time_in_force.as_deref(), Some("gtc"));
            let shown = serde_json::to_string(&r).unwrap();
            assert!(
                !shown.contains("crypto") && !shown.contains("gtc"),
                "{shown}"
            );
        }
        assert!(s.apaper_row(Book::Paper, 9).unwrap().is_none());
        assert!(s.apaper_row(Book::Live, 7).unwrap().is_none());
    }

    #[test]
    fn a_preview_from_before_51_reads_as_none_and_a_new_exit_as_empty() {
        let (_dir, s) = crate::status_migration_keeps(
            51,
            "INSERT INTO alpaca_orders (id, preview_ref, client_order_id, symbol, side, order_type, qty, limit_price, status, created_at, expires_at, session) \
             VALUES (3, 'old', 'c-old', 'X', 'buy', 'limit', '5', '1', 'previewed', 't', 'z', 'regular'); \
             INSERT INTO alpaca_live_orders (id, preview_ref, client_order_id, symbol, side, order_type, qty, status, created_at, expires_at) \
             VALUES (3, 'old-l', 'c-old-l', 'X', 'buy', 'market', '5', 'previewed', 't', 'z');",
            &["alpaca_orders", "alpaca_live_orders"],
        );
        assert_eq!(s.apaper_account_key(Book::Paper, "old").unwrap(), None);
        assert_eq!(s.apaper_account_key(Book::Live, "old-l").unwrap(), None);
        let new = |r: &'static str| NewAlpacaOrder {
            preview_ref: r,
            client_order_id: r,
            symbol: "X",
            side: "buy",
            order_type: "limit",
            qty: Some("5"),
            notional: None,
            limit_price: Some("1"),
            created_at: "t",
            expires_at: "z",
            session: "regular",
        };
        s.apaper_hold_in(Book::Paper, &new("exit"), Some(""))
            .unwrap();
        s.apaper_hold_in(Book::Paper, &new("opens"), Some("k1"))
            .unwrap();
        assert_eq!(
            s.apaper_account_key(Book::Paper, "exit").unwrap(),
            Some(String::new())
        );
        assert_eq!(
            s.apaper_account_key(Book::Paper, "opens").unwrap(),
            Some("k1".into())
        );
        assert_eq!(
            s.apaper_recent(Book::Paper, 30).unwrap().len(),
            0,
            "previews are not past orders"
        );
    }

    #[test]
    fn a_hold_and_an_arm_read_the_switch_in_their_own_transaction() {
        let s = Store::open_in_memory().unwrap();
        let new = |r: &'static str| NewAlpacaOrder {
            preview_ref: r,
            client_order_id: r,
            symbol: "X",
            side: "buy",
            order_type: "market",
            qty: None,
            notional: Some("5"),
            limit_price: None,
            created_at: "2026-12-04T15:00:00.000Z",
            expires_at: "2026-12-04T15:02:00.000Z",
            session: "regular",
        };
        let seen = std::cell::Cell::new(0);
        let off = |_: SwitchRow| {
            seen.set(seen.get() + 1);
            false
        };
        assert_eq!(hold_while(&s, Book::Live, &new("l1"), off).unwrap(), None);
        assert_eq!(
            s.apaper_status(Book::Live, "l1").unwrap(),
            None,
            "nothing held"
        );
        let id = hold_while(&s, Book::Live, &new("l1"), |_| true).unwrap();
        assert!(id.is_some());
        let at = "2026-12-04T15:00:10.000Z";
        let until = "2026-12-04T15:01:10.000Z";
        assert_eq!(
            s.apaper_arm_gated(Book::Live, "l1", at, until, off, None)
                .unwrap(),
            None
        );
        assert_eq!(seen.get(), 2);
        assert_eq!(
            s.apaper_status(Book::Live, "l1").unwrap(),
            Some(("previewed".into(), None))
        );
        assert_eq!(
            s.apaper_take(Book::Live, "l1", at).unwrap(),
            Taken::NotArmed,
            "an arm read as off arms nothing"
        );
        assert_eq!(
            s.apaper_arm_gated(Book::Live, "l1", at, until, |_| true, None)
                .unwrap(),
            Some(true)
        );
        assert!(matches!(
            s.apaper_take(Book::Live, "l1", at).unwrap(),
            Taken::Sending(_)
        ));
        assert_eq!(
            s.apaper_status(Book::Live, "l1").unwrap().unwrap().0,
            "sending"
        );
    }

    #[test]
    fn migration_36_creates_only_its_own_tables() {
        let sql = crate::MIGRATIONS.iter().find(|(v, _)| *v == 36).unwrap().1;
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
        assert_eq!(statements.len(), 3);
        for st in statements {
            assert!(
                st.starts_with("CREATE TABLE IF NOT EXISTS alpaca_live_")
                    || st.starts_with("CREATE INDEX IF NOT EXISTS alpaca_live_"),
                "{st}"
            );
        }
    }

    #[test]
    fn an_opening_takes_the_day_s_last_trade_in_its_own_take_and_an_exit_never_counts() {
        let s = Store::open_in_memory().unwrap();
        let new = |r: &'static str, side: &'static str, symbol: &'static str| NewAlpacaOrder {
            preview_ref: r,
            client_order_id: r,
            symbol,
            side,
            order_type: "limit",
            qty: Some("1"),
            notional: None,
            limit_price: Some("1"),
            created_at: "2026-12-04T15:00:00.000Z",
            expires_at: "2026-12-04T15:02:00.000Z",
            session: "regular",
        };
        let at = "2026-12-04T15:00:01.000Z";
        let today = Some((1, "2026-12-04T05:00:00.000Z"));
        let take = |r, trades| {
            s.apaper_take_counted(Book::Paper, r, at, |_| true, None, None, trades)
                .unwrap()
        };
        s.apaper_hold(Book::Paper, &new("stock", "buy", "SPY"))
            .unwrap();
        s.apaper_hold(Book::Paper, &new("coin", "buy", "BTC/USD"))
            .unwrap();
        s.apaper_hold(Book::Paper, &new("exit", "sell", "SPY"))
            .unwrap();
        assert!(matches!(take("stock", today), Taken::Sending(_)));
        assert_eq!(take("coin", today), Taken::OverTrades(1, 1));
        assert_eq!(
            s.apaper_status(Book::Paper, "coin").unwrap().unwrap().0,
            "previewed"
        );
        assert!(matches!(take("exit", None), Taken::Sending(_)));
        let tomorrow = Some((1, "2026-12-05T05:00:00.000Z"));
        assert!(matches!(take("coin", tomorrow), Taken::Sending(_)));
    }

    #[test]
    fn a_crypto_row_keeps_its_time_in_force_and_quote_and_goes_only_under_its_switch() {
        let s = Store::open_in_memory().unwrap();
        let new = |r: &'static str| NewAlpacaOrder {
            preview_ref: r,
            client_order_id: r,
            symbol: "BTC/USD",
            side: "buy",
            order_type: "market",
            qty: Some("0.0001"),
            notional: None,
            limit_price: None,
            created_at: "2026-12-04T15:00:00.000Z",
            expires_at: "2026-12-04T15:02:00.000Z",
            session: "regular",
        };
        let on: CryptoGate = &|r| r.is_some_and(|r| r.0);
        let coin = AlpacaKind::Crypto(CoinTif::Ioc);
        for book in [Book::Paper, Book::Live] {
            let hold = |r, gate| {
                s.apaper_hold_kind_while(
                    book,
                    &new(r),
                    Some("k"),
                    coin,
                    Some((7, "q")),
                    Some("50000"),
                    |_| true,
                    gate,
                )
                .unwrap()
            };
            assert_eq!(hold("c0", None), None);
            assert_eq!(hold("c0", Some(on)), None, "no switch row is off");
            s.set_crypto_trading(
                CryptoTicket::Alpaca,
                book == Book::Live,
                true,
                "screen",
                "t",
                "sig",
            )
            .unwrap();
            assert!(hold("c1", Some(on)).is_some());
            let r = s.apaper_take_counted(
                book,
                "c1",
                "2026-12-04T15:00:01.000Z",
                |_| true,
                None,
                None,
                None,
            );
            assert_eq!(r.unwrap(), Taken::Off, "no gate never takes a crypto row");
            let row = s
                .apaper_with(book, "previewed")
                .unwrap()
                .into_iter()
                .find(|r| r.preview_ref == "c1")
                .unwrap();
            assert_eq!(row.asset, OrderAsset::Crypto);
            assert_eq!(row.time_in_force.as_deref(), Some("ioc"));
            assert_eq!(s.apaper_quote_at(book, "c1").unwrap(), Some(7));
            hold_while(&s, book, &new("s1"), |_| true).unwrap();
            let stock = s
                .apaper_with(book, "previewed")
                .unwrap()
                .into_iter()
                .find(|r| r.preview_ref == "s1")
                .unwrap();
            assert_eq!(
                (stock.asset, stock.time_in_force),
                (OrderAsset::Stock, None)
            );
            assert_eq!(s.apaper_quote_at(book, "s1").unwrap(), None);
        }
    }

    // Order rules A5 and B1's crypto note: a coin sale is held, armed and taken with its crypto
    // switch off or never set; the ticket's own switch still stops it.
    #[test]
    fn a_crypto_sale_is_held_armed_and_taken_with_its_switch_off() {
        let s = Store::open_in_memory().unwrap();
        let new = |r: &'static str, side: &'static str| NewAlpacaOrder {
            preview_ref: r,
            client_order_id: r,
            symbol: "BTC/USD",
            side,
            order_type: "limit",
            qty: Some("0.0001"),
            notional: None,
            limit_price: Some("50000"),
            created_at: "2026-12-04T15:00:00.000Z",
            expires_at: "2026-12-04T15:02:00.000Z",
            session: "regular",
        };
        let off: CryptoGate = &|_| false;
        let coin = AlpacaKind::Crypto(CoinTif::Gtc);
        let (at, until) = ("2026-12-04T15:00:10.000Z", "2026-12-04T15:01:10.000Z");
        for book in [Book::Paper, Book::Live] {
            let hold = |r, side, on: bool, gate| {
                s.apaper_hold_kind_while(
                    book,
                    &new(r, side),
                    Some("k"),
                    coin,
                    None,
                    None,
                    |_| on,
                    gate,
                )
                .unwrap()
            };
            assert_eq!(hold("b1", "buy", true, Some(off)), None, "a buy: off");
            assert_eq!(hold("x1", "sell", false, Some(off)), None, "ticket off");
            assert_eq!(hold("x1", "sell", true, None), None, "no gate");
            assert!(hold("x1", "sell", true, Some(off)).is_some());
            let armed = s
                .apaper_arm_gated(book, "x1", at, until, |_| true, Some(off))
                .unwrap();
            assert_eq!(armed, Some(book == Book::Live), "{book:?}");
            assert_eq!(
                s.apaper_take_counted(book, "x1", at, |_| false, Some(off), None, None)
                    .unwrap(),
                Taken::Off,
                "the ticket's switch still stops a sale"
            );
            assert!(matches!(
                s.apaper_take_counted(book, "x1", at, |_| true, Some(off), None, None)
                    .unwrap(),
                Taken::Sending(_)
            ));
        }
    }
}
