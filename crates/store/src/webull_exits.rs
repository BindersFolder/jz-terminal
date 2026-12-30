//! What only Webull has of the stops and targets the server watches: its tables, and the two moves
//! that write an order of its own beside the exit's row. The rest is `crate::exits`. A row's
//! account key is the account id its order rows keep.

use anyhow::Result;
use rusqlite::TransactionBehavior;

use crate::Store;
use crate::asset::OrderAsset;
use crate::crypto::CryptoGate;
use crate::exits::{ExitNo, ExitPricer, ExitRow, ExitSelling, ExitSwitch, ExitTaken};
use crate::exits::{Exits, Tables};
use crate::webull::{
    Book, CapCheck, NewWebullOrder, Taken, WebullOrderRow, exit_sale_in, take_within_in,
};

const TABLES: Tables = Tables {
    exits: "webull_exits",
    buys: "webull_exit_buys",
    sales: "webull_exit_sales",
    others: "webull_exit_others",
    plans: "webull_exit_plans",
    live: "webull_exit_live",
    orders: |book| Book::from(book).orders(),
    done: &["FILLED", "CANCELLED", "FAILED"],
    replaced: None,
    parts_stay: true,
};

impl From<crate::exits::Book> for Book {
    fn from(b: crate::exits::Book) -> Self {
        match b {
            crate::exits::Book::Paper => Book::Paper,
            crate::exits::Book::Live => Book::Live,
        }
    }
}

impl From<Book> for crate::exits::Book {
    fn from(b: Book) -> Self {
        match b {
            Book::Paper => crate::exits::Book::Paper,
            Book::Live => crate::exits::Book::Live,
        }
    }
}

/// What the Send of a buy came to. Only `Started`, and `Plain(Taken::Sending)`, changed anything.
#[derive(Debug, Clone, PartialEq)]
pub enum ExitStart {
    /// No plan was kept with this Preview, or the take itself was refused; what
    /// `wpaper_take_within` answers.
    Plain(Taken),
    /// The buy's order row, now sending, and the exit's.
    Started(Box<WebullOrderRow>, Box<ExitRow>),
    /// The plan can no longer go as it was shown.
    Not(ExitNo),
}

impl Store {
    /// Webull's stops and targets.
    pub fn wpaper_exits(&self) -> Exits<'_> {
        Exits::of(self, &TABLES)
    }

    /// The Send of a buy: `wpaper_take_within`, and in the same transaction the row of the plan
    /// kept with this Preview, started as waiting or joined. With no plan kept it is exactly that
    /// take. When the plan can no longer go as shown, nothing at all is taken.
    /// `exits_on` reads the LIVE switch and is asked only for LIVE.
    #[allow(clippy::too_many_arguments)]
    pub fn wpaper_exit_take(
        &self,
        book: Book,
        preview_ref: &str,
        now: &str,
        on_ok: impl FnOnce(Option<(bool, String, String, String)>) -> bool,
        limit: Option<(CapCheck, &dyn Fn(i64) -> bool)>,
        crypto: Option<CryptoGate>,
        exits_on: impl FnOnce(ExitSwitch) -> bool,
        pricer: ExitPricer,
    ) -> Result<ExitStart> {
        let mut c = self.conn();
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let order = match take_within_in(&tx, book, preview_ref, now, on_ok, limit, crypto)? {
            Taken::Sending(r) => r,
            no => return Ok(ExitStart::Plain(no)),
        };
        let buy = ExitTaken {
            preview_ref,
            client_order_id: &order.client_order_id,
            symbol: &order.symbol,
            account_key: Some(&order.account_id),
            buys_stock: order.side == "buy" && order.asset == OrderAsset::Stock,
        };
        let exits = self.wpaper_exits();
        let row = match exits.exit_take_in(&tx, book.into(), &buy, now, exits_on, pricer)? {
            Some(Ok(row)) => row,
            Some(Err(no)) => return Ok(ExitStart::Not(no)),
            None => {
                tx.commit()?;
                return Ok(ExitStart::Plain(Taken::Sending(order)));
            }
        };
        tx.commit()?;
        Ok(ExitStart::Started(order, row))
    }

    /// `Exits::exit_sale`, with Webull's order row. An order in another account than the stop's
    /// is an error, and nothing is kept.
    pub fn wpaper_exit_sale(
        &self,
        id: i64,
        version: i64,
        o: &NewWebullOrder,
        now: &str,
        exits_on: impl FnOnce(ExitSwitch) -> bool,
    ) -> Result<std::result::Result<WebullOrderRow, String>> {
        let sale = ExitSelling {
            client_order_id: o.client_order_id,
            symbol: o.symbol,
            qty: (o.side == "sell").then_some(o.qty),
            limit_price: o.limit_price,
        };
        self.wpaper_exits()
            .exit_sale(id, version, &sale, now, exits_on, |tx, row| {
                anyhow::ensure!(
                    o.account_id == row.account_key,
                    "the sale is not in the stop's account"
                );
                exit_sale_in(tx, row.book.into(), o, now)
            })
    }
}

#[cfg(test)]
mod tests {
    use rusqlite::Connection;

    use super::*;
    use crate::MIGRATIONS;
    use crate::exits::*;
    use crate::webull::{Book, WebullAnswer};

    const CASH: &str = "SBXCASH0001";
    const MARGIN: &str = "SBXMRGN0002";
    const BOTH: [Book; 2] = [Book::Paper, Book::Live];

    fn t(secs: u32) -> String {
        format!("2026-12-23T15:{:02}:{:02}.000Z", secs / 60, secs % 60)
    }

    fn plan(stop: &str) -> ExitPlan {
        ExitPlan {
            stop: Some(ExitLeg {
                kind: "price".into(),
                value: stop.into(),
            }),
            target: None,
            sale: "market".into(),
            no_lower: None,
            floor_pct: 10,
        }
    }

    fn pricer(
        p: &ExitPlan,
        _entry: Option<&str>,
        _high: Option<&str>,
    ) -> std::result::Result<ExitPrices, String> {
        Ok(ExitPrices {
            stop: p.stop.as_ref().map(|l| l.value.clone()),
            target: None,
            floor: None,
        })
    }

    fn order<'a>(r: &'a str, account: &'a str, side: &'a str, qty: &'a str) -> NewWebullOrder<'a> {
        NewWebullOrder {
            preview_ref: r,
            client_order_id: r,
            account_id: account,
            symbol: "AMD",
            side,
            order_type: "limit",
            qty,
            limit_price: Some("10.00"),
            ref_price: None,
            created_at: "2026-12-23T15:00:00.000Z",
            expires_at: "2026-12-23T15:50:00.000Z",
            session: "regular",
        }
    }

    fn keep(s: &Store, book: Book, r: &str, account: &str, p: &ExitPlan, joins: Option<&ExitRow>) {
        s.wpaper_exits()
            .exit_keep(&ExitAsk {
                preview_ref: r,
                book: book.into(),
                account_key: account,
                symbol: "AMD",
                plan: p,
                about: "10.00",
                protect_qty: None,
                joins,
                created_at: &t(0),
                expires_at: &t(3000),
            })
            .unwrap();
    }

    fn hold(s: &Store, book: Book, r: &str, account: &str, side: &str, qty: &str) {
        s.wpaper_hold(book, &order(r, account, side, qty)).unwrap();
        s.wpaper_arm(book, r, &t(0), &t(3000)).unwrap();
    }

    fn take(s: &Store, book: Book, r: &str, live_on: bool) -> ExitStart {
        let on = |_: ExitSwitch| live_on;
        s.wpaper_exit_take(book, r, &t(1), |_| true, None, None, on, &pricer)
            .unwrap()
    }

    fn started(x: ExitStart) -> ExitRow {
        match x {
            ExitStart::Started(_, row) => *row,
            x => panic!("{x:?}"),
        }
    }

    fn buy(
        s: &Store,
        book: Book,
        r: &str,
        account: &str,
        qty: &str,
        joins: Option<&ExitRow>,
    ) -> ExitRow {
        keep(s, book, r, account, &plan("9"), joins);
        hold(s, book, r, account, "buy", qty);
        started(take(s, book, r, true))
    }

    fn says(s: &Store, book: Book, r: &str, status: &str, state: Option<&str>, filled: &str) {
        let id = s.wpaper_by_client(book, r).unwrap().unwrap().id;
        let a = WebullAnswer {
            status,
            state,
            filled_qty: Some(filled),
            filled_avg_price: (filled != "0").then_some("10"),
            ..WebullAnswer::default()
        };
        s.wpaper_answer(book, id, &a, &t(2)).unwrap();
    }

    fn follow(s: &Store, id: i64) -> ExitRow {
        let row = s.wpaper_exits().exit_follow(id, &pricer, &t(3)).unwrap();
        row.unwrap()
    }

    fn on(s: &Store, book: Book, r: &str, account: &str, qty: &str) -> ExitRow {
        let id = buy(s, book, r, account, qty, None).id;
        says(s, book, r, "sent", Some("FILLED"), qty);
        let row = follow(s, id);
        assert_eq!((row.status, row.qty.as_str()), (ExitStatus::On, qty));
        row
    }

    fn fire(s: &Store, row: &ExitRow) -> ExitRow {
        let st = s.wpaper_exits();
        match st
            .exit_fire(row.id, row.version, ExitSide::Stop, "", &t(4), |_| true)
            .unwrap()
        {
            ExitMoved::Done(r) => *r,
            m => panic!("{m:?}"),
        }
    }

    fn status_of(s: &Store, book: Book, r: &str) -> String {
        s.wpaper_status(book, r).unwrap().unwrap().0
    }

    type Made = std::collections::BTreeMap<String, Option<String>>;

    fn made(c: &Connection) -> Made {
        c.prepare("SELECT name, sql FROM sqlite_master WHERE name NOT LIKE 'sqlite_%'")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    #[test]
    fn migration_63_adds_alpacas_tables_under_names_of_their_own_and_no_other() {
        let c = Connection::open_in_memory().unwrap();
        for (_, sql) in MIGRATIONS.iter().filter(|(v, _)| *v < 63) {
            c.execute_batch(sql).unwrap();
        }
        let before = made(&c);
        let sql = MIGRATIONS.iter().find(|(v, _)| *v == 63).unwrap().1;
        c.execute_batch(sql).unwrap();
        c.execute_batch(sql).unwrap();
        let (new, old): (Made, Made) = made(&c)
            .into_iter()
            .partition(|(n, _)| n.starts_with("webull_exit"));
        assert_eq!(old, before);
        let alpacas: Made = before
            .into_iter()
            .filter(|(n, _)| n.starts_with("alpaca_exit") && n != "alpaca_exit_preset")
            .map(|(n, sql)| {
                let own = |t: String| t.replace("alpaca_exit", "webull_exit");
                (own(n), sql.map(own))
            })
            .collect();
        assert_eq!(new, alpacas);
        assert_eq!(new.len(), 9);
    }

    #[test]
    fn a_send_starts_its_stop_in_the_take_itself_or_takes_nothing() {
        for book in BOTH {
            let s = Store::open_in_memory().unwrap();
            let row = buy(&s, book, "b1", CASH, "100", None);
            assert_eq!(row.status, ExitStatus::Waiting);
            assert_eq!(row.account_key, CASH);
            assert_eq!(status_of(&s, book, "b1"), "sending");
            let rows = s.wpaper_exits().exit_rows(book.into(), None).unwrap();
            assert_eq!(rows, vec![row.clone()]);
            assert_eq!(
                take(&s, book, "b1", true),
                ExitStart::Plain(Taken::Spent("sending".into()))
            );
            assert!(
                s.apaper_exits()
                    .exit_rows(book.into(), None)
                    .unwrap()
                    .is_empty()
            );

            // The row moved after the Preview: the buy is not taken either.
            let old = plan("8");
            keep(&s, book, "b2", CASH, &old, None);
            hold(&s, book, "b2", CASH, "buy", "5");
            says(&s, book, "b1", "sent", Some("FILLED"), "100");
            let sold = fire(&s, &follow(&s, row.id));
            assert_eq!(
                take(&s, book, "b2", true),
                ExitStart::Not(ExitNo::Busy(Box::new(sold)))
            );
            assert_eq!(status_of(&s, book, "b2"), "previewed");
        }
    }

    #[test]
    fn a_send_with_no_plan_is_the_ordinary_take() {
        for book in BOTH {
            let (s, plain) = (
                Store::open_in_memory().unwrap(),
                Store::open_in_memory().unwrap(),
            );
            for s in [&s, &plain] {
                hold(s, book, "b1", CASH, "buy", "5");
            }
            let took = plain
                .wpaper_take_within(book, "b1", &t(1), |_| true, None, None)
                .unwrap();
            assert!(matches!(took, Taken::Sending(_)));
            assert_eq!(take(&s, book, "b1", true), ExitStart::Plain(took));
            assert!(
                s.wpaper_exits()
                    .exit_rows(book.into(), None)
                    .unwrap()
                    .is_empty()
            );
        }
    }

    #[test]
    fn a_take_refused_for_its_own_reasons_starts_no_stop() {
        let s = Store::open_in_memory().unwrap();
        keep(&s, Book::Live, "b1", CASH, &plan("9"), None);
        s.wpaper_hold(Book::Live, &order("b1", CASH, "buy", "5"))
            .unwrap();
        assert_eq!(
            take(&s, Book::Live, "b1", true),
            ExitStart::Plain(Taken::NotArmed)
        );
        s.wpaper_arm(Book::Live, "b1", &t(0), &t(3000)).unwrap();
        let off = s
            .wpaper_exit_take(
                Book::Live,
                "b1",
                &t(1),
                |_| false,
                None,
                None,
                |_| true,
                &pricer,
            )
            .unwrap();
        assert_eq!(off, ExitStart::Plain(Taken::Off));
        // The stops' own switch went off after the Preview.
        assert_eq!(
            take(&s, Book::Live, "b1", false),
            ExitStart::Not(ExitNo::LiveOff)
        );
        assert_eq!(status_of(&s, Book::Live, "b1"), "previewed");
        let live = Book::Live.into();
        assert!(s.wpaper_exits().exit_rows(live, None).unwrap().is_empty());
    }

    #[test]
    fn a_plan_goes_only_with_a_buy_in_the_account_it_was_shown_for() {
        let s = Store::open_in_memory().unwrap();
        keep(&s, Book::Paper, "b1", CASH, &plan("9"), None);
        hold(&s, Book::Paper, "b1", MARGIN, "buy", "5");
        assert_eq!(
            take(&s, Book::Paper, "b1", true),
            ExitStart::Not(ExitNo::Changed)
        );
        assert_eq!(status_of(&s, Book::Paper, "b1"), "previewed");
    }

    #[test]
    fn two_accounts_with_one_stock_have_a_stop_each_and_a_buy_joins_its_own() {
        for book in BOTH {
            let s = Store::open_in_memory().unwrap();
            let cash = on(&s, book, "b1", CASH, "100");
            let margin = on(&s, book, "b2", MARGIN, "7");
            assert_ne!(cash.id, margin.id);

            let joined = buy(&s, book, "b3", MARGIN, "3", Some(&margin));
            assert_eq!((joined.id, joined.buys.len()), (margin.id, 2));
            says(&s, book, "b3", "sent", Some("FILLED"), "3");
            assert_eq!(follow(&s, margin.id).qty, "10");
            assert_eq!(follow(&s, cash.id), cash);

            let st = s.wpaper_exits();
            let open = |key: &str| st.exit_open(book.into(), key, "AMD").unwrap();
            assert_eq!(open(CASH).unwrap().id, cash.id);
            assert_eq!(open(MARGIN).unwrap().id, margin.id);
        }
    }

    #[test]
    fn a_sale_is_written_in_the_stops_own_account_or_not_at_all() {
        for book in BOTH {
            let s = Store::open_in_memory().unwrap();
            let row = fire(&s, &on(&s, book, "b1", CASH, "10.5"));
            let sell = |r: &str, account: &str, side: &str, qty: &str| {
                let o = order(r, account, side, qty);
                s.wpaper_exit_sale(row.id, row.version, &o, &t(5), |_| true)
            };
            assert!(sell("s0", MARGIN, "sell", "10").is_err());
            assert!(sell("s0", CASH, "buy", "10").unwrap().is_err());
            assert!(sell("s0", CASH, "sell", "11").unwrap().is_err());
            assert_eq!(s.wpaper_by_client(book, "s0").unwrap(), None);
            assert!(s.wpaper_exits().exit_sale_of("s0").unwrap().is_none());

            let o = sell("s1", CASH, "sell", "10").unwrap().unwrap();
            assert_eq!(
                (o.status.as_str(), o.account_id.as_str()),
                ("sending", CASH)
            );
            assert_eq!(o.sending_at.as_deref(), Some(t(5).as_str()));
            says(&s, book, "s1", "sent", Some("FILLED"), "10");
            let row = follow(&s, row.id);
            assert_eq!((row.status, row.qty.as_str()), (ExitStatus::Selling, "0.5"));
        }
    }

    #[test]
    fn webulls_own_words_say_when_an_order_is_over() {
        for (state, status) in [
            ("SUBMITTED", ExitStatus::Waiting),
            ("unknown: PENDING", ExitStatus::Waiting),
            ("CANCELLED", ExitStatus::Ended),
            ("FAILED", ExitStatus::Ended),
        ] {
            let s = Store::open_in_memory().unwrap();
            let id = buy(&s, Book::Paper, "b1", CASH, "5", None).id;
            // Taken by Webull first: that is not its last word.
            says(&s, Book::Paper, "b1", "sent", Some("SUBMITTED"), "0");
            assert_eq!(follow(&s, id).status, ExitStatus::Waiting);
            says(&s, Book::Paper, "b1", "sent", Some(state), "0");
            assert_eq!(follow(&s, id).status, status, "{state}");
        }
        let s = Store::open_in_memory().unwrap();
        let id = buy(&s, Book::Paper, "b1", CASH, "5", None).id;
        says(&s, Book::Paper, "b1", "sent", Some("PARTIAL_FILLED"), "2");
        let row = follow(&s, id);
        assert_eq!((row.status, row.qty.as_str()), (ExitStatus::On, "2"));
        assert_eq!(row.buys[0].state, ExitOrderState::Working);
        says(&s, Book::Paper, "b1", "sent", Some("CANCELLED"), "3");
        let row = follow(&s, id);
        assert_eq!((row.status, row.qty.as_str()), (ExitStatus::On, "3"));
        assert_eq!(row.buys[0].state, ExitOrderState::Settled);
    }

    #[test]
    fn a_program_stopped_mid_send_keeps_the_stop_waiting_for_the_answer() {
        let s = Store::open_in_memory().unwrap();
        let id = buy(&s, Book::Paper, "b1", CASH, "5", None).id;
        s.wpaper_stopped_mid_send(Book::Paper, "stopped", &t(2))
            .unwrap();
        assert_eq!(follow(&s, id).status, ExitStatus::Waiting);
        says(&s, Book::Paper, "b1", "sent", Some("FILLED"), "5");
        let row = follow(&s, id);
        assert_eq!((row.status, row.qty.as_str()), (ExitStatus::On, "5"));
    }

    #[test]
    fn only_a_sell_of_shares_still_unanswered_is_let_go() {
        for book in BOTH {
            let s = Store::open_in_memory().unwrap();
            for (r, side) in [("s1", "sell"), ("b1", "buy")] {
                hold(&s, book, r, CASH, side, "5");
                s.wpaper_take(book, r, &t(1)).unwrap();
            }
            let id = |r: &str| s.wpaper_by_client(book, r).unwrap().unwrap().id;
            let let_go = |r: &str| s.wpaper_never_sent(book, id(r), "gone", &t(3)).unwrap();
            assert!(!let_go("s1"), "still sending");
            s.wpaper_stopped_mid_send(book, "stopped", &t(2)).unwrap();
            assert!(!let_go("b1"));
            assert!(let_go("s1"));
            assert!(!let_go("s1"));
            assert_eq!(status_of(&s, book, "s1"), "not_sent");
            assert_eq!(status_of(&s, book, "b1"), "unclear");
        }
    }

    #[test]
    fn each_broker_has_its_own_live_switch_with_a_name_of_its_own() {
        let s = Store::open_in_memory().unwrap();
        let (webull, alpaca) = (s.wpaper_exits(), s.apaper_exits());
        assert_eq!(webull.exit_switch_name(), "webull_exit_live");
        assert_ne!(webull.exit_switch_name(), alpaca.exit_switch_name());
        webull
            .set_exit_switch(true, ("me", &t(1), "signed"), &[], "")
            .unwrap();
        assert!(webull.exit_switch().unwrap().is_some());
        assert_eq!(alpaca.exit_switch().unwrap(), None);
    }
}
