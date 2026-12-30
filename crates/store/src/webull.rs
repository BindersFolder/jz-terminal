use std::collections::BTreeMap;

use anyhow::Result;
use rusqlite::{OptionalExtension, params};

use super::{Store, TicketGuardActivity, TicketGuardBook, insert_change_in, risk_activity};
use crate::asset::OrderAsset;
use crate::crypto::{CryptoGate, CryptoTicket, SwitchRow};
use crate::ticket_orders::{self, CapFits, TicketTables};

pub use crate::ticket_orders::CapCheck;

pub fn outside_session_working(path: &std::path::Path, since: &str) -> Result<Vec<String>> {
    outside_lines(path, since, ">=")
}

pub fn outside_session_stale(path: &std::path::Path, since: &str) -> Result<Vec<String>> {
    outside_lines(path, since, "<")
}

fn outside_lines(path: &std::path::Path, since: &str, cmp: &str) -> Result<Vec<String>> {
    let done = "'FILLED', 'CANCELLED', 'FAILED'";
    let mut out = vec![];
    for (book, who) in [(Book::Paper, "Webull paper"), (Book::Live, "Webull live")] {
        out.extend(
            book.order_tables()
                .ticket_outside(path, since, cmp, who, done)?,
        );
    }
    Ok(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Book {
    Paper,
    Live,
}

impl Book {
    pub(super) fn orders(self) -> &'static str {
        match self {
            Book::Paper => "webull_orders",
            Book::Live => "webull_live_orders",
        }
    }

    pub(super) fn order_tables(self) -> TicketTables<WebullOrderRow> {
        TicketTables {
            orders: self.orders(),
            trading: match self {
                Book::Paper => "webull_trading",
                Book::Live => "webull_live_trading",
            },
            live: self == Book::Live,
            broker: "Webull",
            cap_log: "webull_live_cap",
            cap_default: LIVE_CAP_DEFAULT,
            coins: CryptoTicket::Webull,
            cols: COLS,
            row,
            life: |r| (&r.status, &r.expires_at),
        }
    }
}

pub const LIVE_CAP_DEFAULT: i64 = 500;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenRecord {
    pub token_sha: String,
    pub status: String,
    pub expires_at_ms: i64,
    pub created_at: String,
    pub checked_at: String,
    pub sig: String,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct WebullOrderRow {
    pub id: i64,
    pub preview_ref: String,
    pub client_order_id: String,
    pub account_id: String,
    pub symbol: String,
    pub side: String,
    pub order_type: String,
    pub qty: String,
    pub limit_price: Option<String>,
    pub ref_price: Option<String>,
    pub status: String,
    pub webull_id: Option<String>,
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
    #[serde(skip)]
    pub asset: OrderAsset,
}

#[derive(Debug, Clone)]
pub struct NewWebullOrder<'a> {
    pub preview_ref: &'a str,
    pub client_order_id: &'a str,
    pub account_id: &'a str,
    pub symbol: &'a str,
    pub side: &'a str,
    pub order_type: &'a str,
    pub qty: &'a str,
    pub limit_price: Option<&'a str>,
    pub ref_price: Option<&'a str>,
    pub created_at: &'a str,
    pub expires_at: &'a str,
    pub session: &'a str,
}

pub type Taken = ticket_orders::Taken<WebullOrderRow>;

const COLS: &str = "id, preview_ref, client_order_id, account_id, symbol, side, order_type, qty, limit_price, ref_price, status, webull_id, state, filled_qty, filled_avg_price, answer, created_at, expires_at, sending_at, answered_at, read_at, cancel_asked_at, session, asset";

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<WebullOrderRow> {
    Ok(WebullOrderRow {
        id: r.get(0)?,
        preview_ref: r.get(1)?,
        client_order_id: r.get(2)?,
        account_id: r.get(3)?,
        symbol: r.get(4)?,
        side: r.get(5)?,
        order_type: r.get(6)?,
        qty: r.get(7)?,
        limit_price: r.get(8)?,
        ref_price: r.get(9)?,
        status: r.get(10)?,
        webull_id: r.get(11)?,
        state: r.get(12)?,
        filled_qty: r.get(13)?,
        filled_avg_price: r.get(14)?,
        answer: r.get(15)?,
        created_at: r.get(16)?,
        expires_at: r.get(17)?,
        sending_at: r.get(18)?,
        answered_at: r.get(19)?,
        read_at: r.get(20)?,
        cancel_asked_at: r.get(21)?,
        session: r.get(22)?,
        asset: r.get(23)?,
    })
}

#[derive(Debug, Clone, Default)]
pub struct WebullAnswer<'a> {
    pub status: &'a str,
    pub webull_id: Option<&'a str>,
    pub state: Option<&'a str>,
    pub filled_qty: Option<&'a str>,
    pub filled_avg_price: Option<&'a str>,
    pub answer: &'a str,
}

impl Store {
    pub fn webull_orders_between(
        &self,
        symbol: &str,
        from: &str,
        to: &str,
        include_live: bool,
    ) -> Result<Vec<(bool, WebullOrderRow)>> {
        let books = [Book::Paper, Book::Live].map(Book::order_tables);
        let books = if include_live {
            &books[..]
        } else {
            &books[..1]
        };
        TicketTables::ticket_rows_between(books, &self.conn(), symbol, from, to)
    }

    pub(super) fn webull_activity(
        &self,
        book: TicketGuardBook,
        account: &str,
        since: &str,
        after_close: &str,
        broker_costs: &BTreeMap<String, f64>,
    ) -> Result<TicketGuardActivity> {
        let book = match book {
            TicketGuardBook::WebullPaper => Book::Paper,
            TicketGuardBook::WebullLive => Book::Live,
            _ => unreachable!(),
        };
        let rows = book
            .order_tables()
            .ticket_fills(&self.conn(), Some(account))?;
        Ok(risk_activity(rows, since, after_close, broker_costs))
    }

    pub fn wpaper_hold(&self, book: Book, o: &NewWebullOrder) -> Result<i64> {
        insert_hold(&self.conn(), book, o)
    }

    /// As wpaper_hold, for an order of `asset`, with the switch read in the same transaction: None,
    /// and nothing held, when on_ok reads it off. The row keeps in the same write the time (ms) and
    /// source of the quote the order was priced or sized from. A crypto order is held only while
    /// `crypto` reads the Webull crypto switch of this book on, in the same transaction, and its
    /// row keeps it as crypto in the same write.
    pub fn wpaper_hold_asset_while(
        &self,
        book: Book,
        o: &NewWebullOrder,
        asset: OrderAsset,
        quote: Option<(i64, &str)>,
        on_ok: impl FnOnce(SwitchRow) -> bool,
        crypto: Option<CryptoGate>,
    ) -> Result<Option<i64>> {
        let of = (asset, o.side == "sell");
        let mut c = self.conn();
        book.order_tables()
            .ticket_hold(&mut c, of, on_ok, crypto, |tx| {
                let id = insert_hold(tx, book, o)?;
                let t = book.orders();
                if asset == OrderAsset::Crypto {
                    tx.execute(
                        &format!("UPDATE {t} SET asset = 'crypto' WHERE id = ?1"),
                        [id],
                    )?;
                }
                if let Some((at, src)) = quote {
                    tx.execute(
                        &format!("UPDATE {t} SET quote_at_ms = ?1, quote_src = ?2 WHERE id = ?3"),
                        params![at, src, id],
                    )?;
                }
                Ok(id)
            })
    }

    /// The time (ms) of the quote kept with a Preview's hold, if any.
    pub fn wpaper_quote_at(&self, book: Book, preview_ref: &str) -> Result<Option<i64>> {
        book.order_tables()
            .ticket_kept(&self.conn(), "quote_at_ms", preview_ref)
    }

    /// Makes the live cap row unreadable.
    #[doc(hidden)]
    pub fn wlive_break_cap_for_tests(&self) -> Result<()> {
        let trd = Book::Live.order_tables().trading;
        self.conn().execute(
            &format!("UPDATE {trd} SET cap_dollars = 'bad' WHERE id = 1"),
            [],
        )?;
        Ok(())
    }

    #[doc(hidden)]
    pub fn webull_quote_lost_for_tests(&self, live: bool, preview_ref: &str) -> Result<()> {
        let ord = if live { Book::Live } else { Book::Paper }.orders();
        self.conn().execute(
            &format!("UPDATE {ord} SET quote_at_ms = NULL WHERE preview_ref = ?1"),
            [preview_ref],
        )?;
        Ok(())
    }

    /// A Preview's status and the words kept with it; None for no such ref.
    pub fn wpaper_status(
        &self,
        book: Book,
        preview_ref: &str,
    ) -> Result<Option<(String, Option<String>)>> {
        book.order_tables().ticket_status(&self.conn(), preview_ref)
    }

    /// As wpaper_arm, with the switch read in the same transaction: None, nothing armed, when on_ok
    /// reads it off. A crypto row is armed only while `crypto` reads its switch on.
    pub fn wpaper_arm_gated(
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
}

fn insert_hold(c: &rusqlite::Connection, book: Book, o: &NewWebullOrder) -> Result<i64> {
    let ord = book.orders();
    c.execute(
        &format!("INSERT INTO {ord} (preview_ref, client_order_id, account_id, symbol, side, order_type, qty, limit_price, ref_price, status, created_at, expires_at, session) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'previewed', ?10, ?11, ?12)"),
        params![
            o.preview_ref,
            o.client_order_id,
            o.account_id,
            o.symbol,
            o.side,
            o.order_type,
            o.qty,
            o.limit_price,
            o.ref_price,
            o.created_at,
            o.expires_at,
            o.session
        ],
    )?;
    Ok(c.last_insert_rowid())
}

/// `wpaper_take_within` inside a transaction of the caller's, who commits it.
pub(super) fn take_within_in(
    tx: &rusqlite::Transaction<'_>,
    book: Book,
    preview_ref: &str,
    now: &str,
    on_ok: impl FnOnce(SwitchRow) -> bool,
    limit: CapFits,
    crypto: Option<CryptoGate>,
) -> Result<Taken> {
    book.order_tables()
        .ticket_take_in(tx, preview_ref, now, on_ok, crypto, limit, None)
}

/// The order of a stop's sale, written as sending: no Preview of it was held.
pub(super) fn exit_sale_in(
    tx: &rusqlite::Transaction<'_>,
    book: Book,
    o: &NewWebullOrder,
    now: &str,
) -> Result<WebullOrderRow> {
    let id = insert_hold(tx, book, o)?;
    book.order_tables().ticket_sending(tx, id, now)
}

impl Store {
    pub fn wpaper_take(&self, book: Book, preview_ref: &str, now: &str) -> Result<Taken> {
        self.wpaper_take_within(book, preview_ref, now, |_| true, None, None)
    }

    /// A crypto row is taken only while `crypto` reads its switch on.
    pub fn wpaper_take_within(
        &self,
        book: Book,
        preview_ref: &str,
        now: &str,
        on_ok: impl FnOnce(SwitchRow) -> bool,
        limit: CapFits,
        crypto: Option<CryptoGate>,
    ) -> Result<Taken> {
        let mut c = self.conn();
        book.order_tables()
            .ticket_take(&mut c, preview_ref, now, on_ok, crypto, limit, None)
    }

    pub fn wpaper_spend(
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
    pub fn wpaper_end(&self, book: Book, preview_ref: &str, words: &str, at: &str) -> Result<bool> {
        book.order_tables()
            .ticket_close(&self.conn(), preview_ref, "ended", words, at)
    }

    pub fn wpaper_answer(&self, book: Book, id: i64, a: &WebullAnswer, at: &str) -> Result<()> {
        let ord = book.orders();
        self.conn().execute(
            &format!("UPDATE {ord} SET status = ?2, webull_id = COALESCE(?3, webull_id), state = COALESCE(?4, state), \
             filled_qty = COALESCE(?5, filled_qty), filled_avg_price = COALESCE(?6, filled_avg_price), \
             answer = ?7, answered_at = ?8 WHERE id = ?1"),
            params![
                id,
                a.status,
                a.webull_id,
                a.state,
                a.filled_qty,
                a.filled_avg_price,
                a.answer,
                at
            ],
        )?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn wpaper_read(
        &self,
        book: Book,
        id: i64,
        webull_id: Option<&str>,
        state: &str,
        filled_qty: &str,
        filled_avg_price: Option<&str>,
        at: &str,
    ) -> Result<()> {
        let ord = book.orders();
        self.conn().execute(
            &format!("UPDATE {ord} SET webull_id = COALESCE(?2, webull_id), state = ?3, filled_qty = ?4, filled_avg_price = COALESCE(?5, filled_avg_price), read_at = ?6 WHERE id = ?1"),
            params![id, webull_id, state, filled_qty, filled_avg_price, at],
        )?;
        Ok(())
    }

    pub fn wpaper_cancel_asked(&self, book: Book, id: i64, at: &str) -> Result<()> {
        book.order_tables()
            .ticket_cancel_asked(&self.conn(), id, at)
    }

    pub fn wpaper_row(&self, book: Book, id: i64) -> Result<Option<WebullOrderRow>> {
        book.order_tables().ticket_row(&self.conn(), "id", id)
    }

    pub fn wpaper_ref(&self, book: Book, preview_ref: &str) -> Result<Option<WebullOrderRow>> {
        book.order_tables()
            .ticket_row(&self.conn(), "preview_ref", preview_ref)
    }

    pub fn wpaper_by_client(
        &self,
        book: Book,
        client_order_id: &str,
    ) -> Result<Option<WebullOrderRow>> {
        book.order_tables()
            .ticket_row(&self.conn(), "client_order_id", client_order_id)
    }

    /// Keeps an unclear SELL of shares as one that never got there: the broker says it has no such
    /// order. False: it is not unclear any more.
    pub fn wpaper_never_sent(&self, book: Book, id: i64, words: &str, at: &str) -> Result<bool> {
        book.order_tables()
            .ticket_never_sent(&self.conn(), id, words, at)
    }

    pub fn wpaper_with(&self, book: Book, status: &str) -> Result<Vec<WebullOrderRow>> {
        book.order_tables().ticket_rows_with(&self.conn(), status)
    }

    /// In one read, newest first: the newest `limit` rows past Preview, every sending or unclear
    /// row, and every sent row whose state is not one of `ended`.
    pub fn wpaper_shown(
        &self,
        book: Book,
        limit: i64,
        ended: &[&str],
    ) -> Result<Vec<WebullOrderRow>> {
        book.order_tables()
            .ticket_rows_shown(&self.conn(), limit, ended)
    }

    pub fn wpaper_recent(&self, book: Book, limit: i64) -> Result<Vec<WebullOrderRow>> {
        book.order_tables().ticket_rows_recent(&self.conn(), limit)
    }

    pub fn wpaper_held(&self, book: Book, now: &str) -> Result<Vec<WebullOrderRow>> {
        book.order_tables().ticket_rows_held(&self.conn(), now)
    }

    /// At start-up, in one transaction: every row left in sending (the
    /// program stopped between the take and the answer) becomes unclear,
    /// to be read back by its client_order_id; never sent again.
    pub fn wpaper_stopped_mid_send(
        &self,
        book: Book,
        words: &str,
        at: &str,
    ) -> Result<Vec<WebullOrderRow>> {
        book.order_tables()
            .ticket_stopped(&mut self.conn(), words, at)
    }

    pub fn wpaper_trading(&self, book: Book) -> Result<SwitchRow> {
        book.order_tables().ticket_switch(&self.conn())
    }

    pub fn set_wpaper_trading(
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

    pub fn wpaper_arm(
        &self,
        book: Book,
        preview_ref: &str,
        now: &str,
        until: &str,
    ) -> Result<bool> {
        book.order_tables()
            .ticket_arm(&self.conn(), preview_ref, now, until)
    }

    pub fn wlive_cap(&self, genuine: CapCheck) -> Result<i64> {
        Book::Live.order_tables().ticket_cap(&self.conn(), genuine)
    }

    pub fn wlive_lower_cap(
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

    pub fn wlive_raise_cap(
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

    pub fn wlive_token(&self) -> Result<Option<TokenRecord>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT token_sha, status, expires_at_ms, created_at, checked_at, sig FROM webull_live_token WHERE id = 1",
                [],
                |r| {
                    Ok(TokenRecord {
                        token_sha: r.get(0)?,
                        status: r.get(1)?,
                        expires_at_ms: r.get(2)?,
                        created_at: r.get(3)?,
                        checked_at: r.get(4)?,
                        sig: r.get(5)?,
                    })
                },
            )
            .optional()?)
    }

    pub fn set_wlive_token(&self, t: &TokenRecord, by: &str) -> Result<()> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        let before: Option<(String, String)> = tx
            .query_row(
                "SELECT token_sha, status FROM webull_live_token WHERE id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        tx.execute(
            "INSERT INTO webull_live_token (id, token_sha, status, expires_at_ms, created_at, checked_at, sig) \
             VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6) ON CONFLICT (id) DO UPDATE SET token_sha = ?1, status = ?2, \
             expires_at_ms = ?3, created_at = ?4, checked_at = ?5, sig = ?6",
            params![t.token_sha, t.status, t.expires_at_ms, t.created_at, t.checked_at, t.sig],
        )?;
        let same = before
            .as_ref()
            .is_some_and(|(sha, st)| *sha == t.token_sha && *st == t.status);
        if !same {
            let was = match &before {
                None => "no Webull live access token".to_string(),
                Some((sha, st)) if *sha == t.token_sha => format!("Webull live access {st}"),
                Some((_, st)) => format!("an earlier Webull live access token, {st}"),
            };
            insert_change_in(
                &tx,
                (
                    "webull_live_token",
                    &was,
                    &format!("Webull live access {}", t.status),
                    by,
                ),
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn forget_wlive_token(&self, by: &str) -> Result<()> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        let n = tx.execute("DELETE FROM webull_live_token WHERE id = 1", [])?;
        if n > 0 {
            insert_change_in(
                &tx,
                (
                    "webull_live_token",
                    "a Webull live access token",
                    "no Webull live access token",
                    by,
                ),
            )?;
        }
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held(s: &Store, r: &str, expires: &str) -> i64 {
        s.wpaper_hold(
            Book::Paper,
            &NewWebullOrder {
                preview_ref: r,
                client_order_id: &format!("jz-wb-{r}"),
                account_id: "SBXCASH0001",
                symbol: "SPY",
                side: "buy",
                order_type: "limit",
                qty: "2",
                limit_price: Some("500.00"),
                ref_price: None,
                created_at: "2026-12-04T15:00:00.000Z",
                expires_at: expires,
                session: "regular",
            },
        )
        .unwrap()
    }

    const LONG_AGO: &str = "2000-01-01T00:00:00.000Z";

    #[test]
    fn a_sending_order_older_than_a_day_order_can_last_is_stale_not_working() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("station.db");
        let s = Store::open(&path).unwrap();
        s.wpaper_hold(
            Book::Paper,
            &NewWebullOrder {
                preview_ref: "r2",
                client_order_id: "jz-wb-r2",
                account_id: "SBXCASH0001",
                symbol: "SOFI",
                side: "buy",
                order_type: "limit",
                qty: "10",
                limit_price: Some("9.50"),
                ref_price: None,
                created_at: "2026-12-07T22:00:00.000Z",
                expires_at: "2099-01-01T00:00:00.000Z",
                session: "extended",
            },
        )
        .unwrap();
        s.wpaper_take(Book::Paper, "r2", "2026-12-07T22:00:30.000Z")
            .unwrap();
        let cut = "2026-12-07T22:10:00.000Z";
        assert!(outside_session_working(&path, cut).unwrap().is_empty());
        assert_eq!(
            outside_session_stale(&path, cut).unwrap(),
            vec!["Webull paper jz-wb-r2 extended sending".to_string()]
        );
        let cut = "2026-12-07T00:00:00.000Z";
        assert_eq!(outside_session_working(&path, cut).unwrap().len(), 1);
        assert!(outside_session_stale(&path, cut).unwrap().is_empty());
    }

    #[test]
    fn a_finished_outside_session_order_stops_counting_as_working() {
        for (state, working) in [
            (Some("FILLED"), false),
            (Some("CANCELLED"), false),
            (Some("FAILED"), false),
            (Some("SUBMITTED"), true),
            (Some("PARTIAL_FILLED"), true),
            (Some("unknown: EXPIRED"), true),
            (None, true),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("station.db");
            let s = Store::open(&path).unwrap();
            let id = s
                .wpaper_hold(
                    Book::Paper,
                    &NewWebullOrder {
                        preview_ref: "r2",
                        client_order_id: "jz-wb-r2",
                        account_id: "SBXCASH0001",
                        symbol: "SOFI",
                        side: "buy",
                        order_type: "limit",
                        qty: "10",
                        limit_price: Some("9.50"),
                        ref_price: None,
                        created_at: "2026-12-07T22:00:00.000Z",
                        expires_at: "2099-01-01T00:00:00.000Z",
                        session: "extended",
                    },
                )
                .unwrap();
            s.wpaper_take(Book::Paper, "r2", "2026-12-07T22:00:30.000Z")
                .unwrap();
            s.wpaper_answer(
                Book::Paper,
                id,
                &WebullAnswer {
                    status: "sent",
                    webull_id: Some("w1"),
                    state,
                    filled_qty: None,
                    filled_avg_price: None,
                    answer: "",
                },
                "2026-12-07T22:00:31.000Z",
            )
            .unwrap();
            assert_eq!(
                !outside_session_working(&path, LONG_AGO).unwrap().is_empty(),
                working,
                "{state:?}"
            );
        }
    }

    #[test]
    fn an_order_held_for_after_hours_counts_as_working_once_it_is_sending() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("station.db");
        let s = Store::open(&path).unwrap();
        held(&s, "r1", "2099-01-01T00:00:00.000Z");
        s.wpaper_hold(
            Book::Paper,
            &NewWebullOrder {
                preview_ref: "r2",
                client_order_id: "jz-wb-r2",
                account_id: "SBXCASH0001",
                symbol: "SOFI",
                side: "buy",
                order_type: "limit",
                qty: "10",
                limit_price: Some("9.50"),
                ref_price: None,
                created_at: "2026-12-07T22:00:00.000Z",
                expires_at: "2099-01-01T00:00:00.000Z",
                session: "extended",
            },
        )
        .unwrap();
        assert!(outside_session_working(&path, LONG_AGO).unwrap().is_empty());
        s.wpaper_take(Book::Paper, "r1", "2026-12-07T22:00:30.000Z")
            .unwrap();
        s.wpaper_take(Book::Paper, "r2", "2026-12-07T22:00:30.000Z")
            .unwrap();
        assert_eq!(
            outside_session_working(&path, LONG_AGO).unwrap(),
            vec!["Webull paper jz-wb-r2 extended sending".to_string()]
        );
    }

    #[test]
    fn a_preview_is_taken_to_sending_once_and_only_in_its_time() {
        let s = Store::open_in_memory().unwrap();
        let id = held(&s, "r1", "2026-12-04T15:02:00.000Z");
        held(&s, "r2", "2026-12-04T15:02:00.000Z");
        let at = "2026-12-04T15:01:00.000Z";
        let Taken::Sending(r) = s.wpaper_take(Book::Paper, "r1", at).unwrap() else {
            panic!("not taken");
        };
        assert_eq!((r.id, r.status.as_str()), (id, "sending"));
        assert_eq!(r.account_id, "SBXCASH0001");
        assert_eq!(r.sending_at.as_deref(), Some(at));
        assert_eq!(r.limit_price.as_deref(), Some("500.00"));
        assert_eq!(
            s.wpaper_take(Book::Paper, "r1", at).unwrap(),
            Taken::Spent("sending".into())
        );
        assert_eq!(
            s.wpaper_take(Book::Paper, "nope", at).unwrap(),
            Taken::Unknown
        );
        assert_eq!(
            s.wpaper_take_within(Book::Paper, "r2", at, |_| false, None, None)
                .unwrap(),
            Taken::Off
        );
        assert_eq!(
            s.wpaper_take(Book::Paper, "r2", "2026-12-04T15:02:00.000Z")
                .unwrap(),
            Taken::Expired
        );
        assert_eq!(
            s.wpaper_row(Book::Paper, id).unwrap().unwrap().status,
            "sending"
        );
        assert_eq!(s.wpaper_held(Book::Paper, at).unwrap().len(), 1);
    }

    #[test]
    fn rows_left_sending_become_unclear_at_start() {
        let s = Store::open_in_memory().unwrap();
        let id = held(&s, "r1", "2026-12-04T15:02:00.000Z");
        held(&s, "r2", "2026-12-04T15:02:00.000Z");
        s.wpaper_take(Book::Paper, "r1", "2026-12-04T15:01:00.000Z")
            .unwrap();
        let left = s
            .wpaper_stopped_mid_send(Book::Paper, "stopped mid-send", "2026-12-04T16:00:00.000Z")
            .unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].id, id);
        let r = s.wpaper_row(Book::Paper, id).unwrap().unwrap();
        assert_eq!(r.status, "unclear");
        assert!(s.wpaper_with(Book::Paper, "sending").unwrap().is_empty());
        assert_eq!(s.wpaper_with(Book::Paper, "previewed").unwrap().len(), 1);
    }

    #[test]
    fn an_answer_and_a_read_are_kept() {
        let s = Store::open_in_memory().unwrap();
        let id = held(&s, "r1", "2026-12-04T15:02:00.000Z");
        s.wpaper_take(Book::Paper, "r1", "2026-12-04T15:01:00.000Z")
            .unwrap();
        s.wpaper_answer(
            Book::Paper,
            id,
            &WebullAnswer {
                status: "sent",
                webull_id: None,
                state: Some("accepted by Webull's gateway"),
                filled_qty: Some("0"),
                filled_avg_price: None,
                answer: "accepted by Webull's gateway",
            },
            "2026-12-04T15:01:01.000Z",
        )
        .unwrap();
        s.wpaper_read(
            Book::Paper,
            id,
            Some("900001"),
            "FILLED",
            "2",
            Some("499.5"),
            "2026-12-04T15:01:11.000Z",
        )
        .unwrap();
        s.wpaper_cancel_asked(Book::Paper, id, "2026-12-04T15:01:12.000Z")
            .unwrap();
        let r = s.wpaper_row(Book::Paper, id).unwrap().unwrap();
        assert_eq!(r.webull_id.as_deref(), Some("900001"));
        assert_eq!(r.state.as_deref(), Some("FILLED"));
        assert_eq!(r.filled_qty.as_deref(), Some("2"));
        assert_eq!(r.filled_avg_price.as_deref(), Some("499.5"));
        assert!(r.cancel_asked_at.is_some());
        assert_eq!(s.wpaper_recent(Book::Paper, 10).unwrap().len(), 1);
    }

    #[test]
    fn the_switch_is_off_with_no_row_and_kept_with_a_change_row() {
        let s = Store::open_in_memory().unwrap();
        assert_eq!(s.wpaper_trading(Book::Paper).unwrap(), None);
        s.set_wpaper_trading(
            Book::Paper,
            true,
            "screen",
            "2026-12-04T15:00:00.000Z",
            "sig",
        )
        .unwrap();
        let (on, by, _, sig) = s.wpaper_trading(Book::Paper).unwrap().unwrap();
        assert!(on);
        assert_eq!((by.as_str(), sig.as_str()), ("screen", "sig"));
    }

    #[test]
    fn migration_33_creates_only_its_own_tables() {
        let sql = crate::MIGRATIONS.iter().find(|(v, _)| *v == 33).unwrap().1;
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
                st.starts_with("CREATE TABLE IF NOT EXISTS webull_")
                    || st.starts_with("CREATE INDEX IF NOT EXISTS webull_"),
                "{st}"
            );
        }
    }

    #[test]
    fn migration_50_keeps_every_webull_order_row_and_takes_ended() {
        crate::status_migration_keeps(
            50,
            "INSERT INTO webull_orders (id, preview_ref, client_order_id, account_id, symbol, side, order_type, qty, status, created_at, expires_at, session) \
             VALUES (3, 'c', 'cc', 'A', 'X', 'sell', 'market', '2', 'unclear', 't', 't', 'overnight');
             INSERT INTO webull_live_orders (id, preview_ref, client_order_id, account_id, symbol, side, order_type, qty, status, created_at, expires_at, session, armed_until) \
             VALUES (4, 'd', 'cd', 'A', 'X', 'sell', 'limit', '2', 'not_sent', 't', 't', 'extended', 'y');",
            &["webull_orders", "webull_live_orders"],
        );
    }

    #[test]
    fn migration_54_keeps_every_webull_row_and_an_old_row_reads_as_a_stock() {
        let (_d, s) = crate::status_migration_keeps(
            54,
            "INSERT INTO webull_orders (id, preview_ref, client_order_id, account_id, symbol, side, order_type, qty, status, created_at, expires_at, session) \
             VALUES (3, 'c', 'cc', 'A', 'X', 'sell', 'market', '2', 'unclear', 't', 't', 'overnight');
             INSERT INTO webull_live_orders (id, preview_ref, client_order_id, account_id, symbol, side, order_type, qty, status, created_at, expires_at, session, armed_until) \
             VALUES (4, 'd', 'cd', 'A', 'X', 'sell', 'limit', '2', 'not_sent', 't', 't', 'extended', 'y');",
            &["webull_orders", "webull_live_orders"],
        );
        for (book, id) in [(Book::Paper, 3), (Book::Live, 4)] {
            assert_eq!(
                s.wpaper_row(book, id).unwrap().unwrap().asset,
                OrderAsset::Stock
            );
        }
        let c = s.conn();
        for t in ["webull_orders", "webull_live_orders"] {
            c.execute(&format!("UPDATE {t} SET asset = 'crypto'"), [])
                .unwrap();
            assert!(
                c.execute(&format!("UPDATE {t} SET asset = 'coin'"), [])
                    .is_err()
            );
        }
        drop(c);
        for (book, id) in [(Book::Paper, 3), (Book::Live, 4)] {
            let r = s.wpaper_row(book, id).unwrap().unwrap();
            assert_eq!(r.asset, OrderAsset::Crypto);
            assert!(!serde_json::to_string(&r).unwrap().contains("crypto"));
        }
        assert!(s.wpaper_row(Book::Paper, 4).unwrap().is_none());
        assert!(s.wpaper_row(Book::Live, 3).unwrap().is_none());
    }

    #[test]
    fn a_new_webull_row_is_a_stock_row() {
        let s = Store::open_in_memory().unwrap();
        for book in [Book::Paper, Book::Live] {
            let id = s
                .wpaper_hold(
                    book,
                    &NewWebullOrder {
                        preview_ref: "r1",
                        client_order_id: "c1",
                        account_id: "A1",
                        symbol: "BTCUSD",
                        side: "buy",
                        order_type: "limit",
                        qty: "1",
                        limit_price: Some("10"),
                        ref_price: None,
                        created_at: "2026-12-13T00:00:00Z",
                        expires_at: "2026-12-13T00:01:00Z",
                        session: "regular",
                    },
                )
                .unwrap();
            assert_eq!(
                s.wpaper_row(book, id).unwrap().unwrap().asset,
                OrderAsset::Stock
            );
        }
    }

    #[test]
    fn migration_42_creates_only_its_own_tables() {
        let sql = crate::MIGRATIONS.iter().find(|(v, _)| *v == 42).unwrap().1;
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
                st.starts_with("CREATE TABLE IF NOT EXISTS webull_live_")
                    || st.starts_with("CREATE INDEX IF NOT EXISTS webull_live_"),
                "{st}"
            );
        }
    }

    fn live_held(s: &Store, r: &str, expires: &str) -> i64 {
        s.wpaper_hold(
            Book::Live,
            &NewWebullOrder {
                preview_ref: r,
                client_order_id: &format!("jz-wl-{r}"),
                account_id: "LIVE0001",
                symbol: "SPY",
                side: "buy",
                order_type: "limit",
                qty: "1",
                limit_price: Some("500.00"),
                ref_price: None,
                created_at: "2026-12-04T15:00:00.000Z",
                expires_at: expires,
                session: "regular",
            },
        )
        .unwrap()
    }

    #[test]
    fn a_hold_and_an_arm_read_the_switch_in_their_own_transaction() {
        let s = Store::open_in_memory().unwrap();
        let new = NewWebullOrder {
            preview_ref: "l1",
            client_order_id: "jz-wl-l1",
            account_id: "LIVE0001",
            symbol: "SPY",
            side: "buy",
            order_type: "limit",
            qty: "1",
            limit_price: Some("500.00"),
            ref_price: None,
            created_at: "2026-12-04T15:00:00.000Z",
            expires_at: "2026-12-04T15:02:00.000Z",
            session: "regular",
        };
        let seen = std::cell::Cell::new(0);
        let off = |_: SwitchRow| {
            seen.set(seen.get() + 1);
            false
        };
        let hold = |on_ok: &dyn Fn(SwitchRow) -> bool| {
            s.wpaper_hold_asset_while(Book::Live, &new, OrderAsset::Stock, None, on_ok, None)
                .unwrap()
        };
        assert_eq!(hold(&off), None);
        assert_eq!(s.wpaper_status(Book::Live, "l1").unwrap(), None);
        assert!(hold(&|_| true).is_some());
        let at = "2026-12-04T15:00:10.000Z";
        let until = "2026-12-04T15:01:10.000Z";
        assert_eq!(
            s.wpaper_arm_gated(Book::Live, "l1", at, until, off, None)
                .unwrap(),
            None
        );
        assert_eq!(seen.get(), 2);
        assert_eq!(
            s.wpaper_take(Book::Live, "l1", at).unwrap(),
            Taken::NotArmed,
            "an arm read as off arms nothing"
        );
        assert_eq!(
            s.wpaper_arm_gated(Book::Live, "l1", at, until, |_| true, None)
                .unwrap(),
            Some(true)
        );
        assert!(matches!(
            s.wpaper_take(Book::Live, "l1", at).unwrap(),
            Taken::Sending(_)
        ));
        assert_eq!(
            s.wpaper_status(Book::Live, "l1").unwrap().unwrap().0,
            "sending"
        );
    }

    #[test]
    fn a_live_take_reads_the_limit_in_its_own_transaction() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(&dir.path().join("station.db")).unwrap();
        let genuine = |_: i64, _: &str, _: &str| true;
        let at = "2026-12-04T15:01:00.000Z";
        let id = live_held(&s, "l1", "2026-12-04T15:02:00.000Z");
        assert!(
            s.wpaper_arm(Book::Live, "l1", at, "2026-12-04T15:01:50.000Z")
                .unwrap()
        );
        assert!(
            s.wlive_lower_cap(400, ("Jeszie", at, "sig"), &genuine)
                .unwrap()
        );
        let under = |cap: i64| 500 <= cap;
        assert_eq!(
            s.wpaper_take_within(
                Book::Live,
                "l1",
                at,
                |_| true,
                Some((&genuine, &under)),
                None
            )
            .unwrap(),
            Taken::OverLimit(400)
        );
        assert_eq!(
            s.wpaper_row(Book::Live, id).unwrap().unwrap().status,
            "previewed"
        );
        let under = |cap: i64| 400 <= cap;
        assert!(matches!(
            s.wpaper_take_within(
                Book::Live,
                "l1",
                at,
                |_| true,
                Some((&genuine, &under)),
                None
            )
            .unwrap(),
            Taken::Sending(_)
        ));
    }

    #[test]
    fn a_live_preview_is_taken_only_inside_its_confirm_and_never_seen_by_paper() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(&dir.path().join("station.db")).unwrap();
        let id = live_held(&s, "l1", "2026-12-04T15:02:00.000Z");
        let at = "2026-12-04T15:01:00.000Z";
        assert_eq!(
            s.wpaper_take(Book::Live, "l1", at).unwrap(),
            Taken::NotArmed
        );
        assert_eq!(
            s.wpaper_take(Book::Paper, "l1", at).unwrap(),
            Taken::Unknown
        );
        assert!(
            !s.wpaper_arm(Book::Paper, "l1", at, "2026-12-04T15:01:30.000Z")
                .unwrap()
        );
        assert!(
            s.wpaper_arm(Book::Live, "l1", at, "2026-12-04T15:01:30.000Z")
                .unwrap()
        );
        assert_eq!(
            s.wpaper_take(Book::Live, "l1", "2026-12-04T15:01:40.000Z")
                .unwrap(),
            Taken::NotArmed
        );
        assert!(
            s.wpaper_arm(Book::Live, "l1", at, "2026-12-04T15:01:50.000Z")
                .unwrap()
        );
        assert!(matches!(
            s.wpaper_take(Book::Live, "l1", "2026-12-04T15:01:45.000Z")
                .unwrap(),
            Taken::Sending(_)
        ));
        assert_eq!(
            s.wpaper_row(Book::Live, id).unwrap().unwrap().status,
            "sending"
        );
        assert!(s.wpaper_recent(Book::Paper, 10).unwrap().is_empty());
        assert!(s.wpaper_with(Book::Paper, "sending").unwrap().is_empty());
        s.set_wpaper_trading(Book::Paper, true, "screen", at, "sig")
            .unwrap();
        assert_eq!(s.wpaper_trading(Book::Live).unwrap(), None);
    }

    #[test]
    fn the_live_limit_reads_500_unless_genuinely_signed_and_raises_only_by_its_own_call() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(&dir.path().join("station.db")).unwrap();
        let yes = |_: i64, _: &str, sig: &str| sig == "good";
        let no = |_: i64, _: &str, _: &str| false;
        assert_eq!(s.wlive_cap(&yes).unwrap(), LIVE_CAP_DEFAULT);
        assert!(
            !s.wlive_lower_cap(900, ("screen", "t1", "good"), &yes)
                .unwrap()
        );
        assert!(
            s.wlive_raise_cap(900, LIVE_CAP_DEFAULT, ("screen", "t1", "good"), &yes)
                .unwrap()
        );
        assert_eq!(s.wlive_cap(&yes).unwrap(), 900);
        assert_eq!(s.wlive_cap(&no).unwrap(), LIVE_CAP_DEFAULT);
        assert!(
            !s.wlive_raise_cap(800, 900, ("screen", "t2", "good"), &yes)
                .unwrap()
        );
        assert!(
            s.wlive_lower_cap(200, ("screen", "t3", "good"), &yes)
                .unwrap()
        );
        assert_eq!(s.wlive_cap(&yes).unwrap(), 200);
        assert!(
            !s.wlive_lower_cap(0, ("screen", "t4", "good"), &yes)
                .unwrap()
        );
        let (on, ..) = s.wpaper_trading(Book::Live).unwrap().unwrap();
        assert!(!on);
    }

    #[test]
    fn a_raise_confirmed_on_a_limit_since_lowered_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(&dir.path().join("station.db")).unwrap();
        let yes = |_: i64, _: &str, sig: &str| sig == "good";
        assert_eq!(LIVE_CAP_DEFAULT, 500);
        assert!(
            s.wlive_lower_cap(100, ("screen", "t1", "good"), &yes)
                .unwrap()
        );
        assert!(
            !s.wlive_raise_cap(2000, 500, ("screen", "t2", "good"), &yes)
                .unwrap()
        );
        assert_eq!(s.wlive_cap(&yes).unwrap(), 100);
        assert!(
            s.wlive_raise_cap(2000, 100, ("screen", "t3", "good"), &yes)
                .unwrap()
        );
        assert_eq!(s.wlive_cap(&yes).unwrap(), 2000);
    }

    #[test]
    fn the_token_record_keeps_no_token_and_says_each_change_once() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(&dir.path().join("station.db")).unwrap();
        assert_eq!(s.wlive_token().unwrap(), None);
        let mut t = TokenRecord {
            token_sha: "aa".repeat(32),
            status: "PENDING".into(),
            expires_at_ms: 1,
            created_at: "t0".into(),
            checked_at: "t0".into(),
            sig: "s".into(),
        };
        s.set_wlive_token(&t, "screen").unwrap();
        t.checked_at = "t1".into();
        s.set_wlive_token(&t, "screen").unwrap();
        t.status = "NORMAL".into();
        s.set_wlive_token(&t, "screen").unwrap();
        assert_eq!(s.wlive_token().unwrap().unwrap().status, "NORMAL");
        let n: i64 = s
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM changes WHERE what = 'webull_live_token'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 2);
        s.forget_wlive_token("screen").unwrap();
        assert_eq!(s.wlive_token().unwrap(), None);
    }

    #[test]
    fn a_crypto_row_is_held_armed_and_taken_only_under_its_own_switch() {
        let s = Store::open_in_memory().unwrap();
        let new = |r: &'static str| NewWebullOrder {
            preview_ref: r,
            client_order_id: r,
            account_id: "CRYPTO01",
            symbol: "BTCUSD",
            side: "buy",
            order_type: "limit",
            qty: "0.001",
            limit_price: Some("50000"),
            ref_price: None,
            created_at: "2026-12-04T15:00:00.000Z",
            expires_at: "2026-12-04T15:02:00.000Z",
            session: "regular",
        };
        let crypto_on: CryptoGate = &|r| r.is_some_and(|r| r.0);
        let held = |r, gate| {
            s.wpaper_hold_asset_while(
                Book::Live,
                &new(r),
                OrderAsset::Crypto,
                None,
                |_| true,
                gate,
            )
            .unwrap()
        };
        assert_eq!(held("c0", None), None, "no gate: off");
        assert_eq!(held("c0", Some(crypto_on)), None, "no switch row: off");
        s.set_crypto_trading(CryptoTicket::Webull, true, true, "screen", "t", "sig")
            .unwrap();
        assert!(held("c1", Some(crypto_on)).is_some());
        assert_eq!(
            s.wpaper_ref(Book::Live, "c1").unwrap().unwrap().asset,
            OrderAsset::Crypto
        );
        // A stock order never asks the crypto switch.
        let stock = s
            .wpaper_hold_asset_while(
                Book::Live,
                &new("s1"),
                OrderAsset::Stock,
                None,
                |_| true,
                None,
            )
            .unwrap();
        assert!(stock.is_some());
        assert_eq!(
            s.wpaper_ref(Book::Live, "s1").unwrap().unwrap().asset,
            OrderAsset::Stock
        );
        let (at, until) = ("2026-12-04T15:00:10.000Z", "2026-12-04T15:01:10.000Z");
        assert_eq!(
            s.wpaper_arm_gated(Book::Live, "c1", at, until, |_| true, None)
                .unwrap(),
            None,
            "the old arm never arms a crypto row"
        );
        let off: CryptoGate = &|_| false;
        assert_eq!(
            s.wpaper_arm_gated(Book::Live, "c1", at, until, |_| true, Some(off))
                .unwrap(),
            None
        );
        assert_eq!(
            s.wpaper_arm_gated(Book::Live, "c1", at, until, |_| true, Some(crypto_on))
                .unwrap(),
            Some(true)
        );
        assert_eq!(
            s.wpaper_take_within(Book::Live, "c1", at, |_| true, None, Some(off))
                .unwrap(),
            Taken::Off
        );
        assert_eq!(
            s.wpaper_take(Book::Live, "c1", at).unwrap(),
            Taken::Off,
            "the old take never takes a crypto row"
        );
        assert!(matches!(
            s.wpaper_take_within(Book::Live, "c1", at, |_| true, None, Some(crypto_on))
                .unwrap(),
            Taken::Sending(_)
        ));
    }

    // Order rules A5 and B1's crypto note: a coin sale is held, armed and taken with its crypto
    // switch off or never set; the ticket's own switch still stops it.
    #[test]
    fn a_crypto_sale_is_held_armed_and_taken_with_its_switch_off() {
        let s = Store::open_in_memory().unwrap();
        let new = |r: &'static str, side: &'static str| NewWebullOrder {
            preview_ref: r,
            client_order_id: r,
            account_id: "CRYPTO01",
            symbol: "BTCUSD",
            side,
            order_type: "limit",
            qty: "0.001",
            limit_price: Some("50000"),
            ref_price: None,
            created_at: "2026-12-04T15:00:00.000Z",
            expires_at: "2026-12-04T15:02:00.000Z",
            session: "regular",
        };
        let off: CryptoGate = &|_| false;
        let (at, until) = ("2026-12-04T15:00:10.000Z", "2026-12-04T15:01:10.000Z");
        for book in [Book::Paper, Book::Live] {
            let hold = |r, side, on: bool, gate| {
                s.wpaper_hold_asset_while(
                    book,
                    &new(r, side),
                    OrderAsset::Crypto,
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
                .wpaper_arm_gated(book, "x1", at, until, |_| true, Some(off))
                .unwrap();
            assert_eq!(armed, Some(book == Book::Live), "{book:?}");
            assert_eq!(
                s.wpaper_take_within(book, "x1", at, |_| false, None, Some(off))
                    .unwrap(),
                Taken::Off,
                "the ticket's switch still stops a sale"
            );
            assert!(matches!(
                s.wpaper_take_within(book, "x1", at, |_| true, None, Some(off))
                    .unwrap(),
                Taken::Sending(_)
            ));
        }
    }
}
