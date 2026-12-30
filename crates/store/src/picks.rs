//! The user's own two lists, Day and Keep: ordinary watchlists, so whatever reads those reads
//! these, and every stock put on them stays in `watch_picks` after it left.

use std::collections::BTreeMap;

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

use super::{Store, WATCH_ITEMS_MAX, WATCH_KINDS, Watchlist};

/// What migration 66 adds.
#[cfg(test)]
pub(crate) const SCHEMA_66: &[&str] = &[
    "watch_roles",
    "watch_picks",
    "watch_picks_open",
    "stock_notes",
    "idx_stock_notes_symbol",
    "sqlite_autoindex_watch_roles_1",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// A stock leaves it by itself after two trading days.
    Day,
    /// It stays until it is taken off.
    Keep,
}

impl Role {
    pub const ALL: [Role; 2] = [Role::Day, Role::Keep];

    pub fn key(self) -> &'static str {
        match self {
            Role::Day => "day",
            Role::Keep => "keep",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Role::Day => "Day",
            Role::Keep => "Keep",
        }
    }
}

/// Where a stock goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum To {
    Role(Role),
    List(i64),
}

/// A stock on its way onto a list.
#[derive(Debug, Clone, Copy)]
pub struct Put<'a> {
    pub symbol: &'a str,
    pub kind: &'a str,
    pub by: &'a str,
    pub at: &'a str,
    /// The trading day it counts for.
    pub day: &'a str,
    pub price: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pick {
    pub symbol: String,
    pub day: String,
    pub added_at: String,
    pub price: Option<String>,
    pub kept_at: Option<String>,
    pub ended_at: Option<String>,
    pub ended_how: String,
}

fn role_id(c: &Connection, role: Role) -> rusqlite::Result<Option<i64>> {
    c.query_row(
        "SELECT r.list_id FROM watch_roles r JOIN watchlists l ON l.id = r.list_id WHERE r.role = ?1 AND l.deleted_at IS NULL",
        [role.key()],
        |r| r.get(0),
    )
    .optional()
}

/// The list of the role, made when there is none or it was deleted. It is not counted against
/// the most lists there may be: the button always works.
fn role_made(tx: &Transaction, role: Role, at: &str) -> Result<i64> {
    if let Some(id) = role_id(tx, role)? {
        return Ok(id);
    }
    let taken = |name: &str| -> rusqlite::Result<bool> {
        tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM watchlists WHERE deleted_at IS NULL AND name = ?1)",
            [name],
            |r| r.get(0),
        )
    };
    // A list the user made under that name is theirs: nothing drops off it.
    let mut name = role.name().to_string();
    let mut n = 1;
    while taken(&name)? {
        n += 1;
        name = format!("{} {n}", role.name());
    }
    tx.execute(
        "INSERT INTO watchlists (name, created_by, created_at, updated_at) VALUES (?1, 'program', ?2, ?2)",
        params![name, at],
    )?;
    let id = tx.last_insert_rowid();
    tx.execute(
        "INSERT INTO watch_roles (role, list_id) VALUES (?1, ?2) ON CONFLICT (role) DO UPDATE SET list_id = excluded.list_id",
        params![role.key(), id],
    )?;
    Ok(id)
}

/// After a stock came onto a list or left one: its pick opens, is marked kept, or ends.
pub(crate) fn follow_pick(c: &Connection, p: &Put, how: &str) -> rusqlite::Result<()> {
    let on = |role| -> rusqlite::Result<bool> {
        let Some(id) = role_id(c, role)? else {
            return Ok(false);
        };
        c.query_row(
            "SELECT EXISTS (SELECT 1 FROM watchlist_items WHERE watchlist_id = ?1 AND symbol = ?2)",
            params![id, p.symbol],
            |r| r.get(0),
        )
    };
    let (day, keep) = (on(Role::Day)?, on(Role::Keep)?);
    if !day && !keep {
        c.execute(
            "UPDATE watch_picks SET ended_at = ?2, ended_how = ?3 WHERE symbol = ?1 AND ended_at IS NULL",
            params![p.symbol, p.at, how],
        )?;
        return Ok(());
    }
    c.execute(
        "INSERT INTO watch_picks (symbol, day, added_at, added_by, price) SELECT ?1, ?2, ?3, ?4, ?5
         WHERE NOT EXISTS (SELECT 1 FROM watch_picks WHERE symbol = ?1 AND ended_at IS NULL)",
        params![p.symbol, p.day, p.at, p.by, p.price],
    )?;
    c.execute(
        "UPDATE watch_picks SET kept_at = CASE WHEN ?2 THEN COALESCE(kept_at, ?3) END WHERE symbol = ?1 AND ended_at IS NULL",
        params![p.symbol, keep, p.at],
    )?;
    Ok(())
}

/// Puts the stock at the foot of the list. One that is on it stays as it is.
fn put(tx: &Transaction, list: i64, p: &Put) -> Result<()> {
    let name: Option<String> = tx
        .query_row(
            "SELECT name FROM watchlists WHERE id = ?1 AND deleted_at IS NULL",
            [list],
            |r| r.get(0),
        )
        .optional()?;
    let Some(name) = name else {
        bail!("That list is gone.");
    };
    let (n, last, there): (i64, i64, bool) = tx.query_row(
        "SELECT COUNT(*), COALESCE(MAX(position), 0), COALESCE(MAX(symbol = ?2), 0) FROM watchlist_items WHERE watchlist_id = ?1",
        params![list, p.symbol],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    if there {
        return Ok(());
    }
    if n as usize >= WATCH_ITEMS_MAX {
        bail!("{name} is full: {n} stocks is the most a list holds. Take one off first.");
    }
    tx.execute(
        "INSERT INTO watchlist_items (watchlist_id, symbol, kind, position, added_by, added_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![list, p.symbol, p.kind, last + 1, p.by, p.at],
    )?;
    touch(tx, list, p.at)?;
    Ok(())
}

fn take_off(tx: &Transaction, list: i64, symbol: &str, at: &str) -> rusqlite::Result<()> {
    let n = tx.execute(
        "DELETE FROM watchlist_items WHERE watchlist_id = ?1 AND symbol = ?2",
        params![list, symbol],
    )?;
    if n > 0 {
        touch(tx, list, at)?;
    }
    Ok(())
}

fn touch(tx: &Transaction, list: i64, at: &str) -> rusqlite::Result<()> {
    tx.execute(
        "UPDATE watchlists SET updated_at = ?2 WHERE id = ?1",
        params![list, at],
    )?;
    Ok(())
}

impl Store {
    /// The id of each of the two lists that is there.
    pub fn watch_roles(&self) -> Result<Vec<(Role, i64)>> {
        let c = self.conn();
        let mut out = vec![];
        for role in Role::ALL {
            if let Some(id) = role_id(&c, role)? {
                out.push((role, id));
            }
        }
        Ok(out)
    }

    /// Day or Keep with its stocks; none while nothing was ever put on it.
    pub fn role_list(&self, role: Role) -> Result<Option<Watchlist>> {
        let id = role_id(&self.conn(), role)?;
        id.map_or(Ok(None), |id| self.watchlist(id))
    }

    /// Puts a stock on a list and takes it off those of `off`, all of it or nothing. The list of
    /// a role is made when it is not there.
    pub fn put_on_list(&self, p: &Put, to: To, off: &[To]) -> Result<Watchlist> {
        if !WATCH_KINDS.contains(&p.kind) {
            bail!("{:?} is not a kind of stock", p.kind);
        }
        let mut c = self.conn();
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let list = match to {
            To::Role(role) => role_made(&tx, role, p.at)?,
            To::List(id) => id,
        };
        put(&tx, list, p)?;
        for from in off {
            let id = match from {
                To::Role(role) => role_id(&tx, *role)?,
                To::List(id) => Some(*id),
            };
            if let Some(id) = id.filter(|id| *id != list) {
                take_off(&tx, id, p.symbol, p.at)?;
            }
        }
        follow_pick(&tx, p, "moved")?;
        tx.commit()?;
        drop(c);
        self.watchlist(list)?.context("the watchlist")
    }

    /// Takes a stock off a list, or off both Day and Keep.
    pub fn take_off_list(&self, p: &Put, list: Option<i64>) -> Result<()> {
        let mut c = self.conn();
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut from = vec![];
        match list {
            Some(id) => from.push(id),
            None => {
                for role in Role::ALL {
                    from.extend(role_id(&tx, role)?);
                }
            }
        }
        for id in from {
            take_off(&tx, id, p.symbol, p.at)?;
        }
        follow_pick(&tx, p, "removed")?;
        tx.commit()?;
        Ok(())
    }

    /// Lets go of the Day list's stocks that came before `before`. Gives those that left.
    pub fn day_list_over(&self, before: &str, at: &str) -> Result<Vec<String>> {
        let mut c = self.conn();
        let Some(id) = role_id(&c, Role::Day)? else {
            return Ok(vec![]);
        };
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let gone: Vec<String> = tx
            .prepare(
                "SELECT symbol FROM watchlist_items WHERE watchlist_id = ?1 AND added_at < ?2",
            )?
            .query_map(params![id, before], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        for symbol in &gone {
            take_off(&tx, id, symbol, at)?;
            let p = Put {
                symbol,
                kind: "stock or fund",
                by: "program",
                at,
                day: "",
                price: None,
            };
            follow_pick(&tx, &p, "over")?;
        }
        tx.commit()?;
        Ok(gone)
    }

    /// Every stock ever put on Day or Keep, the newest first.
    pub fn watch_picks(&self, most: usize) -> Result<Vec<Pick>> {
        let c = self.conn();
        let mut st = c.prepare(
            "SELECT symbol, day, added_at, price, kept_at, ended_at, ended_how FROM watch_picks ORDER BY id DESC LIMIT ?1",
        )?;
        let rows = st.query_map([most as i64], |r| {
            Ok(Pick {
                symbol: r.get(0)?,
                day: r.get(1)?,
                added_at: r.get(2)?,
                price: r.get(3)?,
                kept_at: r.get(4)?,
                ended_at: r.get(5)?,
                ended_how: r.get(6)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn set_stock_note(&self, symbol: &str, text: &str, at: &str) -> Result<()> {
        self.conn().execute(
            "INSERT INTO stock_notes (symbol, at, text) VALUES (?1, ?2, ?3)",
            params![symbol, at, text],
        )?;
        Ok(())
    }

    /// The newest note of each stock that has one.
    pub fn stock_notes(&self) -> Result<BTreeMap<String, String>> {
        let c = self.conn();
        let mut st = c.prepare(
            "SELECT symbol, text FROM stock_notes WHERE id IN (SELECT MAX(id) FROM stock_notes GROUP BY symbol) AND text <> ''",
        )?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

/// The row a plain change of a list leaves: who, when, and no price.
pub(crate) fn plain<'a>(symbol: &'a str, by: &'a str, at: &'a str) -> Put<'a> {
    Put {
        symbol,
        kind: "stock or fund",
        by,
        at,
        day: at.get(..10).unwrap_or(at),
        price: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: &str = "2026-12-28T15:00:00.000Z";
    const LATER: &str = "2026-12-28T16:00:00.000Z";

    fn p<'a>(symbol: &'a str, at: &'a str) -> Put<'a> {
        Put {
            symbol,
            kind: "stock or fund",
            by: "jeszie",
            at,
            day: "2026-12-28",
            price: Some("3.42"),
        }
    }

    fn on(s: &Store, role: Role) -> Vec<String> {
        let l = s.role_list(role).unwrap();
        l.map_or(vec![], |l| l.items.into_iter().map(|i| i.symbol).collect())
    }

    #[test]
    fn the_two_lists_are_made_by_the_first_stock_and_every_pick_is_kept() {
        let s = Store::open_in_memory().unwrap();
        assert_eq!(s.watch_roles().unwrap(), []);
        assert_eq!(s.watchlists().unwrap().len(), 1, "none before it is used");
        let l = s
            .put_on_list(&p("QMVR", AT), To::Role(Role::Day), &[])
            .unwrap();
        assert_eq!((l.name.as_str(), l.items.len()), ("Day", 1));
        assert_eq!(l.items[0].added_at, AT);
        // A second tap changes nothing.
        s.put_on_list(&p("QMVR", LATER), To::Role(Role::Day), &[])
            .unwrap();
        let picks = s.watch_picks(10).unwrap();
        assert_eq!(picks.len(), 1);
        assert_eq!(picks[0].added_at, AT);
        assert_eq!(picks[0].price.as_deref(), Some("3.42"));

        s.put_on_list(
            &p("QMVR", LATER),
            To::Role(Role::Keep),
            &[To::Role(Role::Day)],
        )
        .unwrap();
        assert_eq!(on(&s, Role::Day), [""; 0]);
        assert_eq!(on(&s, Role::Keep), ["QMVR"]);
        let picks = s.watch_picks(10).unwrap();
        assert_eq!(picks.len(), 1, "the same pick goes on");
        assert_eq!(picks[0].kept_at.as_deref(), Some(LATER));
        assert_eq!(picks[0].ended_at, None);

        s.take_off_list(&p("QMVR", LATER), None).unwrap();
        assert_eq!(on(&s, Role::Keep), [""; 0]);
        let picks = s.watch_picks(10).unwrap();
        assert_eq!(picks[0].ended_how, "removed");
        assert_eq!(picks[0].price.as_deref(), Some("3.42"));

        s.put_on_list(&p("QMVR", LATER), To::Role(Role::Day), &[])
            .unwrap();
        assert_eq!(s.watch_picks(10).unwrap().len(), 2, "a new pick");
    }

    #[test]
    fn only_the_day_list_lets_go_and_a_stock_put_back_is_there() {
        let s = Store::open_in_memory().unwrap();
        for (sym, at, role) in [
            ("OLD", AT, Role::Day),
            ("NEW", LATER, Role::Day),
            ("LONG", AT, Role::Keep),
        ] {
            s.put_on_list(&p(sym, at), To::Role(role), &[]).unwrap();
        }
        assert_eq!(s.day_list_over(LATER, LATER).unwrap(), ["OLD"]);
        assert_eq!(on(&s, Role::Day), ["NEW"]);
        assert_eq!(on(&s, Role::Keep), ["LONG"]);
        let old = s.watch_picks(10).unwrap().pop().unwrap();
        assert_eq!(
            (old.symbol.as_str(), old.ended_how.as_str()),
            ("OLD", "over")
        );
        assert!(s.day_list_over(LATER, LATER).unwrap().is_empty());
        s.put_on_list(&p("OLD", LATER), To::Role(Role::Day), &[])
            .unwrap();
        assert_eq!(on(&s, Role::Day), ["NEW", "OLD"]);
    }

    #[test]
    fn a_full_list_leaves_the_stock_where_it_was() {
        let s = Store::open_in_memory().unwrap();
        let mine = s.create_watchlist("Mine", "jeszie").unwrap().id;
        for i in 0..WATCH_ITEMS_MAX {
            s.add_watch_item(mine, &format!("F{i}"), "stock", "jeszie")
                .unwrap();
        }
        let day = To::Role(Role::Day);
        s.put_on_list(&p("QMVR", AT), day, &[]).unwrap();
        let e = s
            .put_on_list(&p("QMVR", LATER), To::List(mine), &[day])
            .unwrap_err();
        assert!(e.to_string().starts_with("Mine is full"), "{e}");
        assert_eq!(on(&s, Role::Day), ["QMVR"]);
        assert_eq!(s.watch_picks(10).unwrap()[0].ended_at, None);
        assert!(
            s.put_on_list(&p("QMVR", LATER), To::List(999), &[day])
                .is_err()
        );
        assert_eq!(on(&s, Role::Day), ["QMVR"]);
    }

    #[test]
    fn a_move_to_a_list_of_the_user_ends_the_pick() {
        let s = Store::open_in_memory().unwrap();
        let mine = s.create_watchlist("Mine", "jeszie").unwrap().id;
        let day = To::Role(Role::Day);
        s.put_on_list(&p("QMVR", AT), day, &[]).unwrap();
        let l = s
            .put_on_list(&p("QMVR", LATER), To::List(mine), &[day])
            .unwrap();
        assert_eq!(l.items.len(), 1);
        assert_eq!(on(&s, Role::Day), [""; 0]);
        assert_eq!(s.watch_picks(10).unwrap()[0].ended_how, "moved");
        // Onto the list it is on: it stays there.
        s.put_on_list(&p("QMVR", LATER), To::List(mine), &[To::List(mine)])
            .unwrap();
        assert_eq!(s.watchlist(mine).unwrap().unwrap().items.len(), 1);
    }

    #[test]
    fn a_deleted_list_is_made_again_and_the_user_s_own_day_is_left_alone() {
        let s = Store::open_in_memory().unwrap();
        let own = s.create_watchlist("Day", "jeszie").unwrap().id;
        s.add_watch_item(own, "MINE", "stock", "jeszie").unwrap();
        let day = To::Role(Role::Day);
        let l = s.put_on_list(&p("QMVR", AT), day, &[]).unwrap();
        assert_eq!(l.name, "Day 2");
        assert!(s.day_list_over("2099", LATER).unwrap() == ["QMVR"]);
        assert_eq!(s.watchlist(own).unwrap().unwrap().items.len(), 1);
        s.put_on_list(&p("QMVR", LATER), day, &[]).unwrap();
        assert!(s.delete_watchlist(l.id).unwrap());
        assert_eq!(s.watch_picks(1).unwrap()[0].ended_how, "removed");
        assert_eq!(s.role_list(Role::Day).unwrap(), None);
        let again = s.put_on_list(&p("QMVR", LATER), day, &[]).unwrap();
        assert_eq!((again.name.as_str(), again.items.len()), ("Day 2", 1));
        assert_ne!(again.id, l.id);
    }

    #[test]
    fn the_plain_way_onto_a_list_keeps_the_pick_too() {
        let s = Store::open_in_memory().unwrap();
        let l = s
            .put_on_list(&p("QMVR", AT), To::Role(Role::Day), &[])
            .unwrap();
        s.add_watch_item(l.id, "TYPED", "stock", "jeszie").unwrap();
        assert_eq!(s.watch_picks(1).unwrap()[0].symbol, "TYPED");
        s.remove_watch_item(l.id, "TYPED").unwrap();
        assert_eq!(s.watch_picks(1).unwrap()[0].ended_how, "removed");
        // The lists of others open no pick.
        s.add_watch_item(1, "SPY", "fund", "jeszie").unwrap();
        assert_eq!(s.watch_picks(9).unwrap().len(), 2);
    }

    #[test]
    fn the_two_lists_come_on_top_of_the_most_there_may_be() {
        let s = Store::open_in_memory().unwrap();
        while s.watchlists().unwrap().len() < super::super::WATCHLISTS_MAX {
            let n = s.watchlists().unwrap().len();
            s.create_watchlist(&format!("l{n}"), "jeszie").unwrap();
        }
        s.put_on_list(&p("QMVR", AT), To::Role(Role::Day), &[])
            .unwrap();
        assert_eq!(on(&s, Role::Day), ["QMVR"]);
    }

    #[test]
    fn the_newest_note_counts_and_an_empty_one_takes_it_away() {
        let s = Store::open_in_memory().unwrap();
        s.set_stock_note("QMVR", "first", AT).unwrap();
        s.set_stock_note("QMVR", "second", LATER).unwrap();
        s.set_stock_note("ABCD", "gone", AT).unwrap();
        s.set_stock_note("ABCD", "", LATER).unwrap();
        let n = s.stock_notes().unwrap();
        assert_eq!(n.len(), 1);
        assert_eq!(n["QMVR"], "second");
    }
}
