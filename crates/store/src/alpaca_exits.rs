//! What only Alpaca has of the stops and targets the server watches: its tables, and the two moves
//! that write an order of its own beside the exit's row. The rest is `crate::exits`.

use anyhow::Result;
use rusqlite::TransactionBehavior;

use crate::Store;
use crate::alpaca::{
    AlpacaOrderRow, CapCheck, DayTrades, NewAlpacaOrder, Taken, exit_sale_in, take_counted_in,
};
use crate::asset::OrderAsset;
use crate::crypto::CryptoGate;
use crate::exits::{
    Book, ExitNo, ExitPricer, ExitRow, ExitSelling, ExitSwitch, ExitTaken, Exits, Tables,
};

const TABLES: Tables = Tables {
    exits: "alpaca_exits",
    buys: "alpaca_exit_buys",
    sales: "alpaca_exit_sales",
    others: "alpaca_exit_others",
    plans: "alpaca_exit_plans",
    live: "alpaca_exit_live",
    orders: Book::orders,
    done: &["filled", "canceled", "expired", "replaced", "rejected"],
    replaced: Some("replaced"),
    parts_stay: false,
};

/// What the Send of a buy came to. Only `Started`, and `Plain(Taken::Sending)`, changed anything.
#[derive(Debug, Clone, PartialEq)]
pub enum ExitStart {
    /// No plan was kept with this Preview, or the take itself was refused; what
    /// `apaper_take_counted` answers.
    Plain(Taken),
    /// The buy's order row, now sending, and the exit's.
    Started(Box<AlpacaOrderRow>, Box<ExitRow>),
    /// The plan can no longer go as it was shown.
    Not(ExitNo),
}

impl Store {
    /// Alpaca's stops and targets.
    pub fn apaper_exits(&self) -> Exits<'_> {
        Exits::of(self, &TABLES)
    }

    /// The Send of a buy: `apaper_take_counted`, and in the same transaction the row of the plan
    /// kept with this Preview, started as waiting or joined. With no plan kept it is exactly that
    /// take. When the plan can no longer go as shown, nothing at all is taken.
    /// `exits_on` reads the LIVE switch and is asked only for LIVE.
    #[allow(clippy::too_many_arguments)]
    pub fn apaper_exit_take(
        &self,
        book: Book,
        preview_ref: &str,
        now: &str,
        on_ok: impl FnOnce(Option<(bool, String, String, String)>) -> bool,
        crypto: Option<CryptoGate>,
        limit: Option<(CapCheck, &dyn Fn(i64) -> bool)>,
        trades: DayTrades,
        exits_on: impl FnOnce(ExitSwitch) -> bool,
        pricer: ExitPricer,
    ) -> Result<ExitStart> {
        let mut c = self.conn();
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let order =
            match take_counted_in(&tx, book, preview_ref, now, on_ok, crypto, limit, trades)? {
                Taken::Sending(r) => r,
                no => return Ok(ExitStart::Plain(no)),
            };
        let buy = ExitTaken {
            preview_ref,
            client_order_id: &order.client_order_id,
            symbol: &order.symbol,
            account_key: order.account_key.as_deref(),
            buys_stock: order.side == "buy" && order.asset == OrderAsset::Stock,
        };
        let exits = self.apaper_exits();
        let row = match exits.exit_take_in(&tx, book, &buy, now, exits_on, pricer)? {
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

    /// `Exits::exit_sale`, with Alpaca's order row.
    pub fn apaper_exit_sale(
        &self,
        id: i64,
        version: i64,
        o: &NewAlpacaOrder,
        now: &str,
        exits_on: impl FnOnce(ExitSwitch) -> bool,
    ) -> Result<std::result::Result<AlpacaOrderRow, String>> {
        let sale = ExitSelling {
            client_order_id: o.client_order_id,
            symbol: o.symbol,
            qty: o.qty.filter(|_| o.side == "sell" && o.notional.is_none()),
            limit_price: o.limit_price,
        };
        self.apaper_exits()
            .exit_sale(id, version, &sale, now, exits_on, |tx, row| {
                exit_sale_in(tx, row.book, o, &row.account_key, now)
            })
    }
}

#[cfg(test)]
mod tests {
    use rusqlite::Connection;

    use super::*;
    use crate::MIGRATIONS;
    use crate::alpaca::AlpacaAnswer;
    use crate::exits::*;

    const KEY: &str = "0123456789abcdef0123456789abcdef";
    const BOTH: [Book; 2] = [Book::Paper, Book::Live];

    fn t(secs: u32) -> String {
        format!("2026-12-23T15:{:02}:{:02}.000Z", secs / 60, secs % 60)
    }

    fn leg(kind: &str, value: &str) -> Option<ExitLeg> {
        Some(ExitLeg {
            kind: kind.into(),
            value: value.into(),
        })
    }

    fn plan(stop: Option<ExitLeg>, target: Option<ExitLeg>) -> ExitPlan {
        ExitPlan {
            stop,
            target,
            sale: "market".into(),
            no_lower: None,
            floor_pct: 10,
        }
    }

    fn usual() -> ExitPlan {
        plan(leg("pct", "2"), leg("pct", "4"))
    }

    /// The engine's rules in small: enough to see which numbers a move was given.
    fn pricer(
        p: &ExitPlan,
        entry: Option<&str>,
        high: Option<&str>,
    ) -> std::result::Result<ExitPrices, String> {
        let get = |l: &Option<ExitLeg>, up: bool| -> std::result::Result<Option<String>, String> {
            let Some(l) = l else { return Ok(None) };
            let v = units(&l.value).unwrap_or(0);
            if l.kind == "price" {
                return Ok(Some(units_text(v)));
            }
            let from = if l.kind.starts_with("trail_") {
                high.or(entry)
            } else {
                entry
            };
            let e = units(from.ok_or("no fill price")?).unwrap_or(0);
            let by = if l.kind.ends_with("pct") {
                e * v / (100 * ONE)
            } else {
                v
            };
            let n = if up { e + by } else { e - by };
            if n <= 0 {
                Err("under zero".into())
            } else {
                Ok(Some(units_text(n)))
            }
        };
        Ok(ExitPrices {
            stop: get(&p.stop, false)?,
            target: get(&p.target, true)?,
            floor: None,
        })
    }

    fn order<'a>(r: &'a str, side: &'a str, qty: &'a str) -> NewAlpacaOrder<'a> {
        NewAlpacaOrder {
            preview_ref: r,
            client_order_id: r,
            symbol: "AMD",
            side,
            order_type: "limit",
            qty: Some(qty),
            notional: None,
            limit_price: Some("10.00"),
            created_at: "2026-12-23T15:00:00.000Z",
            expires_at: "2026-12-23T15:50:00.000Z",
            session: "regular",
        }
    }

    fn keep(
        s: &Store,
        book: Book,
        r: &str,
        p: &ExitPlan,
        joins: Option<&ExitRow>,
        held: Option<&str>,
    ) {
        s.apaper_exits()
            .exit_keep(&ExitAsk {
                preview_ref: r,
                book,
                account_key: KEY,
                symbol: "AMD",
                plan: p,
                about: "10.00",
                protect_qty: held,
                joins,
                created_at: &t(0),
                expires_at: &t(3000),
            })
            .unwrap();
    }

    fn hold(s: &Store, book: Book, r: &str, qty: &str) {
        s.apaper_hold_in(book, &order(r, "buy", qty), Some(KEY))
            .unwrap();
        s.apaper_arm(book, r, &t(0), &t(3000)).unwrap();
    }

    fn take(s: &Store, book: Book, r: &str) -> ExitStart {
        s.apaper_exit_take(
            book,
            r,
            &t(1),
            |_| true,
            None,
            None,
            None,
            |_| true,
            &pricer,
        )
        .unwrap()
    }

    fn started(x: ExitStart) -> ExitRow {
        match x {
            ExitStart::Started(_, row) => *row,
            x => panic!("{x:?}"),
        }
    }

    /// A Preview with a plan, and its Send.
    fn buy(
        s: &Store,
        book: Book,
        r: &str,
        qty: &str,
        p: &ExitPlan,
        joins: Option<&ExitRow>,
    ) -> ExitRow {
        keep(s, book, r, p, joins, None);
        hold(s, book, r, qty);
        started(take(s, book, r))
    }

    fn says(
        s: &Store,
        book: Book,
        r: &str,
        status: &str,
        state: &str,
        filled: Option<&str>,
        avg: Option<&str>,
    ) {
        let id = s.apaper_by_client(book, r).unwrap().unwrap().id;
        let a = AlpacaAnswer {
            status,
            state: Some(state),
            filled_qty: filled,
            filled_avg_price: avg,
            ..AlpacaAnswer::default()
        };
        s.apaper_answer(book, id, &a, &t(2)).unwrap();
    }

    fn follow(s: &Store, id: i64) -> ExitRow {
        s.apaper_exits()
            .exit_follow(id, &pricer, &t(3))
            .unwrap()
            .unwrap()
    }

    fn filled(s: &Store, book: Book, r: &str, qty: &str, avg: &str) {
        says(s, book, r, "sent", "filled", Some(qty), Some(avg));
    }

    /// A row on: 100 bought at 10.
    fn on(s: &Store, book: Book, p: &ExitPlan) -> ExitRow {
        let id = buy(s, book, "b1", "100", p, None).id;
        filled(s, book, "b1", "100", "10");
        let row = follow(s, id);
        assert_eq!((row.status, row.qty.as_str()), (ExitStatus::On, "100"));
        row
    }

    fn fire(s: &Store, row: &ExitRow, side: ExitSide) -> ExitMoved {
        s.apaper_exits()
            .exit_fire(row.id, row.version, side, "", &t(4), |_| true)
            .unwrap()
    }

    fn done(m: ExitMoved) -> ExitRow {
        match m {
            ExitMoved::Done(r) => *r,
            m => panic!("{m:?}"),
        }
    }

    fn sell(
        s: &Store,
        row: &ExitRow,
        r: &str,
        qty: &str,
    ) -> std::result::Result<AlpacaOrderRow, String> {
        s.apaper_exit_sale(row.id, row.version, &order(r, "sell", qty), &t(5), |_| true)
            .unwrap()
    }

    fn to(s: &Store, row: &ExitRow, st: ExitStatus) -> ExitMoved {
        s.apaper_exits()
            .exit_to(row.id, row.version, st, "words", &pricer, &t(6))
            .unwrap()
    }

    fn status_of(s: &Store, book: Book, r: &str) -> String {
        s.apaper_status(book, r).unwrap().unwrap().0
    }

    #[test]
    fn decimals_are_read_whole_and_written_short() {
        for (text, n) in [
            ("9.80", Some(9_800_000_000)),
            (".5", Some(500_000_000)),
            ("100", Some(100 * ONE)),
            ("0.0000000019", Some(1)),
        ] {
            assert_eq!(units(text), n, "{text}");
        }
        for bad in ["", ".", "-1", "1e3", "NaN", "1,000", "1000000000", "9.8.0"] {
            assert_eq!(units(bad), None, "{bad}");
        }
        assert_eq!(units_text(9_800_000_000), "9.8");
        assert_eq!(units_text(100 * ONE), "100");
        assert_eq!(units_text(-ONE), "0");
        assert_eq!(average("100", "10", "50", "13").as_deref(), Some("11"));
        assert_eq!(average("0", "0", "0", "10"), None);
        let most = "999999999.999999999";
        assert_eq!(average(most, most, most, most).as_deref(), Some(most));
    }

    #[test]
    fn a_plan_reads_as_the_screen_sends_it_and_refuses_a_field_it_does_not_know() {
        let p: ExitPlan = serde_json::from_str(
            r#"{"stop":{"kind":"trail_pct","value":"2"},"target":null,"sale":"market","no_lower":null,"floor_pct":10}"#,
        )
        .unwrap();
        assert!(p.trails());
        let short: ExitPlan =
            serde_json::from_str(r#"{"stop":{"kind":"trail_pct","value":"2"}}"#).unwrap();
        assert_eq!(short, p);
        assert!(serde_json::from_str::<ExitPlan>(r#"{"stop":null,"stp":1}"#).is_err());
    }

    #[test]
    fn migration_61_adds_only_its_own_tables() {
        let c = Connection::open_in_memory().unwrap();
        for (_, sql) in MIGRATIONS.iter().filter(|(v, _)| *v < 61) {
            c.execute_batch(sql).unwrap();
        }
        let all = || -> std::collections::BTreeMap<String, Option<String>> {
            c.prepare("SELECT name, sql FROM sqlite_master WHERE name NOT LIKE 'sqlite_%'")
                .unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap()
        };
        let before = all();
        let sql = MIGRATIONS.iter().find(|(v, _)| *v == 61).unwrap().1;
        c.execute_batch(sql).unwrap();
        c.execute_batch(sql).unwrap();
        let (new, old): (Vec<_>, Vec<_>) = all()
            .into_iter()
            .partition(|(n, _)| n.starts_with("alpaca_exit"));
        assert_eq!(new.len(), 10, "{new:?}");
        assert_eq!(old, before.into_iter().collect::<Vec<_>>());
    }

    #[test]
    fn a_send_starts_its_stop_in_the_take_itself_or_takes_nothing() {
        for book in BOTH {
            let s = Store::open_in_memory().unwrap();
            let row = buy(&s, book, "b1", "100", &usual(), None);
            assert_eq!(row.status, ExitStatus::Waiting);
            assert_eq!((row.qty.as_str(), row.entry.as_deref()), ("0", None));
            assert_eq!(
                row.prices.stop.as_deref(),
                Some("9.8"),
                "about, from the Preview"
            );
            assert_eq!(status_of(&s, book, "b1"), "sending");
            assert_eq!(s.apaper_exits().exit_rows(book, None).unwrap(), vec![row]);

            // The same Send again is the ordinary take's own answer.
            assert_eq!(
                take(&s, book, "b1"),
                ExitStart::Plain(Taken::Spent("sending".into()))
            );
            // A Preview that knew of no row cannot join one it did not show.
            keep(&s, book, "b2", &usual(), None, None);
            hold(&s, book, "b2", "50");
            assert_eq!(take(&s, book, "b2"), ExitStart::Not(ExitNo::Changed));
            assert_eq!(status_of(&s, book, "b2"), "previewed");
            assert_eq!(s.apaper_exits().exit_rows(book, None).unwrap().len(), 1);
        }
    }

    #[test]
    fn a_send_with_no_plan_is_the_ordinary_take() {
        for book in BOTH {
            let s = Store::open_in_memory().unwrap();
            hold(&s, book, "b1", "100");
            let never = |_: ExitSwitch| -> bool { panic!("asked with no plan") };
            let x = s
                .apaper_exit_take(
                    book,
                    "b1",
                    &t(1),
                    |_| true,
                    None,
                    None,
                    None,
                    never,
                    &pricer,
                )
                .unwrap();
            let ExitStart::Plain(Taken::Sending(r)) = x else {
                panic!("{x:?}")
            };
            assert_eq!(r.status, "sending");
            assert!(s.apaper_exits().exit_rows(book, None).unwrap().is_empty());
        }
    }

    #[test]
    fn a_take_refused_for_its_own_reasons_starts_no_stop() {
        let s = Store::open_in_memory().unwrap();
        let book = Book::Live;
        keep(&s, book, "b1", &usual(), None, None);
        s.apaper_hold_in(book, &order("b1", "buy", "1"), Some(KEY))
            .unwrap();
        let go = |on: bool, trades: DayTrades, at: &str| {
            s.apaper_exit_take(
                book,
                "b1",
                at,
                |_| on,
                None,
                None,
                trades,
                |_| true,
                &pricer,
            )
            .unwrap()
        };
        assert_eq!(go(true, None, &t(1)), ExitStart::Plain(Taken::NotArmed));
        s.apaper_arm(book, "b1", &t(0), &t(3000)).unwrap();
        assert_eq!(go(false, None, &t(1)), ExitStart::Plain(Taken::Off));
        let none = Some((0, "2026-12-23T05:00:00.000Z"));
        assert_eq!(
            go(true, none, &t(1)),
            ExitStart::Plain(Taken::OverTrades(0, 0))
        );
        assert_eq!(go(true, None, &t(3001)), ExitStart::Plain(Taken::Expired));
        assert!(s.apaper_exits().exit_rows(book, None).unwrap().is_empty());
        assert_eq!(status_of(&s, book, "b1"), "previewed");
    }

    #[test]
    fn a_kept_plan_goes_only_with_the_buy_it_was_shown_for() {
        for (key, side, asset) in [
            ("another", "buy", "AMD"),
            (KEY, "sell", "AMD"),
            (KEY, "buy", "F"),
        ] {
            let s = Store::open_in_memory().unwrap();
            keep(&s, Book::Paper, "b1", &usual(), None, None);
            let mut o = order("b1", side, "1");
            o.symbol = asset;
            s.apaper_hold_in(Book::Paper, &o, Some(key)).unwrap();
            assert_eq!(
                take(&s, Book::Paper, "b1"),
                ExitStart::Not(ExitNo::Changed),
                "{key} {side} {asset}"
            );
            assert_eq!(status_of(&s, Book::Paper, "b1"), "previewed");
        }
    }

    #[test]
    fn live_stops_switched_off_between_preview_and_send_take_nothing() {
        let s = Store::open_in_memory().unwrap();
        assert_eq!(s.apaper_exits().exit_switch().unwrap(), None);
        let genuine = |r: ExitSwitch| r.is_some_and(|(on, _, _, sig)| on && sig == "good");
        s.apaper_exits()
            .set_exit_switch(true, ("me", &t(0), "good"), &[], "")
            .unwrap();
        assert!(genuine(s.apaper_exits().exit_switch().unwrap()));
        keep(&s, Book::Live, "b1", &usual(), None, None);
        hold(&s, Book::Live, "b1", "10");
        let go = || {
            s.apaper_exit_take(
                Book::Live,
                "b1",
                &t(1),
                |_| true,
                None,
                None,
                None,
                genuine,
                &pricer,
            )
            .unwrap()
        };
        s.apaper_exits()
            .set_exit_switch(false, ("me", &t(1), "good"), &[], "")
            .unwrap();
        assert_eq!(go(), ExitStart::Not(ExitNo::LiveOff));
        s.apaper_exits()
            .set_exit_switch(true, ("me", &t(1), "copied"), &[], "")
            .unwrap();
        assert_eq!(
            go(),
            ExitStart::Not(ExitNo::LiveOff),
            "on, with a signature that is not its own"
        );
        assert_eq!(status_of(&s, Book::Live, "b1"), "previewed");
        assert!(
            s.apaper_exits()
                .exit_rows(Book::Live, None)
                .unwrap()
                .is_empty()
        );
        s.apaper_exits()
            .set_exit_switch(true, ("me", &t(1), "good"), &[], "")
            .unwrap();
        started(go());
    }

    #[test]
    fn paper_never_asks_the_live_switch() {
        let s = Store::open_in_memory().unwrap();
        keep(&s, Book::Paper, "b1", &usual(), None, None);
        hold(&s, Book::Paper, "b1", "10");
        let x = s.apaper_exit_take(
            Book::Paper,
            "b1",
            &t(1),
            |_| true,
            None,
            None,
            None,
            |_| false,
            &pricer,
        );
        started(x.unwrap());
    }

    #[test]
    fn one_open_row_a_stock_in_each_account_and_mode() {
        let s = Store::open_in_memory().unwrap();
        let row = on(&s, Book::Paper, &usual());
        buy(&s, Book::Live, "b2", "100", &usual(), None);
        let copy = |key: &str, status: &str| {
            s.conn().execute(
                "INSERT INTO alpaca_exits (mode, account_key, symbol, status, about, stop_kind, stop_value, sale, floor_pct, created_at, since) \
                 VALUES ('paper', ?1, 'AMD', ?2, '10', 'pct', '2', 'market', 10, 't', 't')",
                [key, status],
            )
        };
        assert!(copy(KEY, "waiting").is_err());
        assert!(copy(KEY, "needs_you").is_err());
        copy(KEY, "ended").unwrap();
        copy("another", "on").unwrap();
        done(to(&s, &row, ExitStatus::Ended));
        assert_eq!(
            s.apaper_exits().exit_open(Book::Paper, KEY, "AMD").unwrap(),
            None
        );
        copy(KEY, "on").unwrap();
    }

    #[test]
    fn a_buy_refused_or_not_sent_ends_its_stop_and_an_unclear_one_does_not() {
        for (status, state, ended) in [
            ("refused", "", true),
            ("not_sent", "", true),
            ("sent", "rejected", true),
            ("sent", "canceled", true),
            ("unclear", "", false),
            ("sent", "new", false),
        ] {
            let s = Store::open_in_memory().unwrap();
            let id = buy(&s, Book::Paper, "b1", "100", &usual(), None).id;
            let zero = (status == "sent").then_some("0");
            says(&s, Book::Paper, "b1", status, state, zero, None);
            let row = follow(&s, id);
            let want = if ended {
                ExitStatus::Ended
            } else {
                ExitStatus::Waiting
            };
            assert_eq!(row.status, want, "{status} {state}");
            assert_eq!(!row.detail.is_empty(), ended);
        }
    }

    #[test]
    fn a_program_stopped_mid_send_keeps_the_stop_waiting_for_the_answer() {
        let s = Store::open_in_memory().unwrap();
        let id = buy(&s, Book::Paper, "b1", "100", &usual(), None).id;
        s.apaper_stopped_mid_send(Book::Paper, "stopped", &t(2))
            .unwrap();
        assert_eq!(follow(&s, id).status, ExitStatus::Waiting);
        filled(&s, Book::Paper, "b1", "100", "10");
        assert_eq!(follow(&s, id).status, ExitStatus::On);
    }

    #[test]
    fn the_price_settles_as_the_buy_fills_and_only_the_first_fill_raises_the_version() {
        let s = Store::open_in_memory().unwrap();
        let id = buy(&s, Book::Paper, "b1", "100", &usual(), None).id;
        says(
            &s,
            Book::Paper,
            "b1",
            "sent",
            "partially_filled",
            Some("50"),
            Some("10"),
        );
        let first = follow(&s, id);
        assert_eq!((first.status, first.version), (ExitStatus::On, 2));
        assert_eq!(
            (first.qty.as_str(), first.prices.stop.as_deref()),
            ("50", Some("9.8"))
        );
        says(
            &s,
            Book::Paper,
            "b1",
            "sent",
            "filled",
            Some("100"),
            Some("10.5"),
        );
        let row = follow(&s, id);
        assert_eq!(
            (row.qty.as_str(), row.entry.as_deref()),
            ("100", Some("10.5"))
        );
        assert_eq!(row.prices.stop.as_deref(), Some("10.29"));
        assert_eq!((row.version, &row.since), (2, &first.since));
        assert_eq!(follow(&s, id), row, "followed twice changes nothing");
    }

    #[test]
    fn a_fill_with_no_price_yet_waits_and_one_that_never_says_needs_its_owner_with_the_shares_covered()
     {
        let s = Store::open_in_memory().unwrap();
        let id = buy(&s, Book::Paper, "b1", "100", &usual(), None).id;
        says(
            &s,
            Book::Paper,
            "b1",
            "sent",
            "partially_filled",
            Some("50"),
            None,
        );
        assert_eq!(follow(&s, id).status, ExitStatus::Waiting);
        says(
            &s,
            Book::Paper,
            "b1",
            "sent",
            "filled",
            Some("100"),
            Some("0"),
        );
        let row = follow(&s, id);
        assert_eq!(
            (row.status, row.qty.as_str()),
            (ExitStatus::NeedsYou, "100")
        );
        assert_eq!(
            (row.entry.as_deref(), row.detail.as_str()),
            (None, "no fill price")
        );
        assert!(matches!(
            to(&s, &row, ExitStatus::On),
            ExitMoved::Refused(_)
        ));
        let price = plan(leg("price", "9.5"), None);
        let row = done(
            s.apaper_exits()
                .exit_edit(id, row.version, &price, &pricer, "")
                .unwrap(),
        );
        assert_eq!(row.status, ExitStatus::NeedsYou);
        assert_eq!(done(to(&s, &row, ExitStatus::On)).status, ExitStatus::On);
    }

    #[test]
    fn a_stop_that_would_be_under_zero_needs_its_owner_and_keeps_the_shares() {
        let s = Store::open_in_memory().unwrap();
        let id = buy(
            &s,
            Book::Paper,
            "b1",
            "100",
            &plan(leg("dollars", "0.5"), None),
            None,
        )
        .id;
        filled(&s, Book::Paper, "b1", "100", "0.45");
        let row = follow(&s, id);
        assert_eq!(
            (row.status, row.qty.as_str()),
            (ExitStatus::NeedsYou, "100")
        );
        assert_eq!(row.detail, "under zero");
    }

    #[test]
    fn a_second_buy_joins_and_its_changed_plan_waits_for_its_first_fill() {
        let s = Store::open_in_memory().unwrap();
        let row = on(&s, Book::Paper, &usual());
        let tighter = plan(leg("pct", "1"), leg("pct", "4"));
        let row = buy(&s, Book::Paper, "b2", "100", &tighter, Some(&row));
        assert_eq!(
            (row.version, row.plan.clone()),
            (2, usual()),
            "the old stop holds"
        );
        says(&s, Book::Paper, "b2", "sent", "new", Some("0"), None);
        assert_eq!(follow(&s, row.id).prices.stop.as_deref(), Some("9.8"));
        says(
            &s,
            Book::Paper,
            "b2",
            "sent",
            "partially_filled",
            Some("50"),
            Some("13"),
        );
        let row = follow(&s, row.id);
        assert_eq!(
            (row.qty.as_str(), row.entry.as_deref()),
            ("150", Some("11"))
        );
        assert_eq!((row.version, &row.plan), (3, &tighter));
        assert_eq!(row.prices.stop.as_deref(), Some("10.89"));
        filled(&s, Book::Paper, "b2", "100", "13");
        let row = follow(&s, row.id);
        assert_eq!(
            (row.qty.as_str(), row.entry.as_deref()),
            ("200", Some("11.5"))
        );
        assert_eq!(row.version, 3);
    }

    #[test]
    fn a_joined_buy_that_is_refused_takes_only_itself_away() {
        let s = Store::open_in_memory().unwrap();
        let row = on(&s, Book::Paper, &usual());
        let wide = plan(leg("pct", "9"), None);
        let row = buy(&s, Book::Paper, "b2", "100", &wide, Some(&row));
        says(&s, Book::Paper, "b2", "refused", "", None, None);
        let row = follow(&s, row.id);
        assert_eq!(
            (row.status, row.version, row.plan),
            (ExitStatus::On, 2, usual())
        );
        assert_eq!((row.qty.as_str(), &row.buys[1].plan), ("100", &None));
    }

    #[test]
    fn a_first_fill_between_preview_and_send_still_joins_and_a_moved_stop_asks_for_a_new_preview() {
        let s = Store::open_in_memory().unwrap();
        let waiting = buy(&s, Book::Paper, "b1", "100", &usual(), None);
        for r in ["b2", "b3"] {
            keep(&s, Book::Paper, r, &usual(), Some(&waiting), None);
            hold(&s, Book::Paper, r, "10");
        }
        filled(&s, Book::Paper, "b1", "100", "10");
        let row = follow(&s, waiting.id);
        assert!(row.version > waiting.version);
        let row = started(take(&s, Book::Paper, "b2"));
        assert_eq!(
            row.buys[1].plan, None,
            "the plan in force: nothing to change"
        );
        let moved = plan(leg("price", "9.9"), leg("pct", "4"));
        done(
            s.apaper_exits()
                .exit_edit(row.id, row.version, &moved, &pricer, "")
                .unwrap(),
        );
        assert_eq!(take(&s, Book::Paper, "b3"), ExitStart::Not(ExitNo::Changed));
    }

    #[test]
    fn of_two_buys_that_wait_with_plans_of_their_own_the_later_send_wins() {
        let (p2, p3) = (plan(leg("pct", "5"), None), usual());
        for first in ["b2", "b3"] {
            let s = Store::open_in_memory().unwrap();
            let row = on(&s, Book::Paper, &usual());
            let row = buy(&s, Book::Paper, "b2", "100", &p2, Some(&row));
            let row = buy(&s, Book::Paper, "b3", "100", &p3, Some(&row));
            let second = if first == "b2" { "b3" } else { "b2" };
            filled(&s, Book::Paper, first, "100", "10");
            follow(&s, row.id);
            filled(&s, Book::Paper, second, "100", "10");
            let row = follow(&s, row.id);
            assert_eq!((row.qty.as_str(), &row.plan), ("300", &p3), "{first} first");
        }
        let s = Store::open_in_memory().unwrap();
        let row = on(&s, Book::Paper, &usual());
        let row = buy(&s, Book::Paper, "b2", "100", &p2, Some(&row));
        keep(&s, Book::Paper, "p1", &p3, Some(&row), Some("10"));
        let x = s
            .apaper_exits()
            .exit_protect(Book::Paper, "p1", "10", &t(2), |_| true, &pricer);
        x.unwrap().unwrap();
        filled(&s, Book::Paper, "b2", "100", "10");
        assert_eq!(follow(&s, row.id).plan, p3, "a Start is a later word too");
    }

    #[test]
    fn a_drag_after_a_second_send_is_the_owner_s_last_word() {
        let s = Store::open_in_memory().unwrap();
        let row = on(&s, Book::Paper, &usual());
        let other = plan(leg("pct", "5"), leg("pct", "8"));
        let row = buy(&s, Book::Paper, "b2", "100", &other, Some(&row));
        let moved = plan(leg("price", "9.9"), leg("pct", "4"));
        let row = done(
            s.apaper_exits()
                .exit_edit(row.id, row.version, &moved, &pricer, "")
                .unwrap(),
        );
        filled(&s, Book::Paper, "b2", "100", "10");
        let row = follow(&s, row.id);
        assert_eq!(row.plan, plan(leg("price", "9.9"), leg("pct", "8")));
    }

    /// An open order as Alpaca lists it, of 10 dollar shares.
    fn listed_as(r: &str, sell: bool, asked: &str, filled: &str) -> ExitListed {
        ExitListed {
            client_order_id: r.into(),
            sell,
            asked: Some(asked.into()),
            filled: filled.into(),
        }
    }

    /// A SELL its owner sends by hand, the account holding `held` at its Send. The row, if one
    /// is open.
    fn by_hand(
        s: &Store,
        r: &str,
        qty: &str,
        held: &str,
        open: &[ExitListed],
        now: u32,
    ) -> Option<ExitRow> {
        s.apaper_hold_in(Book::Paper, &order(r, "sell", qty), Some("exit:k"))
            .unwrap();
        let a = ExitOtherAsk {
            book: Book::Paper,
            account_key: KEY,
            symbol: "AMD",
            client_order_id: r,
            asked: Some(qty),
            held,
            open,
            fresh: &t(now.saturating_sub(30)),
        };
        s.apaper_exits().exit_other(&a, &t(now)).unwrap()
    }

    fn sold(s: &Store, r: &str, state: &str, qty: &str) {
        says(s, Book::Paper, r, "sent", state, Some(qty), Some("10.5"));
    }

    fn spare(row: &ExitRow, r: &str) -> String {
        let mut all = row.others.iter();
        let o = all.find(|o| o.client_order_id == r);
        o.unwrap().spare.clone()
    }

    #[test]
    fn a_sell_by_hand_takes_the_uncovered_shares_first_and_then_the_cover() {
        let s = Store::open_in_memory().unwrap();
        on(&s, Book::Paper, &usual());
        let row = by_hand(&s, "h1", "120", "150", &[], 100).unwrap();
        assert_eq!(
            (spare(&row, "h1").as_str(), row.qty.as_str()),
            ("50", "100")
        );
        sold(&s, "h1", "partially_filled", "40");
        assert_eq!(follow(&s, row.id).qty, "100");
        sold(&s, "h1", "partially_filled", "60");
        assert_eq!(follow(&s, row.id).qty, "90");
        sold(&s, "h1", "filled", "120");
        let row = follow(&s, row.id);
        assert_eq!((row.qty.as_str(), row.free.as_str()), ("30", "30"));
        assert_eq!(row.sold_by_hand(), 70 * ONE);
        assert_eq!((row.entry.as_deref(), row.version), (Some("10"), 2));
        assert_eq!(follow(&s, row.id), row, "doing it twice changes nothing");
        // One that never went, and one cancelled, take nothing.
        by_hand(&s, "h2", "30", "30", &[], 200);
        says(&s, Book::Paper, "h2", "not_sent", "", None, None);
        by_hand(&s, "h3", "30", "30", &[], 200);
        sold(&s, "h3", "canceled", "0");
        assert_eq!(follow(&s, row.id).qty, "30");
        by_hand(&s, "h4", "30", "30", &[], 300);
        sold(&s, "h4", "filled", "30");
        let row = follow(&s, row.id);
        assert_eq!((row.qty.as_str(), row.status), ("0", ExitStatus::On));
        // With no row open there is nothing to write down.
        done(to(&s, &row, ExitStatus::Ended));
        assert_eq!(by_hand(&s, "h5", "30", "30", &[], 400), None);
    }

    #[test]
    fn shares_bought_and_sold_by_hand_before_either_is_read_are_covered_no_more() {
        for listed in [false, true] {
            let s = Store::open_in_memory().unwrap();
            let id = buy(&s, Book::Paper, "b1", "100", &usual(), None).id;
            let open = [listed_as("b1", false, "100", "60")];
            let open = if listed { &open[..] } else { &[] };
            let held = if listed { "60" } else { "100" };
            let row = by_hand(&s, "h1", held, held, open, 5).unwrap();
            assert_eq!(spare(&row, "h1"), "0");
            // Read in either order.
            sold(&s, "h1", "filled", held);
            assert_eq!(follow(&s, id).qty, "0");
            filled(&s, Book::Paper, "b1", "100", "10");
            let row = follow(&s, id);
            assert_eq!(row.qty, if listed { "40" } else { "0" });
        }
    }

    #[test]
    fn a_second_sell_by_hand_is_not_given_the_shares_the_first_one_sold() {
        // 100 covered and 100 not. The positions show the first sale, or are behind it.
        for (held, read, want) in [
            ("150", false, "50"),
            ("200", false, "50"),
            ("200", true, "50"),
        ] {
            let s = Store::open_in_memory().unwrap();
            let id = on(&s, Book::Paper, &usual()).id;
            by_hand(&s, "h1", "50", "200", &[], 100);
            if read {
                sold(&s, "h1", "filled", "50");
                s.apaper_exits().exit_follow(id, &pricer, &t(101)).unwrap();
            }
            let row = by_hand(&s, "h2", "80", held, &[], 103).unwrap();
            assert_eq!(spare(&row, "h2"), want, "held {held}, read {read}");
        }
        // One that waits at Alpaca keeps its place, and one made elsewhere is let go first.
        let s = Store::open_in_memory().unwrap();
        on(&s, Book::Paper, &usual());
        by_hand(&s, "h1", "50", "200", &[], 100);
        let open = [
            listed_as("h1", true, "50", "0"),
            listed_as("other", true, "20", "0"),
        ];
        let row = by_hand(&s, "h2", "80", "200", &open, 900).unwrap();
        assert_eq!(spare(&row, "h2"), "30");
        // A size that is not known leaves nothing to spare.
        let mut open = open;
        open[1].asked = None;
        let row = by_hand(&s, "h3", "10", "200", &open, 900).unwrap();
        assert_eq!(spare(&row, "h3"), "0");
    }

    /// A dollar SELL does not say how many shares it asks for.
    #[test]
    fn a_dollar_sell_by_hand_takes_what_it_fills_off_the_cover() {
        let s = Store::open_in_memory().unwrap();
        let row = on(&s, Book::Paper, &usual());
        let dollars = |r| NewAlpacaOrder {
            qty: None,
            notional: Some("300"),
            ..order(r, "sell", "1")
        };
        let ask = |r, held, open| ExitOtherAsk {
            book: Book::Paper,
            account_key: KEY,
            symbol: "AMD",
            client_order_id: r,
            asked: None,
            held,
            open,
            fresh: "",
        };
        s.apaper_hold_in(Book::Paper, &dollars("h1"), Some("exit:k"))
            .unwrap();
        let kept = s.apaper_exits().exit_other(&ask("h1", "110", &[]), &t(100));
        assert_eq!(spare(&kept.unwrap().unwrap(), "h1"), "10");
        // While it is not read there is no telling what it leaves for the next one.
        s.apaper_hold_in(Book::Paper, &dollars("h2"), Some("exit:k"))
            .unwrap();
        let kept = s.apaper_exits().exit_other(&ask("h2", "110", &[]), &t(101));
        assert_eq!(spare(&kept.unwrap().unwrap(), "h2"), "0");
        sold(&s, "h1", "filled", "30.5");
        assert_eq!(follow(&s, row.id).qty, "79.5");
        // What two reads had found gone is not taken off again.
        s.apaper_exits()
            .exit_held(row.id, "79.5", "60")
            .unwrap()
            .unwrap();
        sold(&s, "h2", "filled", "29.5");
        assert_eq!(follow(&s, row.id).qty, "50");
    }

    #[test]
    fn shares_two_reads_missed_are_not_taken_off_again_by_the_sell_that_sold_them() {
        let s = Store::open_in_memory().unwrap();
        let row = on(&s, Book::Paper, &usual());
        by_hand(&s, "h1", "80", "100", &[], 100);
        let row = s
            .apaper_exits()
            .exit_held(row.id, "100", "40")
            .unwrap()
            .unwrap();
        assert_eq!((row.qty.as_str(), row.sold_by_hand()), ("40", 0));
        sold(&s, "h1", "partially_filled", "60");
        assert_eq!(follow(&s, row.id).qty, "40");
        sold(&s, "h1", "filled", "80");
        assert_eq!(follow(&s, row.id).qty, "20");
    }

    #[test]
    fn a_sell_let_go_that_turns_up_comes_off_once_whichever_is_read_first() {
        for shares_first in [false, true] {
            let s = Store::open_in_memory().unwrap();
            let row = on(&s, Book::Paper, &usual());
            by_hand(&s, "h1", "40", "100", &[], 100);
            says(&s, Book::Paper, "h1", "unclear", "", None, None);
            let e = s.apaper_exits();
            let back = || e.exit_turned_up(Book::Paper, "h1").unwrap();
            assert!(!back(), "it was not let go");
            let id = s.apaper_by_client(Book::Paper, "h1").unwrap().unwrap().id;
            s.apaper_never_sent(Book::Paper, id, "Not there.", &t(9))
                .unwrap();
            assert_eq!(follow(&s, row.id).others[0].state, ExitOrderState::Settled);
            if shares_first {
                e.exit_held(row.id, "100", "60").unwrap().unwrap();
            }
            assert!(back());
            assert_eq!(status_of(&s, Book::Paper, "h1"), "unclear");
            sold(&s, "h1", "filled", "40");
            assert_eq!(follow(&s, row.id).qty, "60", "{shares_first}");
        }
    }

    #[test]
    fn a_stop_on_every_share_held_counts_what_the_sells_before_it_still_sell() {
        let s = Store::open_in_memory().unwrap();
        let row = on(&s, Book::Paper, &usual());
        by_hand(&s, "h1", "50", "150", &[], 100);
        sold(&s, "h1", "partially_filled", "10");
        let row = follow(&s, row.id);
        assert_eq!(
            (row.qty.as_str(), spare(&row, "h1").as_str()),
            ("100", "50")
        );
        keep(&s, Book::Paper, "p1", &usual(), Some(&row), Some("40"));
        let more =
            s.apaper_exits()
                .exit_protect(Book::Paper, "p1", "10", &t(110), |_| true, &pricer);
        let row = more.unwrap().unwrap();
        assert_eq!(row.qty, "140");
        sold(&s, "h1", "filled", "50");
        assert_eq!(follow(&s, row.id).qty, "100");

        // The same for one from before there was a row; one made elsewhere has no row here.
        let s = Store::open_in_memory().unwrap();
        s.apaper_hold_in(Book::Paper, &order("h1", "sell", "100"), Some("exit:k"))
            .unwrap();
        sold(&s, "h1", "partially_filled", "20");
        keep(&s, Book::Paper, "p1", &usual(), None, Some("80"));
        let new = s
            .apaper_exits()
            .exit_protect(Book::Paper, "p1", "10", &t(1), |_| true, &pricer);
        let id = new.unwrap().unwrap().id;
        let open = [
            listed_as("h1", true, "100", "20"),
            listed_as("other", true, "5", "0"),
        ];
        s.apaper_exits().exit_adopt(id, &open, "80", &t(2)).unwrap();
        let row = follow(&s, id);
        assert_eq!((row.qty.as_str(), row.others.len()), ("80", 1));
        sold(&s, "h1", "filled", "100");
        assert_eq!(follow(&s, id).qty, "0");
    }

    #[test]
    fn a_buy_onto_a_row_whose_shares_are_all_sold_starts_afresh() {
        let trail = plan(leg("trail_pct", "2"), None);
        let s = Store::open_in_memory().unwrap();
        let row = on(&s, Book::Paper, &trail);
        s.apaper_exits().exit_high(row.id, "12", &pricer).unwrap();
        let row = buy(&s, Book::Paper, "b2", "100", &trail, Some(&row));
        by_hand(
            &s,
            "h1",
            "100",
            "100",
            &[listed_as("b2", false, "100", "0")],
            100,
        );
        sold(&s, "h1", "filled", "100");
        assert_eq!(follow(&s, row.id).qty, "0");
        filled(&s, Book::Paper, "b2", "100", "11");
        let row = follow(&s, row.id);
        assert_eq!(
            (row.qty.as_str(), row.entry.as_deref()),
            ("100", Some("11"))
        );
        assert_eq!(row.high.as_deref(), Some("11"));
        assert_eq!(row.prices.stop.as_deref(), Some("10.78"));
    }

    #[test]
    fn only_a_sell_of_shares_still_unanswered_is_let_go() {
        let s = Store::open_in_memory().unwrap();
        for (r, side, status, gone) in [
            ("a", "sell", "unclear", true),
            ("b", "buy", "unclear", false),
            ("c", "sell", "sent", false),
        ] {
            s.apaper_hold_in(Book::Paper, &order(r, side, "10"), Some("exit:k"))
                .unwrap();
            says(&s, Book::Paper, r, status, "", None, None);
            let id = s.apaper_by_client(Book::Paper, r).unwrap().unwrap().id;
            let went = s.apaper_never_sent(Book::Paper, id, "Not there.", &t(9));
            assert_eq!(went.unwrap(), gone, "{r}");
            let now = status_of(&s, Book::Paper, r);
            assert_eq!(now, if gone { "not_sent" } else { status });
        }
    }

    #[test]
    fn a_buy_with_a_stop_is_refused_while_the_row_sells_or_needs_its_owner() {
        for st in [ExitStatus::Selling, ExitStatus::NeedsYou] {
            let s = Store::open_in_memory().unwrap();
            let row = on(&s, Book::Paper, &usual());
            keep(&s, Book::Paper, "b2", &usual(), Some(&row), None);
            hold(&s, Book::Paper, "b2", "10");
            let row = done(match st {
                ExitStatus::Selling => fire(&s, &row, ExitSide::Stop),
                st => to(&s, &row, st),
            });
            assert_eq!(
                take(&s, Book::Paper, "b2"),
                ExitStart::Not(ExitNo::Busy(Box::new(row)))
            );
            assert_eq!(status_of(&s, Book::Paper, "b2"), "previewed");
        }
    }

    #[test]
    fn a_stop_and_a_target_that_race_have_one_winner() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("station.db");
        let s = Store::open(&path).unwrap();
        for i in 0..8 {
            let r = format!("b{i}");
            let id = buy(&s, Book::Paper, &r, "100", &usual(), None).id;
            filled(&s, Book::Paper, &r, "100", "10");
            let row = follow(&s, id);
            let other = Store::open(&path).unwrap();
            let gate = std::sync::Barrier::new(2);
            let go = |s: &Store, side| {
                gate.wait();
                matches!(fire(s, &row, side), ExitMoved::Done(_))
            };
            let (a, b) = std::thread::scope(|x| {
                let a = x.spawn(|| go(&s, ExitSide::Stop));
                let b = x.spawn(|| go(&other, ExitSide::Target));
                (a.join().unwrap(), b.join().unwrap())
            });
            assert!(a != b, "stop {a}, target {b}");
            let row = s.apaper_exits().exit_row(id).unwrap().unwrap();
            assert_eq!(
                row.firing,
                Some(if a { ExitSide::Stop } else { ExitSide::Target })
            );
            let row = done(to(&s, &row, ExitStatus::NeedsYou));
            done(to(&s, &row, ExitStatus::Ended));
        }
    }

    #[test]
    fn a_drag_that_lands_first_drops_the_sale_and_a_sale_that_lands_first_drops_the_drag() {
        let s = Store::open_in_memory().unwrap();
        let row = on(&s, Book::Paper, &usual());
        let moved = plan(leg("price", "9.5"), None);
        let after = done(
            s.apaper_exits()
                .exit_edit(row.id, row.version, &moved, &pricer, "")
                .unwrap(),
        );
        assert_eq!(after.version, row.version + 1);
        assert_eq!(
            fire(&s, &row, ExitSide::Stop),
            ExitMoved::Lost(Box::new(after.clone()))
        );
        let selling = done(fire(&s, &after, ExitSide::Stop));
        for v in [after.version, selling.version] {
            let m = s
                .apaper_exits()
                .exit_edit(row.id, v, &usual(), &pricer, "")
                .unwrap();
            assert_eq!(m, ExitMoved::Lost(Box::new(selling.clone())));
        }
        assert_eq!(
            s.apaper_exits()
                .exit_edit(99, 1, &usual(), &pricer, "")
                .unwrap(),
            ExitMoved::Unknown
        );
    }

    #[test]
    fn a_sale_is_written_before_it_goes_and_counts_as_sold_in_full_until_it_is_known() {
        for book in BOTH {
            let s = Store::open_in_memory().unwrap();
            let row = on(&s, book, &usual());
            assert!(sell(&s, &row, "s0", "100").is_err(), "not selling");
            let row = done(fire(&s, &row, ExitSide::Stop));
            assert!(
                sell(&s, &row, "s0", "100.000000001").is_err(),
                "more than covered"
            );
            let o = sell(&s, &row, "s1", "60").unwrap();
            assert_eq!((o.status.as_str(), o.side.as_str()), ("sending", "sell"));
            assert_eq!(o.account_key, Some(format!("exit:{KEY}")));
            assert_eq!(o.sending_at, Some(t(5)));
            let now = |s: &Store| {
                let r = s.apaper_exits().exit_row(row.id).unwrap().unwrap();
                (r.qty, r.free)
            };
            let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
            assert_eq!(now(&s), pair("40", "40"));
            assert!(sell(&s, &row, "s2", "40").is_err(), "one at a time");
            s.apaper_stopped_mid_send(book, "stopped", &t(6)).unwrap();
            follow(&s, row.id);
            assert_eq!(now(&s), pair("40", "40"), "unclear");
            says(
                &s,
                book,
                "s1",
                "sent",
                "partially_filled",
                Some("20"),
                Some("9.7"),
            );
            follow(&s, row.id);
            assert_eq!(
                now(&s),
                pair("80", "40"),
                "working: the rest of it is still spoken for"
            );
            assert!(sell(&s, &row, "s2", "40").is_err());
            says(&s, book, "s1", "sent", "canceled", Some("20"), Some("9.7"));
            let row = follow(&s, row.id);
            assert_eq!(now(&s), pair("80", "80"));
            assert!(matches!(
                to(&s, &row, ExitStatus::Sold),
                ExitMoved::Refused(_)
            ));
            sell(&s, &row, "s2", "80").unwrap();
            filled(&s, book, "s2", "80", "9.6");
            let row = follow(&s, row.id);
            assert_eq!(row.status, ExitStatus::Selling);
            assert_eq!(
                done(to(&s, &row, ExitStatus::Sold)).status,
                ExitStatus::Sold
            );
        }
    }

    #[test]
    fn only_a_sale_of_its_own_shares_can_be_written_for_a_stop() {
        let s = Store::open_in_memory().unwrap();
        let row = on(&s, Book::Paper, &usual());
        let row = done(fire(&s, &row, ExitSide::Stop));
        let mut bad = vec![
            order("x", "buy", "10"),
            order("x", "sell", "0"),
            order("x", "sell", "-5"),
        ];
        let mut other = order("x", "sell", "10");
        other.symbol = "F";
        let mut dollars = order("x", "sell", "10");
        dollars.notional = Some("50");
        let mut none = order("x", "sell", "10");
        none.qty = None;
        bad.extend([other, dollars, none]);
        for o in &bad {
            assert!(
                s.apaper_exit_sale(row.id, row.version, o, &t(5), |_| true)
                    .unwrap()
                    .is_err(),
                "{o:?}"
            );
        }
        assert!(
            s.apaper_exit_sale(
                row.id,
                row.version - 1,
                &order("x", "sell", "1"),
                &t(5),
                |_| true
            )
            .unwrap()
            .is_err()
        );
        assert!(
            s.apaper_exit_sale(99, 1, &order("x", "sell", "1"), &t(5), |_| true)
                .unwrap()
                .is_err()
        );
        assert_eq!(s.apaper_by_client(Book::Paper, "x").unwrap(), None);
        assert!(
            s.apaper_exits()
                .exit_row(row.id)
                .unwrap()
                .unwrap()
                .sales
                .is_empty()
        );
    }

    #[test]
    fn a_row_is_not_sold_while_a_buy_of_it_may_still_fill() {
        let s = Store::open_in_memory().unwrap();
        let row = on(&s, Book::Paper, &usual());
        let row = buy(&s, Book::Paper, "b2", "50", &usual(), Some(&row));
        says(&s, Book::Paper, "b2", "unclear", "", None, None);
        let row = done(fire(&s, &row, ExitSide::Stop));
        sell(&s, &row, "s1", "100").unwrap();
        filled(&s, Book::Paper, "s1", "100", "9.7");
        let row = follow(&s, row.id);
        assert_eq!(row.qty, "0");
        assert!(matches!(
            to(&s, &row, ExitStatus::Sold),
            ExitMoved::Refused(_)
        ));
        filled(&s, Book::Paper, "b2", "50", "9.8");
        let row = follow(&s, row.id);
        assert_eq!((row.status, row.qty.as_str()), (ExitStatus::Selling, "50"));
        assert!(matches!(
            to(&s, &row, ExitStatus::Sold),
            ExitMoved::Refused(_)
        ));
        sell(&s, &row, "s2", "50").unwrap();
        filled(&s, Book::Paper, "s2", "50", "9.6");
        let row = follow(&s, row.id);
        done(to(&s, &row, ExitStatus::Sold));
    }

    #[test]
    fn part_of_a_share_no_sale_can_take_does_not_hold_a_row_open() {
        let mut low = plan(leg("pct", "2"), None);
        (low.sale, low.no_lower) = ("no_lower".into(), Some("9.50".into()));
        let only = plan(None, leg("pct", "4"));
        let (stop, target) = (ExitSide::Stop, ExitSide::Target);
        for (p, side, now, asked, closes) in [
            (&low, stop, false, "100", true),
            (&low, stop, false, "99", false),
            (&low, stop, true, "100", false),
            (&only, target, false, "100", true),
            (&only, target, false, "99", false),
            // Its stop still sells the rest, at market in regular hours.
            (&usual(), stop, false, "100", false),
            (&usual(), target, false, "100", false),
        ] {
            let s = Store::open_in_memory().unwrap();
            let id = buy(&s, Book::Paper, "b1", "100.5", p, None).id;
            filled(&s, Book::Paper, "b1", "100.5", "10");
            let row = follow(&s, id);
            let mut row = done(fire(&s, &row, side));
            assert!(
                matches!(to(&s, &row, ExitStatus::Sold), ExitMoved::Refused(_)),
                "nothing sold yet"
            );
            if now {
                row = done(
                    s.apaper_exits()
                        .exit_sell_now(id, row.version, "", &t(4))
                        .unwrap(),
                );
            }
            sell(&s, &row, "s1", asked).unwrap();
            filled(&s, Book::Paper, "s1", asked, "10");
            let row = follow(&s, id);
            let x = to(&s, &row, ExitStatus::Sold);
            assert_eq!(
                matches!(x, ExitMoved::Done(_)),
                closes,
                "{p:?} {side:?} {now} {asked}"
            );
        }
    }

    #[test]
    fn a_finished_sale_that_does_not_say_how_much_it_sold_stays_unknown() {
        let s = Store::open_in_memory().unwrap();
        let row = on(&s, Book::Paper, &usual());
        let row = done(fire(&s, &row, ExitSide::Stop));
        sell(&s, &row, "s1", "100").unwrap();
        for filled in [None, Some("lots")] {
            says(&s, Book::Paper, "s1", "sent", "canceled", filled, None);
            let row = follow(&s, row.id);
            assert_eq!(
                (row.qty.as_str(), row.sales[0].state),
                ("0", ExitOrderState::Unknown)
            );
            assert!(matches!(
                to(&s, &row, ExitStatus::Sold),
                ExitMoved::Refused(_)
            ));
        }
    }

    #[test]
    fn a_stop_waits_for_the_target_s_sale_to_end_and_the_two_never_pass_what_is_covered() {
        let s = Store::open_in_memory().unwrap();
        let row = on(&s, Book::Paper, &usual());
        let row = done(fire(&s, &row, ExitSide::Target));
        sell(&s, &row, "s1", "100").unwrap();
        says(&s, Book::Paper, "s1", "sent", "new", Some("0"), None);
        let row = follow(&s, row.id);
        assert_eq!((row.qty.as_str(), row.free.as_str()), ("100", "0"));
        assert!(matches!(
            to(&s, &row, ExitStatus::On),
            ExitMoved::Refused(_)
        ));
        says(
            &s,
            Book::Paper,
            "s1",
            "sent",
            "canceled",
            Some("30"),
            Some("10.4"),
        );
        let row = follow(&s, row.id);
        let row = done(to(&s, &row, ExitStatus::On));
        assert_eq!((row.qty.as_str(), row.firing), ("70", None));
        let row = done(fire(&s, &row, ExitSide::Stop));
        assert!(sell(&s, &row, "s2", "71").is_err());
        sell(&s, &row, "s2", "70").unwrap();
        filled(&s, Book::Paper, "s2", "70", "9.7");
        let row = follow(&s, row.id);
        assert!(
            matches!(to(&s, &row, ExitStatus::On), ExitMoved::Refused(_)),
            "a stop once hit keeps selling"
        );
        done(to(&s, &row, ExitStatus::Sold));
    }

    #[test]
    fn turned_off_while_it_sells_no_new_live_sale_goes_but_the_owners_own() {
        for book in BOTH {
            let s = Store::open_in_memory().unwrap();
            let row = done(fire(&s, &on(&s, book, &usual()), ExitSide::Stop));
            let off = |r: &str| {
                s.apaper_exit_sale(row.id, row.version, &order(r, "sell", "100"), &t(5), |_| {
                    false
                })
                .unwrap()
            };
            assert_eq!(off("s1").is_ok(), book == Book::Paper);
            if book == Book::Live {
                assert_eq!(s.apaper_by_client(book, "s1").unwrap(), None);
                s.apaper_exits()
                    .exit_sell_now(row.id, row.version, "", &t(5))
                    .unwrap();
                assert!(off("s2").is_ok(), "Sell now is the owner's own order");
            }
        }
    }

    #[test]
    fn a_buy_changed_at_alpaca_never_ends_its_stop_without_a_word() {
        for book in BOTH {
            let s = Store::open_in_memory().unwrap();
            let id = buy(&s, book, "b1", "100", &usual(), None).id;
            says(&s, book, "b1", "sent", "replaced", Some("0"), None);
            let row = follow(&s, id);
            assert_eq!(row.status, ExitStatus::NeedsYou);
            assert!(row.detail.starts_with(CHANGED), "{}", row.detail);
            assert_eq!(follow(&s, id), row, "twice changes nothing");
            let row = done(to(&s, &row, ExitStatus::Ended));
            assert_eq!(row.status, ExitStatus::Ended);

            // Part filled first: those shares stay covered, and the rest is said.
            let id = buy(&s, book, "b2", "100", &usual(), None).id;
            says(&s, book, "b2", "sent", "replaced", Some("40"), Some("10"));
            let row = follow(&s, id);
            assert_eq!((row.status, row.qty.as_str()), (ExitStatus::On, "40"));
            assert_eq!(row.detail, CHANGED);
        }
    }

    #[test]
    fn selling_with_nothing_sent_goes_back_to_on() {
        let s = Store::open_in_memory().unwrap();
        let row = on(&s, Book::Paper, &usual());
        let row = done(fire(&s, &row, ExitSide::Stop));
        let row = done(to(&s, &row, ExitStatus::On));
        assert_eq!((row.status, row.firing), (ExitStatus::On, None));
    }

    #[test]
    fn sell_now_goes_at_market_with_no_floor_until_it_is_sold_or_stopped() {
        let s = Store::open_in_memory().unwrap();
        let mut p = plan(leg("pct", "2"), None);
        (p.sale, p.no_lower) = ("no_lower".into(), Some("9.50".into()));
        let row = on(&s, Book::Live, &p);
        let now = |r: &ExitRow| {
            s.apaper_exits()
                .exit_sell_now(r.id, r.version, "", &t(4))
                .unwrap()
        };
        assert_eq!(row.terms(row.sell_now), (p.clone(), row.prices.clone()));
        let first = done(now(&row));
        assert_eq!(
            (first.status, first.firing, first.sell_now),
            (ExitStatus::Selling, Some(ExitSide::Stop), true)
        );
        let (terms, prices) = first.terms(first.sell_now);
        assert_eq!((terms.sale.as_str(), terms.no_lower), ("market", None));
        assert_eq!(prices.floor, None);
        assert_eq!(first.plan, p, "the plan itself stays");
        assert_eq!(
            now(&row),
            ExitMoved::Lost(Box::new(first.clone())),
            "tapped twice"
        );
        // Stopped and resumed, it is the plan's own sale again.
        let row = done(to(&s, &first, ExitStatus::NeedsYou));
        assert!(row.sell_now);
        assert!(matches!(now(&row), ExitMoved::Lost(_)));
        let row = done(to(&s, &row, ExitStatus::On));
        assert_eq!((row.sell_now, row.firing), (false, None));
        // One that already sells goes on as Sell now, and still waits for its open sale.
        let row = done(fire(&s, &row, ExitSide::Stop));
        sell(&s, &row, "s1", "60").unwrap();
        let more = done(now(&row));
        assert_eq!((more.version, more.sell_now), (row.version, true));
        assert!(sell(&s, &more, "s2", "40").is_err());
    }

    #[test]
    fn sell_now_works_with_only_a_target_and_takes_over_its_sale() {
        let s = Store::open_in_memory().unwrap();
        let row = on(&s, Book::Paper, &plan(None, leg("pct", "4")));
        assert!(matches!(
            fire(&s, &row, ExitSide::Stop),
            ExitMoved::Refused(_)
        ));
        let row = done(fire(&s, &row, ExitSide::Target));
        let row = done(
            s.apaper_exits()
                .exit_sell_now(row.id, row.version, "", &t(5))
                .unwrap(),
        );
        assert_eq!((row.firing, row.sell_now), (Some(ExitSide::Stop), true));
        sell(&s, &row, "s1", "100").unwrap();
        filled(&s, Book::Paper, "s1", "100", "9.9");
        let row = follow(&s, row.id);
        done(to(&s, &row, ExitStatus::Sold));
    }

    #[test]
    fn a_resumed_stop_can_sell_only_what_an_unknown_sale_did_not_ask_for() {
        let s = Store::open_in_memory().unwrap();
        let row = on(&s, Book::Paper, &usual());
        let row = done(fire(&s, &row, ExitSide::Stop));
        sell(&s, &row, "s1", "60").unwrap();
        let row = done(to(&s, &row, ExitStatus::NeedsYou));
        let row = done(to(&s, &row, ExitStatus::On));
        let row = done(fire(&s, &row, ExitSide::Stop));
        assert!(sell(&s, &row, "s2", "41").is_err());
        sell(&s, &row, "s2", "40").unwrap();
        filled(&s, Book::Paper, "s2", "40", "9.7");
        let row = follow(&s, row.id);
        assert_eq!(row.qty, "0");
        assert!(
            matches!(to(&s, &row, ExitStatus::Sold), ExitMoved::Refused(_)),
            "s1 is not known"
        );
    }

    #[test]
    fn a_state_moves_only_where_it_may_go() {
        use ExitStatus::*;
        let s = Store::open_in_memory().unwrap();
        let row = buy(&s, Book::Paper, "b1", "100", &usual(), None);
        let lost = |row: &ExitRow, all: &[ExitStatus]| {
            for st in all {
                assert!(
                    matches!(to(&s, row, *st), ExitMoved::Lost(_)),
                    "{:?} to {st:?}",
                    row.status
                );
            }
        };
        lost(&row, &[Waiting, On, Selling, NeedsYou, Sold]);
        assert!(matches!(fire(&s, &row, ExitSide::Stop), ExitMoved::Lost(_)));
        filled(&s, Book::Paper, "b1", "100", "10");
        let row = follow(&s, row.id);
        lost(&row, &[Waiting, On, Selling, Sold]);
        let row = done(fire(&s, &row, ExitSide::Stop));
        lost(&row, &[Waiting, Selling]);
        let kept = to(&s, &row, Ended);
        assert!(matches!(kept, ExitMoved::Refused(_)), "it covers shares");
        let row = done(to(&s, &row, NeedsYou));
        assert_eq!(row.detail, "words");
        lost(&row, &[Waiting, Selling, NeedsYou, Sold]);
        let row = done(to(&s, &row, Ended));
        lost(&row, &[Waiting, On, Selling, NeedsYou, Sold, Ended]);
        assert_eq!(
            s.apaper_exits().exit_rows(Book::Paper, None).unwrap(),
            vec![]
        );
        assert_eq!(
            s.apaper_exits()
                .exit_rows(Book::Paper, Some(&t(6)))
                .unwrap(),
            vec![row]
        );
        assert_eq!(
            s.apaper_exits()
                .exit_rows(Book::Paper, Some(&t(7)))
                .unwrap(),
            vec![]
        );
    }

    #[test]
    fn an_exit_sale_is_not_one_of_the_day_s_buys() {
        let s = Store::open_in_memory().unwrap();
        let row = on(&s, Book::Paper, &usual());
        let row = done(fire(&s, &row, ExitSide::Stop));
        sell(&s, &row, "s1", "100").unwrap();
        hold(&s, Book::Paper, "b2", "1");
        let two = Some((2, "2026-12-23T05:00:00.000Z"));
        let x = s
            .apaper_take_counted(Book::Paper, "b2", &t(1), |_| true, None, None, two)
            .unwrap();
        assert!(matches!(x, Taken::Sending(_)), "{x:?}");
    }

    #[test]
    fn a_trail_only_rises_and_never_raises_the_version() {
        let s = Store::open_in_memory().unwrap();
        let trail = plan(leg("trail_pct", "2"), None);
        let row = on(&s, Book::Paper, &trail);
        assert_eq!(
            (row.high.as_deref(), row.prices.stop.as_deref()),
            (Some("10"), Some("9.8"))
        );
        let high = |h: &str| s.apaper_exits().exit_high(row.id, h, &pricer).unwrap();
        let up = high("11").unwrap();
        assert_eq!(
            (up.version, up.prices.stop.as_deref()),
            (row.version, Some("10.78"))
        );
        for h in ["11", "10.5", "junk"] {
            assert_eq!(high(h), None, "{h}");
        }
        // Moved: a new distance from the same high.
        let wider = plan(leg("trail_pct", "10"), None);
        let row = done(
            s.apaper_exits()
                .exit_edit(row.id, up.version, &wider, &pricer, "")
                .unwrap(),
        );
        assert_eq!(
            (row.high.as_deref(), row.prices.stop.as_deref()),
            (Some("11"), Some("9.9"))
        );
        let still = plan(leg("price", "9.9"), None);
        let row = done(
            s.apaper_exits()
                .exit_edit(row.id, row.version, &still, &pricer, "")
                .unwrap(),
        );
        assert_eq!((row.high.as_deref(), high("12")), (None, None));
        assert!(matches!(
            s.apaper_exits()
                .exit_edit(row.id, row.version, &trail, &pricer, "")
                .unwrap(),
            ExitMoved::Refused(_)
        ));
    }

    #[test]
    fn a_new_trail_on_a_second_buy_counts_from_that_buy_s_own_fill() {
        let s = Store::open_in_memory().unwrap();
        let row = on(&s, Book::Paper, &plan(leg("pct", "30"), None));
        let trail = plan(leg("trail_pct", "5"), None);
        let row = buy(&s, Book::Paper, "b2", "100", &trail, Some(&row));
        filled(&s, Book::Paper, "b2", "100", "8");
        let row = follow(&s, row.id);
        assert_eq!(
            (row.entry.as_deref(), row.high.as_deref()),
            (Some("9"), Some("8"))
        );
        assert_eq!(
            row.prices.stop.as_deref(),
            Some("7.6"),
            "under the market, not 5% under the average"
        );
    }

    #[test]
    fn shares_sold_elsewhere_lower_the_cover_for_good_but_not_while_a_sale_is_open() {
        let s = Store::open_in_memory().unwrap();
        let row = on(&s, Book::Paper, &usual());
        let held = |h: &str| {
            let covered = s.apaper_exits().exit_row(row.id).unwrap().unwrap().qty;
            s.apaper_exits()
                .exit_held(row.id, &covered, h)
                .unwrap()
                .map(|r| (r.qty, r.version))
        };
        assert_eq!(held("150"), None);
        let old = s.apaper_exits().exit_held(row.id, "0", "0").unwrap();
        assert_eq!(old, None, "read before the buy filled");
        assert_eq!(held("junk"), None);
        assert_eq!(held("70"), Some(("70".into(), row.version)));
        assert_eq!(held("100"), None, "it stays lower");
        let now = done(fire(&s, &row, ExitSide::Stop));
        sell(&s, &now, "s1", "50").unwrap();
        filled(&s, Book::Paper, "s1", "50", "9.7");
        assert_eq!(held("20"), None, "that sale is not followed yet");
        assert_eq!(follow(&s, row.id).qty, "20");
        assert_eq!(held("20"), None);
        assert_eq!(held("0"), Some(("0".into(), now.version)));
    }

    #[test]
    fn a_stop_hit_ends_without_a_sale_only_when_its_shares_went_another_way() {
        use ExitStatus::Ended;
        let s = Store::open_in_memory().unwrap();
        let row = on(&s, Book::Paper, &usual());
        let row = done(fire(&s, &row, ExitSide::Stop));
        let end = || {
            to(
                &s,
                &s.apaper_exits().exit_row(row.id).unwrap().unwrap(),
                Ended,
            )
        };
        let kept = |why: &str| match end() {
            ExitMoved::Refused(_) => {}
            x => panic!("{why}: {x:?}"),
        };
        kept("it covers 100");
        sell(&s, &row, "s1", "100").unwrap();
        kept("its sale may sell them all");
        says(&s, Book::Paper, "s1", "refused", "", None, None);
        assert_eq!(follow(&s, row.id).qty, "100");
        kept("refused, so it still covers 100");
        s.apaper_exits()
            .exit_held(row.id, "100", "0")
            .unwrap()
            .unwrap();
        assert_eq!(done(end()).status, Ended);
        // Sold in part by its own sale: that one is sold, not ended.
        let row = buy(&s, Book::Paper, "b2", "100", &usual(), None);
        filled(&s, Book::Paper, "b2", "100", "10");
        let row = done(fire(&s, &follow(&s, row.id), ExitSide::Stop));
        sell(&s, &row, "s2", "100").unwrap();
        says(
            &s,
            Book::Paper,
            "s2",
            "sent",
            "canceled",
            Some("40"),
            Some("9.7"),
        );
        assert_eq!(follow(&s, row.id).qty, "60");
        s.apaper_exits()
            .exit_held(row.id, "60", "0")
            .unwrap()
            .unwrap();
        let now = s.apaper_exits().exit_row(row.id).unwrap().unwrap();
        assert!(matches!(to(&s, &now, Ended), ExitMoved::Refused(_)));
        done(to(&s, &now, ExitStatus::Sold));
    }

    #[test]
    fn a_stop_on_shares_already_held_starts_once_and_in_time() {
        for book in BOTH {
            let s = Store::open_in_memory().unwrap();
            let go = |r: &str, at: u32, on: bool| {
                s.apaper_exits()
                    .exit_protect(book, r, "8", &t(at), |_| on, &pricer)
                    .unwrap()
            };
            assert_eq!(go("p1", 1, true), Err(ExitNo::Unknown));
            keep(
                &s,
                book,
                "p1",
                &plan(leg("trail_pct", "5"), None),
                None,
                Some("40"),
            );
            assert_eq!(go("p1", 3000, true), Err(ExitNo::Expired));
            if book == Book::Live {
                assert_eq!(go("p1", 1, false), Err(ExitNo::LiveOff));
            }
            let row = *go("p1", 1, true).unwrap();
            assert_eq!((row.status, row.qty.as_str()), (ExitStatus::On, "40"));
            assert_eq!(
                (row.entry.as_deref(), row.high.as_deref()),
                (Some("10"), Some("8"))
            );
            assert_eq!(row.prices.stop.as_deref(), Some("7.6"));
            assert_eq!(go("p1", 2, true), Err(ExitNo::Spent));
            // More held shares join it, and that is the owner's change.
            keep(&s, book, "p2", &row.plan.clone(), Some(&row), Some("10"));
            let more = *go("p2", 2, true).unwrap();
            assert_eq!((more.qty.as_str(), more.version), ("50", row.version + 1));
            // A buy's plan cannot be started as held shares, nor the other way round.
            keep(&s, book, "b1", &usual(), None, None);
            assert_eq!(go("b1", 2, true), Err(ExitNo::Unknown));
        }
    }

    #[test]
    fn a_start_whose_prices_do_not_work_out_changes_nothing() {
        let s = Store::open_in_memory().unwrap();
        keep(
            &s,
            Book::Paper,
            "p1",
            &plan(leg("dollars", "10"), None),
            None,
            Some("40"),
        );
        let x = s
            .apaper_exits()
            .exit_protect(Book::Paper, "p1", "10", &t(1), |_| true, &pricer);
        assert_eq!(x.unwrap(), Err(ExitNo::Changed));
        assert!(
            s.apaper_exits()
                .exit_rows(Book::Paper, None)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn a_kept_plan_is_read_back_only_for_shares_already_held() {
        for book in BOTH {
            let s = Store::open_in_memory().unwrap();
            assert_eq!(s.apaper_exits().exit_kept("p1").unwrap(), None);
            keep(&s, book, "p1", &usual(), None, Some("40"));
            let want = ExitKept {
                book,
                account_key: KEY.into(),
                symbol: "AMD".into(),
                plan: usual(),
                about: "10.00".into(),
                qty: "40".into(),
            };
            assert_eq!(s.apaper_exits().exit_kept("p1").unwrap(), Some(want));
            keep(&s, book, "b1", &usual(), None, None);
            assert_eq!(s.apaper_exits().exit_kept("b1").unwrap(), None, "a buy's");
        }
    }

    #[test]
    fn a_sale_says_what_made_it() {
        for book in BOTH {
            let s = Store::open_in_memory().unwrap();
            let row = on(&s, book, &usual());
            assert_eq!(s.apaper_exits().exit_sale_of("b1").unwrap(), None, "a buy");
            let row = done(fire(&s, &row, ExitSide::Target));
            sell(&s, &row, "s1", "100").unwrap();
            let of = |r: &str| s.apaper_exits().exit_sale_of(r).unwrap();
            assert_eq!(of("s1"), Some((ExitSide::Target, false)));
            says(&s, book, "s1", "sent", "canceled", Some("0"), None);
            let row = follow(&s, row.id);
            let at = t(5);
            let now = s.apaper_exits().exit_sell_now(row.id, row.version, "", &at);
            sell(&s, &done(now.unwrap()), "s2", "100").unwrap();
            assert_eq!(of("s2"), Some((ExitSide::Stop, true)));
            assert_eq!(of("s1").unwrap().0, ExitSide::Target);
        }
    }

    #[test]
    fn turning_live_stops_off_ends_those_named_and_no_other_can_begin_to_sell() {
        let s = Store::open_in_memory().unwrap();
        let on_switch = |r: ExitSwitch| r.is_some_and(|x| x.0);
        s.apaper_exits()
            .set_exit_switch(true, ("me", &t(0), "sig"), &[], "")
            .unwrap();
        let row = on(&s, Book::Live, &usual());
        let paper = buy(&s, Book::Paper, "b2", "100", &usual(), None);
        filled(&s, Book::Paper, "b2", "100", "10");
        let paper = follow(&s, paper.id);
        let add = |symbol: &str, status: &str| {
            s.conn()
                .execute(
                    "INSERT INTO alpaca_exits (mode, account_key, symbol, status, base_qty, entry, about, stop_kind, stop_value, stop_price, sale, floor_pct, firing, created_at, since) \
                     VALUES ('live', ?1, ?2, ?3, '10', '10', '10', 'pct', '2', '9.8', 'market', 10, 'stop', 't', 't')",
                    [KEY, symbol, status],
                )
                .unwrap();
            s.conn().last_insert_rowid()
        };
        let (unnamed, selling) = (add("F", "on"), add("GM", "selling"));
        let ids = [row.id, paper.id, selling, 999];
        let (ended, left) = s
            .apaper_exits()
            .set_exit_switch(false, ("me", &t(9), "sig"), &ids, "Turned off.")
            .unwrap();
        assert_eq!(ended, vec![row.id]);
        assert_eq!(
            left.iter().map(|r| r.id).collect::<Vec<_>>(),
            vec![unnamed, selling]
        );
        let gone = s.apaper_exits().exit_row(row.id).unwrap().unwrap();
        assert_eq!(
            (gone.status, gone.detail.as_str()),
            (ExitStatus::Ended, "Turned off.")
        );
        assert_eq!(
            s.apaper_exits().exit_row(paper.id).unwrap().unwrap().status,
            ExitStatus::On
        );
        let other = &left[0];
        let m = s
            .apaper_exits()
            .exit_fire(
                other.id,
                other.version,
                ExitSide::Stop,
                "",
                &t(9),
                on_switch,
            )
            .unwrap();
        assert!(matches!(m, ExitMoved::Refused(_)), "{m:?}");
        let changes: Vec<_> = s
            .query_json(
                "SELECT before, after FROM changes WHERE what = 'alpaca_exit_live' ORDER BY id",
                &[],
            )
            .unwrap();
        assert_eq!(changes[1]["after"], "Stops for real money off");
        let (ended, left) = s
            .apaper_exits()
            .exits_off(Book::Paper, &[paper.id, unnamed], "Off.", &t(9))
            .unwrap();
        assert_eq!((ended, left), (vec![paper.id], vec![]));
        assert!(
            s.apaper_exits()
                .exit_row(unnamed)
                .unwrap()
                .unwrap()
                .status
                .open()
        );
    }

    #[test]
    fn the_usual_setup_is_kept_changed_and_cleared() {
        let s = Store::open_in_memory().unwrap();
        assert_eq!(s.exit_preset().unwrap(), None);
        s.set_exit_preset(Some(&usual()), "me", &t(1)).unwrap();
        assert_eq!(s.exit_preset().unwrap(), Some((Some(usual()), t(1))));
        s.set_exit_preset(None, "me", &t(2)).unwrap();
        assert_eq!(s.exit_preset().unwrap(), Some((None, t(2))));
    }

    #[test]
    fn a_look_is_kept_without_raising_the_version() {
        let s = Store::open_in_memory().unwrap();
        let row = on(&s, Book::Paper, &usual());
        s.apaper_exits()
            .exit_checked(row.id, &t(9), Some("9.95"), "Alpaca (all exchanges)")
            .unwrap();
        let seen = s.apaper_exits().exit_row(row.id).unwrap().unwrap();
        assert_eq!(
            (seen.checked_at, seen.bid.as_deref()),
            (Some(t(9)), Some("9.95"))
        );
        assert_eq!(seen.version, row.version);
    }
}
