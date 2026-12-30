use anyhow::Result;
use rusqlite::{OptionalExtension, params};

use super::{Store, insert_change_in, now};

pub const KALSHI_LIMITS_START: (i64, i64, i64) = (1000, 5000, 2000);

#[derive(Debug, Clone, PartialEq)]
pub struct KalshiIntent {
    pub site: String,
    pub account: String,
    pub client_order_id: String,
    pub kind: String,
    pub product: String,
    pub ticker: String,
    pub action: String,
    pub side: String,
    pub count: f64,
    pub price_cents: Option<f64>,
    pub opening: bool,
    pub at_risk_cents: i64,
    pub via: String,
    pub request: String,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct KalshiOrderRow {
    pub id: i64,
    pub site: String,
    pub account: String,
    pub client_order_id: String,
    pub kind: String,
    pub product: String,
    pub ticker: String,
    pub action: String,
    pub side: String,
    pub count: f64,
    pub price_cents: Option<f64>,
    pub opening: bool,
    pub at_risk_cents: i64,
    pub via: String,
    pub status: String,
    pub kalshi_order_id: Option<String>,
    pub filled: f64,
    pub answer: Option<String>,
    pub created_at: String,
    pub answered_at: Option<String>,
}

const ORDER_COLS: &str = "id, site, account, client_order_id, kind, product, ticker, action, side, count, price_cents, opening, at_risk_cents, via, status, kalshi_order_id, filled, answer, created_at, answered_at";

/// Not a stop's try that surely sold nothing.
const COUNTS: &str = "NOT (via = 'stop' AND (status IN ('rejected', 'not_placed') \
    OR (status = 'canceled' AND filled <= 0 AND COALESCE(answer, '') NOT LIKE 'read back:%')))";

fn order_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<KalshiOrderRow> {
    Ok(KalshiOrderRow {
        id: r.get(0)?,
        site: r.get(1)?,
        account: r.get(2)?,
        client_order_id: r.get(3)?,
        kind: r.get(4)?,
        product: r.get(5)?,
        ticker: r.get(6)?,
        action: r.get(7)?,
        side: r.get(8)?,
        count: r.get(9)?,
        price_cents: r.get(10)?,
        opening: r.get::<_, i64>(11)? != 0,
        at_risk_cents: r.get(12)?,
        via: r.get(13)?,
        status: r.get(14)?,
        kalshi_order_id: r.get(15)?,
        filled: r.get(16)?,
        answer: r.get(17)?,
        created_at: r.get(18)?,
        answered_at: r.get(19)?,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct KalshiEventCap {
    pub on: bool,
    pub max_cents: i64,
}

impl Default for KalshiEventCap {
    fn default() -> Self {
        KalshiEventCap {
            on: false,
            max_cents: 5000,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct KalshiLimits {
    pub per_order_cents: i64,
    pub total_cents: i64,
    pub daily_loss_cents: i64,
}

impl Default for KalshiLimits {
    fn default() -> Self {
        let (a, b, c) = KALSHI_LIMITS_START;
        KalshiLimits {
            per_order_cents: a,
            total_cents: b,
            daily_loss_cents: c,
        }
    }
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct KalshiStop {
    pub id: i64,
    pub site: String,
    pub account: String,
    pub product: String,
    pub ticker: String,
    pub side: String,
    pub count: f64,
    pub stop_cents: f64,
    pub slippage_cents: f64,
    pub from_order: String,
    pub status: String,
    pub order_coid: Option<String>,
    pub detail: String,
    pub created_at: String,
    pub updated_at: String,
}

const STOP_COLS: &str = "id, site, account, product, ticker, side, count, stop_cents, slippage_cents, from_order, status, order_coid, detail, created_at, updated_at";

fn stop_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<KalshiStop> {
    Ok(KalshiStop {
        id: r.get(0)?,
        site: r.get(1)?,
        account: r.get(2)?,
        product: r.get(3)?,
        ticker: r.get(4)?,
        side: r.get(5)?,
        count: r.get(6)?,
        stop_cents: r.get(7)?,
        slippage_cents: r.get(8)?,
        from_order: r.get(9)?,
        status: r.get(10)?,
        order_coid: r.get(11)?,
        detail: r.get(12)?,
        created_at: r.get(13)?,
        updated_at: r.get(14)?,
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct KalshiFill {
    pub fill_id: String,
    pub order_id: String,
    pub ticker: String,
    pub product: String,
    pub side: String,
    pub action: String,
    pub count: f64,
    pub price_cents: f64,
    pub fee_cents: f64,
    pub filled_at: String,
}

fn add_stop(c: &rusqlite::Connection, s: &KalshiStop) -> Result<i64> {
    let t = now();
    c.execute(
        "INSERT INTO kalshi_stops (site, account, product, ticker, side, count, stop_cents, slippage_cents, from_order, status, detail, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'armed', ?10, ?11, ?11)",
        params![
            s.site,
            s.account,
            s.product,
            s.ticker,
            s.side,
            s.count,
            s.stop_cents,
            s.slippage_cents,
            s.from_order,
            s.detail,
            t
        ],
    )?;
    Ok(c.last_insert_rowid())
}

impl Store {
    pub fn kalshi_intent(&self, i: &KalshiIntent) -> Result<i64> {
        self.kalshi_intent_with(i, None)
    }

    /// An order's row and the stop asked for with it, both or neither: a program that ends while
    /// the order is on its way still finds the stop.
    pub fn kalshi_intent_with(&self, i: &KalshiIntent, stop: Option<&KalshiStop>) -> Result<i64> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        tx.execute(
            "INSERT INTO kalshi_orders (site, account, client_order_id, kind, product, ticker, action, side, count, price_cents, opening, at_risk_cents, via, request, status, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, 'sending', ?15)",
            params![
                i.site,
                i.account,
                i.client_order_id,
                i.kind,
                i.product,
                i.ticker,
                i.action,
                i.side,
                i.count,
                i.price_cents,
                i.opening as i64,
                i.at_risk_cents,
                i.via,
                i.request,
                now()
            ],
        )?;
        let id = tx.last_insert_rowid();
        if let Some(s) = stop {
            add_stop(&tx, s)?;
        }
        tx.commit()?;
        Ok(id)
    }

    pub fn kalshi_answer(
        &self,
        coid: &str,
        status: &str,
        kalshi_order_id: Option<&str>,
        filled: Option<f64>,
        answer: &str,
    ) -> Result<()> {
        let n = self.conn().execute(
            "UPDATE kalshi_orders SET status = ?2, kalshi_order_id = COALESCE(?3, kalshi_order_id), \
             filled = COALESCE(?4, filled), answer = ?5, answered_at = ?6 WHERE client_order_id = ?1",
            params![coid, status, kalshi_order_id, filled, answer, now()],
        )?;
        anyhow::ensure!(n == 1, "no Kalshi order row {coid}");
        Ok(())
    }

    pub fn kalshi_order(&self, coid: &str) -> Result<Option<KalshiOrderRow>> {
        Ok(self
            .conn()
            .query_row(
                &format!("SELECT {ORDER_COLS} FROM kalshi_orders WHERE client_order_id = ?1"),
                params![coid],
                order_row,
            )
            .optional()?)
    }

    pub fn kalshi_orders(
        &self,
        site: &str,
        account: &str,
        statuses: &[&str],
        limit: i64,
    ) -> Result<Vec<KalshiOrderRow>> {
        let c = self.conn();
        let mut st = c.prepare(&format!(
            "SELECT {ORDER_COLS} FROM kalshi_orders WHERE site = ?1 AND account = ?2 ORDER BY id DESC LIMIT ?3"
        ))?;
        let rows = st
            .query_map(params![site, account, limit], order_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows
            .into_iter()
            .filter(|r| statuses.is_empty() || statuses.contains(&r.status.as_str()))
            .collect())
    }

    /// The newest orders, without a stop's tries that surely sold nothing: a stop that keeps
    /// trying leaves many, and they would push out the ones that went.
    pub fn kalshi_orders_that_count(
        &self,
        site: &str,
        account: &str,
        limit: i64,
    ) -> Result<Vec<KalshiOrderRow>> {
        let c = self.conn();
        let mut st = c.prepare(&format!(
            "SELECT {ORDER_COLS} FROM kalshi_orders WHERE site = ?1 AND account = ?2 \
             AND {COUNTS} ORDER BY id DESC LIMIT ?3"
        ))?;
        Ok(st
            .query_map(params![site, account, limit], order_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// The orders placed in a market after this one, oldest first, without a stop's tries that
    /// surely sold nothing.
    pub fn kalshi_orders_after(&self, o: &KalshiOrderRow) -> Result<Vec<KalshiOrderRow>> {
        let c = self.conn();
        let mut st = c.prepare(&format!(
            "SELECT {ORDER_COLS} FROM kalshi_orders WHERE site = ?1 AND account = ?2 \
             AND ticker = ?3 AND kind = 'place' AND id > ?4 AND {COUNTS} ORDER BY id"
        ))?;
        Ok(st
            .query_map(params![o.site, o.account, o.ticker, o.id], order_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn kalshi_limits(&self, site: &str, account: &str) -> Result<(KalshiLimits, bool)> {
        let row = self
            .conn()
            .query_row(
                "SELECT per_order_cents, total_cents, daily_loss_cents FROM kalshi_limits WHERE site = ?1 AND account = ?2",
                params![site, account],
                |r| {
                    Ok(KalshiLimits {
                        per_order_cents: r.get(0)?,
                        total_cents: r.get(1)?,
                        daily_loss_cents: r.get(2)?,
                    })
                },
            )
            .optional()?;
        Ok(match row {
            Some(l) => (l, true),
            None => (KalshiLimits::default(), false),
        })
    }

    pub fn set_kalshi_limits(
        &self,
        site: &str,
        account: &str,
        l: KalshiLimits,
        before: &str,
        after: &str,
        by: &str,
    ) -> Result<()> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        tx.execute(
            "INSERT INTO kalshi_limits (site, account, per_order_cents, total_cents, daily_loss_cents, set_by, set_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) ON CONFLICT (site, account) DO UPDATE SET \
             per_order_cents = ?3, total_cents = ?4, daily_loss_cents = ?5, set_by = ?6, set_at = ?7",
            params![
                site,
                account,
                l.per_order_cents,
                l.total_cents,
                l.daily_loss_cents,
                by,
                now()
            ],
        )?;
        insert_change_in(&tx, (&format!("kalshi_limits.{site}"), before, after, by))?;
        tx.commit()?;
        Ok(())
    }

    pub fn kalshi_event_cap(&self, site: &str, account: &str) -> Result<(KalshiEventCap, bool)> {
        let row = self
            .conn()
            .query_row(
                "SELECT on_, max_cents FROM kalshi_event_caps WHERE site = ?1 AND account = ?2",
                params![site, account],
                |r| {
                    Ok(KalshiEventCap {
                        on: r.get::<_, i64>(0)? != 0,
                        max_cents: r.get(1)?,
                    })
                },
            )
            .optional()?;
        Ok(match row {
            Some(cap) => (cap, true),
            None => (KalshiEventCap::default(), false),
        })
    }

    pub fn set_kalshi_event_cap(
        &self,
        site: &str,
        account: &str,
        cap: KalshiEventCap,
        before: &str,
        after: &str,
        by: &str,
    ) -> Result<()> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        tx.execute(
            "INSERT INTO kalshi_event_caps (site, account, on_, max_cents, set_by, set_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6) ON CONFLICT (site, account) DO UPDATE SET \
             on_ = ?3, max_cents = ?4, set_by = ?5, set_at = ?6",
            params![site, account, cap.on as i64, cap.max_cents, by, now()],
        )?;
        insert_change_in(
            &tx,
            (&format!("kalshi_event_caps.{site}"), before, after, by),
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn kalshi_rename_account(&self, site: &str, old: &str, new: &str) -> Result<()> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        for table in [
            "kalshi_orders",
            "kalshi_fills",
            "kalshi_stops",
            "kalshi_limits",
            "kalshi_event_caps",
            "kalshi_day_loss",
        ] {
            tx.execute(
                &format!(
                    "UPDATE OR IGNORE {table} SET account = ?3 WHERE site = ?1 AND account = ?2"
                ),
                params![site, old, new],
            )?;
        }
        if site == "live" {
            tx.execute(
                "UPDATE OR IGNORE kalshi_live_trading SET account = ?2 WHERE account = ?1",
                params![old, new],
            )?;
        }
        insert_change_in(
            &tx,
            (
                &format!("kalshi_account.{site}"),
                old,
                new,
                "the program: Kalshi's user id for this account",
            ),
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn kalshi_live_on(&self, account: &str) -> Result<bool> {
        Ok(self
            .conn()
            .query_row(
                "SELECT on_ FROM kalshi_live_trading WHERE account = ?1",
                params![account],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
            == Some(1))
    }

    pub fn set_kalshi_live(&self, account: &str, on: bool, by: &str) -> Result<()> {
        let was = self.kalshi_live_on(account)?;
        let mut c = self.conn();
        let tx = c.transaction()?;
        tx.execute(
            "INSERT INTO kalshi_live_trading (account, on_, set_by, set_at) VALUES (?1, ?2, ?3, ?4) \
             ON CONFLICT (account) DO UPDATE SET on_ = ?2, set_by = ?3, set_at = ?4",
            params![account, on as i64, by, now()],
        )?;
        let word = |b: bool| if b { "on" } else { "off" };
        insert_change_in(&tx, ("kalshi_live_trading", word(was), word(on), by))?;
        tx.commit()?;
        Ok(())
    }

    pub fn kalshi_live_off_all(&self, by: &str) -> Result<()> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        let n = tx.execute(
            "UPDATE kalshi_live_trading SET on_ = 0, set_by = ?1, set_at = ?2 WHERE on_ = 1",
            params![by, now()],
        )?;
        insert_change_in(
            &tx,
            (
                "kalshi_live_trading",
                if n > 0 { "on" } else { "off" },
                "off",
                by,
            ),
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn kalshi_add_stop(&self, s: &KalshiStop) -> Result<i64> {
        add_stop(&self.conn(), s)
    }

    /// Takes away the stop of an order that ended with nothing bought: it has nothing to watch.
    pub fn kalshi_stop_drop(&self, from_order: &str) -> Result<bool> {
        let n = self.conn().execute(
            "DELETE FROM kalshi_stops WHERE from_order = ?1 AND from_order != '' AND status = 'armed'",
            params![from_order],
        )?;
        Ok(n > 0)
    }

    /// The stop of a buy that ended filled in part covers what filled: its count only ever goes
    /// down here, and never to nothing.
    pub fn kalshi_stop_covers(&self, from_order: &str, filled: f64) -> Result<bool> {
        let n = self.conn().execute(
            "UPDATE kalshi_stops SET count = ?2 \
             WHERE from_order = ?1 AND from_order != '' AND ?2 > 0 AND count > ?2 AND status IN ('armed', 'firing')",
            params![from_order, filled],
        )?;
        Ok(n > 0)
    }

    pub fn kalshi_stops(&self, statuses: &[&str]) -> Result<Vec<KalshiStop>> {
        let c = self.conn();
        let mut st = c.prepare(&format!("SELECT {STOP_COLS} FROM kalshi_stops ORDER BY id"))?;
        let rows = st
            .query_map([], stop_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows
            .into_iter()
            .filter(|r| statuses.is_empty() || statuses.contains(&r.status.as_str()))
            .collect())
    }

    pub fn kalshi_stop_move(
        &self,
        id: i64,
        from: &str,
        to: &str,
        order_coid: Option<&str>,
        detail: &str,
    ) -> Result<bool> {
        self.kalshi_stop_move_at(id, from, to, order_coid, detail, chrono::Utc::now())
    }

    pub fn kalshi_stop_move_at(
        &self,
        id: i64,
        from: &str,
        to: &str,
        order_coid: Option<&str>,
        detail: &str,
        at: chrono::DateTime<chrono::Utc>,
    ) -> Result<bool> {
        let n = self.conn().execute(
            "UPDATE kalshi_stops SET status = ?3, order_coid = COALESCE(?4, order_coid), detail = ?5, updated_at = ?6 \
             WHERE id = ?1 AND status = ?2",
            params![id, from, to, order_coid, detail, super::stamp(at)],
        )?;
        Ok(n == 1)
    }

    pub fn kalshi_fill_seen(&self, site: &str, account: &str, f: &KalshiFill) -> Result<bool> {
        let n = self.conn().execute(
            "INSERT OR IGNORE INTO kalshi_fills (site, account, fill_id, order_id, ticker, product, side, action, count, price_cents, fee_cents, filled_at, seen_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                site,
                account,
                f.fill_id,
                f.order_id,
                f.ticker,
                f.product,
                f.side,
                f.action,
                f.count,
                f.price_cents,
                f.fee_cents,
                f.filled_at,
                now()
            ],
        )?;
        Ok(n == 1)
    }

    pub fn kalshi_day_loss(
        &self,
        site: &str,
        account: &str,
        day: &str,
        realised_cents: i64,
    ) -> Result<bool> {
        let c = self.conn();
        c.execute(
            "INSERT INTO kalshi_day_loss (site, account, day, realised_cents, read_at) VALUES (?1, ?2, ?3, ?4, ?5) \
             ON CONFLICT (site, account, day) DO UPDATE SET realised_cents = ?4, read_at = ?5",
            params![site, account, day, realised_cents, now()],
        )?;
        Ok(c.query_row(
            "SELECT told FROM kalshi_day_loss WHERE site = ?1 AND account = ?2 AND day = ?3",
            params![site, account, day],
            |r| r.get::<_, i64>(0),
        )? != 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn intent(coid: &str) -> KalshiIntent {
        KalshiIntent {
            site: "demo".into(),
            account: "a1".into(),
            client_order_id: coid.into(),
            kind: "place".into(),
            product: "prediction".into(),
            ticker: "KXT".into(),
            action: "buy".into(),
            side: "yes".into(),
            count: 1.0,
            price_cents: Some(40.0),
            opening: true,
            at_risk_cents: 41,
            via: "ticket".into(),
            request: "{}".into(),
        }
    }

    #[test]
    fn an_intent_is_written_once_and_answered() {
        let s = Store::open_in_memory().unwrap();
        s.kalshi_intent(&intent("jz-1")).unwrap();
        assert!(s.kalshi_intent(&intent("jz-1")).is_err());
        s.kalshi_answer("jz-1", "resting", Some("o1"), Some(0.0), "201")
            .unwrap();
        let r = s.kalshi_order("jz-1").unwrap().unwrap();
        assert_eq!(
            (r.status.as_str(), r.kalshi_order_id.as_deref()),
            ("resting", Some("o1"))
        );
        assert!(s.kalshi_answer("nope", "resting", None, None, "").is_err());
        assert_eq!(
            s.kalshi_orders("demo", "a1", &["resting"], 10)
                .unwrap()
                .len(),
            1
        );
        assert!(s.kalshi_orders("live", "a1", &[], 10).unwrap().is_empty());
    }

    #[test]
    fn a_stops_tries_that_sold_nothing_are_not_among_the_orders_that_count() {
        let s = Store::open_in_memory().unwrap();
        let keep = |coid: &str, via: &str, status: &str, filled: f64, answer: &str| {
            let mut i = intent(coid);
            i.via = via.into();
            s.kalshi_intent(&i).unwrap();
            if status != "sending" {
                s.kalshi_answer(coid, status, None, Some(filled), answer)
                    .unwrap();
            }
        };
        keep("hand-refused", "ticket", "rejected", 0.0, "");
        keep("sold", "stop", "executed", 2.0, "");
        keep("part", "stop", "canceled", 1.0, "");
        keep("not-known", "stop", "unknown", 0.0, "");
        keep("on-its-way", "stop", "sending", 0.0, "");
        keep("read-back", "stop", "canceled", 0.0, "read back: {}");
        for k in 0..5 {
            keep(&format!("no-{k}"), "stop", "rejected", 0.0, "refused");
            keep(&format!("off-{k}"), "stop", "not_placed", 0.0, "");
            keep(&format!("none-{k}"), "stop", "canceled", 0.0, "{}");
        }
        let all = s.kalshi_orders_that_count("demo", "a1", 6).unwrap();
        let named: Vec<&str> = all.iter().map(|r| r.client_order_id.as_str()).collect();
        assert_eq!(
            named,
            [
                "read-back",
                "on-its-way",
                "not-known",
                "part",
                "sold",
                "hand-refused"
            ]
        );
    }

    #[test]
    fn an_order_and_its_stop_are_kept_together_or_not_at_all() {
        let s = Store::open_in_memory().unwrap();
        let stop = KalshiStop {
            id: 0,
            site: "demo".into(),
            account: "a1".into(),
            product: "prediction".into(),
            ticker: "KXT".into(),
            side: "yes".into(),
            count: 5.0,
            stop_cents: 30.0,
            slippage_cents: 0.0,
            from_order: "jz-1".into(),
            status: String::new(),
            order_coid: None,
            detail: String::new(),
            created_at: String::new(),
            updated_at: String::new(),
        };
        s.kalshi_intent_with(&intent("jz-1"), Some(&stop)).unwrap();
        assert!(
            s.kalshi_intent_with(&intent("jz-1"), Some(&stop)).is_err(),
            "the same order again"
        );
        let count = || {
            let all = s.kalshi_stops(&["armed"]).unwrap();
            all.iter().map(|s| s.count).collect::<Vec<_>>()
        };
        assert_eq!(count(), [5.0]);
        for (filled, left) in [(0.0, 5.0), (7.0, 5.0), (3.0, 3.0)] {
            s.kalshi_stop_covers("jz-1", filled).unwrap();
            assert_eq!(count(), [left], "{filled} filled");
        }
        let other = KalshiStop {
            from_order: String::new(),
            ..stop
        };
        s.kalshi_add_stop(&other).unwrap();
        assert!(!s.kalshi_stop_drop("").unwrap());
        assert!(s.kalshi_stop_drop("jz-1").unwrap());
        assert_eq!(count(), [5.0]);
    }

    #[test]
    fn limits_start_at_ten_fifty_and_twenty_and_a_save_writes_a_change() {
        let s = Store::open_in_memory().unwrap();
        let (l, saved) = s.kalshi_limits("demo", "a1").unwrap();
        assert!(!saved);
        assert_eq!(
            (l.per_order_cents, l.total_cents, l.daily_loss_cents),
            (1000, 5000, 2000)
        );
        let n = s.count("changes").unwrap();
        let new = KalshiLimits {
            per_order_cents: 500,
            ..l
        };
        s.set_kalshi_limits("demo", "a1", new, "a", "b", "t")
            .unwrap();
        assert_eq!(s.kalshi_limits("demo", "a1").unwrap(), (new, true));
        assert!(!s.kalshi_limits("live", "a1").unwrap().1);
        assert_eq!(s.count("changes").unwrap(), n + 1);
    }

    #[test]
    fn the_event_cap_defaults_off_and_is_kept_per_site_and_account() {
        let s = Store::open_in_memory().unwrap();
        assert_eq!(
            s.kalshi_event_cap("demo", "a1").unwrap(),
            (KalshiEventCap::default(), false)
        );
        let cap = KalshiEventCap {
            on: true,
            max_cents: 7_500,
        };
        let n = s.count("changes").unwrap();
        s.set_kalshi_event_cap("demo", "a1", cap, "off", "on", "t")
            .unwrap();
        assert_eq!(s.kalshi_event_cap("demo", "a1").unwrap(), (cap, true));
        assert_eq!(
            s.kalshi_event_cap("live", "a1").unwrap(),
            (KalshiEventCap::default(), false)
        );
        assert_eq!(s.count("changes").unwrap(), n + 1);
    }

    #[test]
    fn live_trading_is_off_without_a_row_and_each_switch_is_a_change() {
        let s = Store::open_in_memory().unwrap();
        assert!(!s.kalshi_live_on("a1").unwrap());
        let n = s.count("changes").unwrap();
        s.set_kalshi_live("a1", true, "t").unwrap();
        assert!(s.kalshi_live_on("a1").unwrap());
        assert!(!s.kalshi_live_on("a2").unwrap());
        s.set_kalshi_live("a1", false, "t").unwrap();
        assert!(!s.kalshi_live_on("a1").unwrap());
        assert_eq!(s.count("changes").unwrap(), n + 2);
    }

    #[test]
    fn an_account_renamed_keeps_its_limits_switch_and_rows() {
        let s = Store::open_in_memory().unwrap();
        let l = KalshiLimits {
            per_order_cents: 300,
            ..KalshiLimits::default()
        };
        s.set_kalshi_limits("live", "key:a", l, "", "", "t")
            .unwrap();
        s.set_kalshi_limits("demo", "key:a", l, "", "", "t")
            .unwrap();
        let cap = KalshiEventCap {
            on: true,
            max_cents: 4_200,
        };
        s.set_kalshi_event_cap("live", "key:a", cap, "", "", "t")
            .unwrap();
        s.set_kalshi_event_cap("demo", "key:a", cap, "", "", "t")
            .unwrap();
        s.set_kalshi_live("key:a", true, "t").unwrap();
        let mut i = intent("jz-9");
        i.site = "live".into();
        i.account = "key:a".into();
        s.kalshi_intent(&i).unwrap();
        s.kalshi_rename_account("live", "key:a", "user:b").unwrap();
        assert_eq!(s.kalshi_limits("live", "user:b").unwrap(), (l, true));
        assert_eq!(s.kalshi_event_cap("live", "user:b").unwrap(), (cap, true));
        assert!(s.kalshi_live_on("user:b").unwrap());
        assert_eq!(s.kalshi_orders("live", "user:b", &[], 5).unwrap().len(), 1);
        assert!(s.kalshi_limits("demo", "key:a").unwrap().1);
        assert!(s.kalshi_event_cap("demo", "key:a").unwrap().1);
    }

    #[test]
    fn a_stop_fires_once_and_a_fill_is_kept_once() {
        let s = Store::open_in_memory().unwrap();
        let id = s
            .kalshi_add_stop(&KalshiStop {
                id: 0,
                site: "demo".into(),
                account: "a1".into(),
                product: "prediction".into(),
                ticker: "KXT".into(),
                side: "yes".into(),
                count: 2.0,
                stop_cents: 30.0,
                slippage_cents: 2.0,
                from_order: "jz-1".into(),
                status: String::new(),
                order_coid: None,
                detail: String::new(),
                created_at: String::new(),
                updated_at: String::new(),
            })
            .unwrap();
        assert_eq!(s.kalshi_stops(&["armed"]).unwrap().len(), 1);
        assert!(s.kalshi_stop_move(id, "armed", "firing", None, "").unwrap());
        assert!(!s.kalshi_stop_move(id, "armed", "firing", None, "").unwrap());
        let f = KalshiFill {
            fill_id: "f1".into(),
            order_id: "o1".into(),
            ticker: "KXT".into(),
            product: "prediction".into(),
            side: "yes".into(),
            action: "buy".into(),
            count: 1.0,
            price_cents: 40.0,
            fee_cents: 1.0,
            filled_at: "t".into(),
        };
        assert!(s.kalshi_fill_seen("live", "a1", &f).unwrap());
        assert!(!s.kalshi_fill_seen("live", "a1", &f).unwrap());
        assert!(!s.kalshi_day_loss("live", "a1", "2026-11-30", -500).unwrap());
        s.conn()
            .execute("UPDATE kalshi_day_loss SET told = 1", [])
            .unwrap();
        assert!(s.kalshi_day_loss("live", "a1", "2026-11-30", -700).unwrap());
    }
}
