//! Bots typed in words: their rules, what set them off, and the pretend trades that followed.

use anyhow::Result;
use rusqlite::{OptionalExtension, Row, TransactionBehavior, params};

use super::Store;

/// The only mode there is so far: it watches and sends nothing.
pub const WATCH: &str = "watch";

/// What migration 64 adds.
#[cfg(test)]
pub(crate) const SCHEMA_64: &[&str] = &[
    "bots",
    "bots_keep_their_mode",
    "idx_bots_state",
    "bot_rules",
    "bot_numbers",
    "bot_signals",
    "bot_trades",
    "idx_bot_trades_state",
    "idx_bot_trades_bot",
    "bot_days",
    "sqlite_autoindex_bot_rules_1",
    "sqlite_autoindex_bot_numbers_1",
    "sqlite_autoindex_bot_signals_1",
    "sqlite_autoindex_bot_trades_1",
    "sqlite_autoindex_bot_days_1",
];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Bot {
    pub id: i64,
    pub name: String,
    pub said: String,
    pub state: String,
    pub mode: String,
    pub version: i64,
    pub message_id: Option<i64>,
    pub asked: String,
    pub day: String,
    pub started_at: Option<String>,
    pub ended_at: Option<String>,
    pub end_words: String,
    pub created_at: String,
    /// The rule of `version` and the paths filled in, as JSON; none while it is asking.
    pub rule: Option<String>,
    pub filled_in: Option<String>,
    /// The typed words the rule does not hold, as JSON.
    pub left_out: String,
}

/// A new bot, or what an answer made of an asking one. Without a rule it asks.
#[derive(Debug, Clone, Default)]
pub struct BotDraft<'a> {
    pub name: &'a str,
    pub said: &'a str,
    pub day: &'a str,
    pub message_id: Option<i64>,
    /// The rule and the paths filled in.
    pub rule: Option<(&'a str, &'a str)>,
    pub asked: &'a str,
    /// The typed words the rule does not hold, as JSON.
    pub left_out: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotNumbers {
    pub money: String,
    pub risk: String,
    pub day_loss: String,
    pub at_once: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotSignal {
    pub id: i64,
    pub bot_id: i64,
    pub version: i64,
    pub at: String,
    pub symbol: String,
    pub price: Option<String>,
    /// None while it waits for a clear price.
    pub did: Option<String>,
    pub words: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotTrade {
    pub id: i64,
    pub signal_id: i64,
    pub bot_id: i64,
    pub version: i64,
    pub symbol: String,
    pub shares: i64,
    pub limit_price: String,
    pub stop: Option<String>,
    pub target: Option<String>,
    pub in_price: String,
    pub in_at: String,
    pub high: String,
    pub out_price: Option<String>,
    pub out_at: Option<String>,
    pub out_why: Option<String>,
    pub kept_at: Option<String>,
    pub wish_at: Option<String>,
    pub words: String,
    /// The trading day its result counts in, and the price it counts from there.
    pub day: String,
    pub day_from: String,
    /// The bid as written in the last minutes it was looked at.
    pub last_bid: Option<String>,
}

/// A pretend buy to be written, and the room it was worked out for.
#[derive(Debug, Clone)]
pub struct BotBuy<'a> {
    pub signal_id: i64,
    pub shares: i64,
    pub limit_price: &'a str,
    pub stop: Option<&'a str>,
    pub target: Option<&'a str>,
    pub in_price: &'a str,
    pub at: &'a str,
    pub words: &'a str,
    /// How often the rule may buy, and how many trades may be open at once.
    pub times: i64,
    pub at_once: i64,
    /// The trades open when the shares were worked out.
    pub open: i64,
    /// The trading day it counts in.
    pub day: &'a str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BotBought {
    Bought(i64),
    /// The signal is settled, or its bot is no longer on with that rule.
    Gone,
    TimesFull,
    AtOnceFull,
    /// Another trade opened or closed meanwhile: work the shares out again.
    Changed,
}

const BOT: &str =
    "SELECT b.id, b.name, b.said, b.state, b.mode, b.rule_version, b.message_id, b.asked, b.day,
     b.started_at, b.ended_at, b.end_words, b.created_at, r.rule, r.filled_in, b.left_out
     FROM bots b LEFT JOIN bot_rules r ON r.bot_id = b.id AND r.version = b.rule_version";

const TRADE: &str = "SELECT id, signal_id, bot_id, rule_version, symbol, shares, limit_price, stop, target, in_price,
     in_at, high, out_price, out_at, out_why, kept_at, wish_at, words, day, day_from, last_bid
     FROM bot_trades";

fn bot_of(r: &Row) -> rusqlite::Result<Bot> {
    Ok(Bot {
        id: r.get(0)?,
        name: r.get(1)?,
        said: r.get(2)?,
        state: r.get(3)?,
        mode: r.get(4)?,
        version: r.get(5)?,
        message_id: r.get(6)?,
        asked: r.get(7)?,
        day: r.get(8)?,
        started_at: r.get(9)?,
        ended_at: r.get(10)?,
        end_words: r.get(11)?,
        created_at: r.get(12)?,
        rule: r.get(13)?,
        filled_in: r.get(14)?,
        left_out: r.get(15)?,
    })
}

fn trade_of(r: &Row) -> rusqlite::Result<BotTrade> {
    Ok(BotTrade {
        id: r.get(0)?,
        signal_id: r.get(1)?,
        bot_id: r.get(2)?,
        version: r.get(3)?,
        symbol: r.get(4)?,
        shares: r.get(5)?,
        limit_price: r.get(6)?,
        stop: r.get(7)?,
        target: r.get(8)?,
        in_price: r.get(9)?,
        in_at: r.get(10)?,
        high: r.get(11)?,
        out_price: r.get(12)?,
        out_at: r.get(13)?,
        out_why: r.get(14)?,
        kept_at: r.get(15)?,
        wish_at: r.get(16)?,
        words: r.get(17)?,
        day: r.get(18)?,
        day_from: r.get(19)?,
        last_bid: r.get(20)?,
    })
}

impl Store {
    pub fn bot_add(&self, d: &BotDraft, at: &str) -> Result<i64> {
        let mut c = self.conn();
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (state, version) = if d.rule.is_some() {
            ("draft", 1)
        } else {
            ("asking", 0)
        };
        tx.execute(
            "INSERT INTO bots (name, said, state, mode, rule_version, message_id, asked, day, created_at,
             left_out) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                d.name, d.said, state, WATCH, version, d.message_id, d.asked, d.day, at, d.left_out
            ],
        )?;
        let id = tx.last_insert_rowid();
        if let Some((rule, filled)) = d.rule {
            tx.execute(
                "INSERT INTO bot_rules (bot_id, version, rule, filled_in, at) VALUES (?1, 1, ?2, ?3, ?4)",
                params![id, rule, filled, at],
            )?;
        }
        tx.commit()?;
        Ok(id)
    }

    /// Puts a new version on a bot that has not started. False when it has, or another version is
    /// there already.
    pub fn bot_redraft(&self, id: i64, version: i64, d: &BotDraft, at: &str) -> Result<bool> {
        let mut c = self.conn();
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let next = version + i64::from(d.rule.is_some());
        let state = if d.rule.is_some() { "draft" } else { "asking" };
        let n = tx.execute(
            "UPDATE bots SET name = ?3, said = ?4, state = ?5, rule_version = ?6, asked = ?7, day = ?8,
             message_id = COALESCE(?9, message_id), left_out = ?10
             WHERE id = ?1 AND rule_version = ?2 AND state IN ('asking', 'draft')",
            params![
                id, version, d.name, d.said, state, next, d.asked, d.day, d.message_id, d.left_out
            ],
        )?;
        if n == 0 {
            return Ok(false);
        }
        if let Some((rule, filled)) = d.rule {
            tx.execute(
                "INSERT INTO bot_rules (bot_id, version, rule, filled_in, at) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![id, next, rule, filled, at],
            )?;
        }
        tx.commit()?;
        Ok(true)
    }

    /// Starts a draft once: the second of two taps finds it on and gets false.
    pub fn bot_start(&self, id: i64, version: i64, at: &str) -> Result<bool> {
        let n = self.conn().execute(
            "UPDATE bots SET state = 'on', started_at = ?3
             WHERE id = ?1 AND rule_version = ?2 AND state = 'draft'",
            params![id, version, at],
        )?;
        Ok(n == 1)
    }

    /// Pauses one that is on, with what still waits of it, or puts a paused one on again.
    pub fn bot_pause(&self, id: i64, version: i64, pause: bool) -> Result<bool> {
        let (from, to) = if pause {
            ("on", "paused")
        } else {
            ("paused", "on")
        };
        let mut c = self.conn();
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let n = tx.execute(
            "UPDATE bots SET state = ?4 WHERE id = ?1 AND rule_version = ?2 AND state = ?3",
            params![id, version, from, to],
        )?;
        if n == 1 && pause {
            tx.execute(
                "UPDATE bot_signals SET did = 'no_buy', words = 'No buy: you paused it before a clear price.'
                 WHERE bot_id = ?1 AND did IS NULL",
                [id],
            )?;
        }
        tx.commit()?;
        Ok(n == 1)
    }

    /// Ends a started bot and what still waits of it. Its open trade goes on, or with `sell` goes
    /// out at the next price.
    pub fn bot_end(&self, id: i64, words: &str, sell: bool, at: &str) -> Result<bool> {
        let mut c = self.conn();
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let n = tx.execute(
            "UPDATE bots SET state = 'ended', ended_at = ?2, end_words = ?3
             WHERE id = ?1 AND state IN ('on', 'paused')",
            params![id, at, words],
        )?;
        if n == 1 {
            tx.execute(
                "UPDATE bot_signals SET did = 'no_buy', words = 'No buy: the bot ended before a clear price.'
                 WHERE bot_id = ?1 AND did IS NULL",
                [id],
            )?;
        }
        if sell {
            tx.execute(
                "UPDATE bot_trades SET wish_at = ?2 WHERE bot_id = ?1 AND state = 'open' AND wish_at IS NULL",
                params![id, at],
            )?;
        }
        tx.commit()?;
        Ok(n == 1)
    }

    /// The words of an ended bot, once its last trade is over.
    pub fn bot_end_words(&self, id: i64, words: &str) -> Result<()> {
        self.conn().execute(
            "UPDATE bots SET end_words = ?2 WHERE id = ?1 AND state = 'ended'",
            params![id, words],
        )?;
        Ok(())
    }

    /// Throws away one that never started.
    pub fn bot_gone(&self, id: i64) -> Result<bool> {
        let mut c = self.conn();
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let n = tx.execute(
            "DELETE FROM bots WHERE id = ?1 AND state IN ('asking', 'draft')",
            [id],
        )?;
        if n == 1 {
            tx.execute("DELETE FROM bot_rules WHERE bot_id = ?1", [id])?;
        }
        tx.commit()?;
        Ok(n == 1)
    }

    pub fn bot(&self, id: i64) -> Result<Option<Bot>> {
        let c = self.conn();
        let mut st = c.prepare_cached(&format!("{BOT} WHERE b.id = ?1"))?;
        Ok(st.query_row([id], bot_of).optional()?)
    }

    /// The bot whose question that chat message is.
    pub fn bot_asking(&self, message_id: i64) -> Result<Option<Bot>> {
        let c = self.conn();
        let sql = format!("{BOT} WHERE b.message_id = ?1 AND b.state = 'asking'");
        let mut st = c.prepare_cached(&sql)?;
        Ok(st.query_row([message_id], bot_of).optional()?)
    }

    /// Every bot that is not over, and those that ended since then; the newest first.
    pub fn bots(&self, ended_since: &str) -> Result<Vec<Bot>> {
        let c = self.conn();
        let mut st = c.prepare_cached(&format!(
            "{BOT} WHERE b.state != 'ended' OR b.ended_at >= ?1 ORDER BY b.id DESC LIMIT 200"
        ))?;
        let rows = st.query_map([ended_since], bot_of)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The bots a look is for: those that are on or paused, and those with a trade open.
    pub fn bots_watched(&self) -> Result<Vec<Bot>> {
        let c = self.conn();
        let mut st = c.prepare_cached(&format!(
            "{BOT} WHERE b.state IN ('on', 'paused')
             OR b.id IN (SELECT bot_id FROM bot_trades WHERE state = 'open') ORDER BY b.id"
        ))?;
        let rows = st.query_map([], bot_of)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn bot_numbers(&self) -> Result<Option<BotNumbers>> {
        let sql = "SELECT money, risk, day_loss, at_once FROM bot_numbers WHERE mode = ?1";
        let row = self.conn().query_row(sql, [WATCH], |r| {
            Ok(BotNumbers {
                money: r.get(0)?,
                risk: r.get(1)?,
                day_loss: r.get(2)?,
                at_once: r.get(3)?,
            })
        });
        Ok(row.optional()?)
    }

    pub fn set_bot_numbers(&self, n: &BotNumbers, at: &str) -> Result<()> {
        self.conn().execute(
            "INSERT INTO bot_numbers (mode, money, risk, day_loss, at_once, at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (mode) DO UPDATE SET money = excluded.money, risk = excluded.risk,
             day_loss = excluded.day_loss, at_once = excluded.at_once, at = excluded.at",
            params![WATCH, n.money, n.risk, n.day_loss, n.at_once, at],
        )?;
        Ok(())
    }

    /// Writes down what set a bot off. None when that signal is there already.
    pub fn bot_signal_add(&self, s: &BotSignal, key: &str) -> Result<Option<i64>> {
        let c = self.conn();
        let n = c.execute(
            "INSERT INTO bot_signals (bot_id, rule_version, signal_key, at, symbol, price, did, words)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) ON CONFLICT (bot_id, signal_key) DO NOTHING",
            params![s.bot_id, s.version, key, s.at, s.symbol, s.price, s.did, s.words],
        )?;
        Ok((n == 1).then(|| c.last_insert_rowid()))
    }

    /// Settles a signal that waited. False when it is settled already.
    pub fn bot_signal_over(&self, id: i64, did: &str, words: &str) -> Result<bool> {
        let n = self.conn().execute(
            "UPDATE bot_signals SET did = ?2, words = ?3 WHERE id = ?1 AND did IS NULL",
            params![id, did, words],
        )?;
        Ok(n == 1)
    }

    /// After a start: what waited for a price when the program stopped was missed.
    pub fn bot_signals_missed(&self, words: &str) -> Result<usize> {
        Ok(self.conn().execute(
            "UPDATE bot_signals SET did = 'missed', words = ?1 WHERE did IS NULL",
            [words],
        )?)
    }

    pub fn bot_signals(&self, bot_id: i64) -> Result<Vec<BotSignal>> {
        let c = self.conn();
        let mut st = c.prepare_cached(
            "SELECT id, bot_id, rule_version, at, symbol, price, did, words FROM bot_signals
             WHERE bot_id = ?1 ORDER BY id DESC LIMIT 200",
        )?;
        let rows = st.query_map([bot_id], |r| {
            Ok(BotSignal {
                id: r.get(0)?,
                bot_id: r.get(1)?,
                version: r.get(2)?,
                at: r.get(3)?,
                symbol: r.get(4)?,
                price: r.get(5)?,
                did: r.get(6)?,
                words: r.get(7)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The pretend buy of a signal: counted against how often the rule may buy and the trades at
    /// once, settled and written, all or nothing.
    pub fn bot_buy(&self, b: &BotBuy) -> Result<BotBought> {
        let mut c = self.conn();
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let on: Option<(i64, i64, String)> = tx
            .query_row(
                "SELECT s.bot_id, s.rule_version, s.symbol FROM bot_signals s JOIN bots b ON b.id = s.bot_id
                 WHERE s.id = ?1 AND s.did IS NULL AND b.state = 'on' AND b.rule_version = s.rule_version",
                [b.signal_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let Some((bot_id, version, symbol)) = on else {
            return Ok(BotBought::Gone);
        };
        let count = |sql: &str, v: &dyn rusqlite::ToSql| -> rusqlite::Result<i64> {
            tx.query_row(sql, [v], |r| r.get(0))
        };
        let bought = count("SELECT COUNT(*) FROM bot_trades WHERE bot_id = ?1", &bot_id)?;
        let sql = "SELECT COUNT(*) FROM bot_trades WHERE mode = ?1 AND state = 'open'";
        let open = count(sql, &WATCH)?;
        if bought >= b.times {
            return Ok(BotBought::TimesFull);
        }
        if open >= b.at_once {
            return Ok(BotBought::AtOnceFull);
        }
        if open != b.open {
            return Ok(BotBought::Changed);
        }
        tx.execute(
            "UPDATE bot_signals SET did = 'bought', price = ?2, words = ?3 WHERE id = ?1",
            params![b.signal_id, b.in_price, b.words],
        )?;
        tx.execute(
            "INSERT INTO bot_trades (signal_id, bot_id, rule_version, mode, symbol, shares, limit_price, stop, target,
             in_price, in_at, high, state, day, day_from)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?10, 'open', ?12, ?10)",
            params![
                b.signal_id, bot_id, version, WATCH, symbol, b.shares, b.limit_price, b.stop, b.target,
                b.in_price, b.at, b.day
            ],
        )?;
        let id = tx.last_insert_rowid();
        tx.commit()?;
        Ok(BotBought::Bought(id))
    }

    fn trades_where(&self, part: &str, v: &dyn rusqlite::ToSql) -> Result<Vec<BotTrade>> {
        let c = self.conn();
        let mut st = c.prepare_cached(&format!("{TRADE} WHERE {part} ORDER BY id"))?;
        let rows = st.query_map([v], trade_of)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn bot_trades(&self, bot_id: i64) -> Result<Vec<BotTrade>> {
        self.trades_where("bot_id = ?1", &bot_id)
    }

    pub fn bot_trade(&self, id: i64) -> Result<Option<BotTrade>> {
        Ok(self.trades_where("id = ?1", &id)?.pop())
    }

    /// The trades still open, and those that began or ended since then.
    pub fn bot_trades_since(&self, at: &str) -> Result<Vec<BotTrade>> {
        self.trades_where("state = 'open' OR in_at >= ?1 OR out_at >= ?1", &at)
    }

    /// Moves a trailing stop: the high it follows and the stop itself.
    pub fn bot_trade_high(&self, id: i64, high: &str, stop: Option<&str>) -> Result<()> {
        self.conn().execute(
            "UPDATE bot_trades SET high = ?2, stop = ?3 WHERE id = ?1 AND state = 'open'",
            params![id, high, stop],
        )?;
        Ok(())
    }

    /// The bid of an open trade, for the day after.
    pub fn bot_trade_bid(&self, id: i64, bid: &str) -> Result<()> {
        self.conn().execute(
            "UPDATE bot_trades SET last_bid = ?2 WHERE id = ?1 AND state = 'open'",
            params![id, bid],
        )?;
        Ok(())
    }

    /// A trade kept overnight counts in another day now, and from another price.
    pub fn bot_trade_day(&self, id: i64, day: &str, from: &str) -> Result<()> {
        self.conn().execute(
            "UPDATE bot_trades SET day = ?2, day_from = ?3 WHERE id = ?1 AND state = 'open'",
            params![id, day, from],
        )?;
        Ok(())
    }

    pub fn bot_trade_words(&self, id: i64, words: &str) -> Result<()> {
        self.conn().execute(
            "UPDATE bot_trades SET words = ?2 WHERE id = ?1",
            params![id, words],
        )?;
        Ok(())
    }

    /// The rule is over and the trade's stop goes on.
    pub fn bot_trade_kept(&self, id: i64, at: &str) -> Result<()> {
        self.conn().execute(
            "UPDATE bot_trades SET kept_at = ?2, target = NULL WHERE id = ?1 AND state = 'open' AND kept_at IS NULL",
            params![id, at],
        )?;
        Ok(())
    }

    /// Ends a trade at the bid seen. False when it is over already.
    pub fn bot_trade_over(&self, id: i64, price: &str, why: &str, at: &str) -> Result<bool> {
        let n = self.conn().execute(
            "UPDATE bot_trades SET state = 'over', out_price = ?2, out_why = ?3, out_at = ?4
             WHERE id = ?1 AND state = 'open'",
            params![id, price, why, at],
        )?;
        Ok(n == 1)
    }

    /// When that day's loss was reached, if it was.
    pub fn bot_day_hit(&self, day: &str) -> Result<Option<String>> {
        let sql = "SELECT limit_hit_at FROM bot_days WHERE mode = ?1 AND day = ?2";
        Ok(self
            .conn()
            .query_row(sql, [WATCH, day], |r| r.get(0))
            .optional()?)
    }

    pub fn set_bot_day_hit(&self, day: &str, at: &str) -> Result<()> {
        self.conn().execute(
            "INSERT INTO bot_days (mode, day, limit_hit_at) VALUES (?1, ?2, ?3) ON CONFLICT DO NOTHING",
            [WATCH, day, at],
        )?;
        Ok(())
    }

    /// The user raised the day's loss: that is the way past a limit already reached.
    pub fn clear_bot_day_hit(&self, day: &str) -> Result<()> {
        self.conn().execute(
            "DELETE FROM bot_days WHERE mode = ?1 AND day = ?2",
            [WATCH, day],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RULE: BotDraft = BotDraft {
        name: "QMVR over $5.00",
        said: "Hey bot",
        day: "2026-12-04",
        message_id: None,
        rule: Some(("{\"a\":1}", "[]")),
        asked: "[]",
        left_out: "[\"half\"]",
    };

    fn signal(bot_id: i64) -> BotSignal {
        BotSignal {
            id: 0,
            bot_id,
            version: 1,
            at: "t1".into(),
            symbol: "QMVR".into(),
            price: Some("5.02".into()),
            did: None,
            words: "Over $5.00".into(),
        }
    }

    fn buy(signal_id: i64) -> BotBuy<'static> {
        BotBuy {
            signal_id,
            shares: 80,
            limit_price: "5.05",
            stop: Some("4.80"),
            target: Some("5.60"),
            in_price: "5.03",
            at: "t2",
            words: "Would have bought 80 at $5.03",
            times: 1,
            at_once: 3,
            open: 0,
            day: "2026-12-04",
        }
    }

    fn on(s: &Store) -> i64 {
        let id = s.bot_add(&RULE, "t0").unwrap();
        assert!(s.bot_start(id, 1, "t1").unwrap());
        id
    }

    #[test]
    fn two_starts_start_it_once_and_an_old_version_starts_nothing() {
        let s = Store::open_in_memory().unwrap();
        let id = s.bot_add(&RULE, "t0").unwrap();
        assert!(s.bot_redraft(id, 1, &RULE, "t1").unwrap());
        assert!(
            !s.bot_redraft(id, 1, &RULE, "t1").unwrap(),
            "an old version"
        );
        assert!(!s.bot_start(id, 1, "t2").unwrap());
        assert!(s.bot_start(id, 2, "t2").unwrap());
        assert!(!s.bot_start(id, 2, "t3").unwrap());
        let b = s.bot(id).unwrap().unwrap();
        assert_eq!(
            (b.state.as_str(), b.started_at.as_deref()),
            ("on", Some("t2"))
        );
        // Started, it is neither changed nor thrown away.
        assert!(!s.bot_redraft(id, 2, &RULE, "t4").unwrap());
        assert!(!s.bot_gone(id).unwrap());
    }

    #[test]
    fn a_question_answered_becomes_a_rule() {
        let s = Store::open_in_memory().unwrap();
        let ask = BotDraft {
            rule: None,
            asked: "[{}]",
            message_id: Some(8),
            ..RULE
        };
        let id = s.bot_add(&ask, "t0").unwrap();
        let b = s.bot(id).unwrap().unwrap();
        assert_eq!((b.state.as_str(), b.version, b.rule), ("asking", 0, None));
        assert_eq!(s.bot_asking(8).unwrap().map(|b| b.id), Some(id));
        assert_eq!(s.bot_asking(9).unwrap(), None);
        assert!(s.bot_redraft(id, 0, &RULE, "t1").unwrap());
        let b = s.bot(id).unwrap().unwrap();
        assert_eq!(
            (b.state.as_str(), b.version, b.message_id),
            ("draft", 1, Some(8))
        );
        assert_eq!(s.bot_asking(8).unwrap(), None, "answered");
        assert_eq!(b.rule.as_deref(), Some("{\"a\":1}"));
        assert_eq!(b.left_out, "[\"half\"]");
        assert!(s.bot_gone(id).unwrap());
        assert_eq!(s.bot(id).unwrap(), None);
    }

    #[test]
    fn a_bot_keeps_the_mode_it_was_made_with() {
        let s = Store::open_in_memory().unwrap();
        let id = on(&s);
        let c = s.conn();
        let e = c.execute("UPDATE bots SET mode = 'live' WHERE id = ?1", [id]);
        assert!(e.unwrap_err().to_string().contains("keeps its mode"));
        c.execute("UPDATE bots SET name = 'x' WHERE id = ?1", [id])
            .unwrap();
        drop(c);
        assert_eq!(s.bot(id).unwrap().unwrap().mode, WATCH);
    }

    #[test]
    fn one_signal_makes_one_trade_and_the_counts_hold() {
        let s = std::sync::Arc::new(Store::open_in_memory().unwrap());
        let id = on(&s);
        let first = s.bot_signal_add(&signal(id), "k").unwrap().unwrap();
        assert_eq!(s.bot_signal_add(&signal(id), "k").unwrap(), None);
        let two: Vec<_> = (0..2)
            .map(|_| {
                let s = s.clone();
                std::thread::spawn(move || s.bot_buy(&buy(first)).unwrap())
            })
            .collect();
        let mut got: Vec<_> = two.into_iter().map(|t| t.join().unwrap()).collect();
        got.sort_by_key(|g| *g == BotBought::Gone);
        assert!(matches!(got[0], BotBought::Bought(_)), "{got:?}");
        assert_eq!(got[1], BotBought::Gone);
        let trades = s.bot_trades(id).unwrap();
        assert_eq!(trades.len(), 1);
        assert_eq!((trades[0].high.as_str(), trades[0].shares), ("5.03", 80));
        let day = |t: &BotTrade| (t.day.clone(), t.day_from.clone(), t.last_bid.clone());
        let want = |d: &str, p: &str, b: Option<&str>| (d.into(), p.into(), b.map(String::from));
        assert_eq!(day(&trades[0]), want("2026-12-04", "5.03", None));
        s.bot_trade_bid(trades[0].id, "4.40").unwrap();
        s.bot_trade_day(trades[0].id, "2026-12-07", "4.40").unwrap();
        let kept = day(&s.bot_trades(id).unwrap()[0]);
        assert_eq!(kept, want("2026-12-07", "4.40", Some("4.40")));

        let again = s.bot_signal_add(&signal(id), "k2").unwrap().unwrap();
        assert_eq!(s.bot_buy(&buy(again)).unwrap(), BotBought::TimesFull);
        let more = |at_once, open| BotBuy {
            times: 2,
            at_once,
            open,
            ..buy(again)
        };
        assert_eq!(s.bot_buy(&more(1, 1)).unwrap(), BotBought::AtOnceFull);
        assert_eq!(s.bot_buy(&more(3, 0)).unwrap(), BotBought::Changed);
        assert!(s.bot_pause(id, 1, true).unwrap());
        assert_eq!(s.bot_buy(&more(3, 1)).unwrap(), BotBought::Gone);
        // The pause has settled the one that waited; a restart settles another bot's.
        assert_eq!(s.bot_signals_missed("Missed").unwrap(), 0);
        let other = on(&s);
        s.bot_signal_add(&signal(other), "k").unwrap().unwrap();
        assert_eq!(s.bot_signals_missed("Missed").unwrap(), 1);
        let did = |id| -> Vec<String> {
            let all = s.bot_signals(id).unwrap().into_iter();
            all.map(|s| s.did.unwrap_or_default()).collect()
        };
        assert_eq!(did(id), ["no_buy", "bought"]);
        assert_eq!(did(other), ["missed"]);
    }

    #[test]
    fn an_ended_bot_is_still_watched_while_its_trade_is_open() {
        let s = Store::open_in_memory().unwrap();
        let id = on(&s);
        let sig = s.bot_signal_add(&signal(id), "k").unwrap().unwrap();
        let BotBought::Bought(t) = s.bot_buy(&buy(sig)).unwrap() else {
            panic!("no trade");
        };
        assert!(s.bot_end(id, "Ended by you", true, "t3").unwrap());
        assert!(!s.bot_end(id, "again", false, "t4").unwrap());
        assert_eq!(s.bots_watched().unwrap().len(), 1);
        assert_eq!(s.bot_trades(id).unwrap()[0].wish_at.as_deref(), Some("t3"));
        assert!(s.bot_trade_over(t, "5.10", "ended by you", "t5").unwrap());
        assert!(!s.bot_trade_over(t, "5.20", "stop", "t6").unwrap());
        assert!(s.bots_watched().unwrap().is_empty());
        assert_eq!(s.bots("t2").unwrap().len(), 1);
        assert!(s.bots("t9").unwrap().is_empty());
        assert_eq!(s.bot_trades_since("t5").unwrap().len(), 1);
        assert!(s.bot_trades_since("t6").unwrap().is_empty());
    }

    #[test]
    fn the_days_limit_holds_for_its_day() {
        let s = Store::open_in_memory().unwrap();
        s.set_bot_day_hit("2026-12-04", "t1").unwrap();
        s.set_bot_day_hit("2026-12-04", "t2").unwrap();
        assert_eq!(s.bot_day_hit("2026-12-04").unwrap().as_deref(), Some("t1"));
        assert_eq!(s.bot_day_hit("2026-12-07").unwrap(), None);
        s.clear_bot_day_hit("2026-12-04").unwrap();
        assert_eq!(s.bot_day_hit("2026-12-04").unwrap(), None);
        let n = BotNumbers {
            money: "2000".into(),
            risk: "20".into(),
            day_loss: "60".into(),
            at_once: 3,
        };
        assert_eq!(s.bot_numbers().unwrap(), None);
        s.set_bot_numbers(&n, "t").unwrap();
        s.set_bot_numbers(&n, "t").unwrap();
        assert_eq!(s.bot_numbers().unwrap(), Some(n));
    }

    #[test]
    fn the_migration_only_adds() {
        let sql = crate::MIGRATIONS.iter().find(|(v, _)| *v == 64).unwrap().1;
        let sql: String = (sql.lines())
            .map(|l| l.split("--").next().unwrap_or(""))
            .collect::<Vec<_>>()
            .join("\n");
        for bad in ["ALTER ", "DROP ", "DELETE ", "INSERT "] {
            assert!(!sql.contains(bad), "{bad}");
        }
        for name in SCHEMA_64.iter().filter(|n| !n.starts_with("sqlite_")) {
            assert!(sql.contains(&format!("IF NOT EXISTS {name} ")), "{name}");
        }
    }
}
