//! Says when the scanner's own numbers cannot be right: no new prices, closes that do not agree,
//! relative volume that jumps. One line a day for each in Notices, and one when it is over.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use chrono::{DateTime, Duration, NaiveDate, Timelike, Utc};
use engine::calendar;
use serde_json::{Value, json};

use super::engine::State;
use super::feed::Tape;
use super::hod::MOVER_LISTS;
use super::pillars::previous_close;

const QUIET_AFTER: Duration = Duration::minutes(5);

const READ_WITHIN: Duration = Duration::minutes(10);
const CLOSES_APART: f64 = 0.05;
const CLOSES_LEAST: usize = 5;

const JUMP: f64 = 5.0;
/// One side of a jump is at least this.
const JUMP_LEAST: f64 = 1.0;
const JUMP_BACK: Duration = Duration::minutes(15);
const JUMPS_WITHIN: Duration = Duration::hours(1);
const JUMPS_LEAST: usize = 12;
const SAMPLE_EVERY: Duration = Duration::seconds(60);

const UP: f64 = 10.0;
const PRICES: std::ops::RangeInclusive<f64> = 2.0..=20.0;
const MOVERS_LEAST: usize = 5;
const MOVER_READ_WITHIN: Duration = Duration::minutes(5);
const UNREAD_AFTER: Duration = Duration::minutes(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Cause {
    Quiet,
    Close,
    Relvol,
}

impl Cause {
    fn key(self) -> &'static str {
        match self {
            Cause::Quiet => "quiet",
            Cause::Close => "close",
            Cause::Relvol => "relvol",
        }
    }

    fn over(self, at: &str) -> String {
        match self {
            Cause::Quiet => format!("The scanner has new prices again since {at}."),
            Cause::Close => {
                format!("Yesterday's closes on the scanner agree again since {at}.")
            }
            Cause::Relvol => format!("The scanner's relative volume is steady again since {at}."),
        }
    }
}

/// What a check is made of.
pub struct Seen<'a> {
    pub now: DateTime<Utc>,
    /// The scanner is on and the market open, before and after hours included.
    pub open: bool,
    /// The newest price, or the day's opening.
    pub price_at: DateTime<Utc>,
    pub st: &'a State,
    pub table: Option<&'a Value>,
}

#[derive(Debug, Default, PartialEq)]
pub struct Said {
    /// Key and words of a line for Notices: a key is said once.
    pub lines: Vec<(String, String)>,
    /// For the program's own notes only.
    pub notes: Vec<String>,
}

#[derive(Default)]
pub struct Guards {
    day: Option<NaiveDate>,
    /// Watching since: switched on, started or opened. Older prices say nothing.
    since: Option<DateTime<Utc>>,
    on: BTreeMap<Cause, String>,
    relvol: BTreeMap<String, VecDeque<(DateTime<Utc>, f64)>>,
    jumped: BTreeMap<String, DateTime<Utc>>,
    /// When a stock was first seen up, and those whose relative volume was read.
    up_since: BTreeMap<String, DateTime<Utc>>,
    relvol_read: BTreeSet<String>,
    movers_since: Option<DateTime<Utc>>,
    noted: BTreeSet<&'static str>,
}

fn clock(at: DateTime<Utc>) -> String {
    let (_, t) = calendar::ny(at);
    let half = if t.hour() < 12 { "am" } else { "pm" };
    format!("{}:{:02} {half}", (t.hour() + 11) % 12 + 1, t.minute())
}

impl Guards {
    /// For the scanner's light.
    pub fn faults(&self) -> Value {
        let on = self.on.iter().map(|(cause, words)| {
            let tone = if *cause == Cause::Quiet {
                "bad"
            } else {
                "warn"
            };
            json!({"tone": tone, "words": words})
        });
        on.collect()
    }

    pub fn check(&mut self, s: &Seen) -> Said {
        let mut said = Said::default();
        if !s.open {
            self.on.clear();
            self.since = None;
            return said;
        }
        let since = *self.since.get_or_insert(s.now);
        let day = calendar::scanner_day(s.now);
        if self.day != Some(day) {
            *self = Guards {
                day: Some(day),
                since: self.since,
                ..Default::default()
            };
        }
        self.take_rows(s);
        let price_at = s.price_at.max(since);
        let quiet = (s.now - price_at > QUIET_AFTER)
            .then(|| format!("No new prices since {}", clock(price_at)));
        let found = [
            (Cause::Quiet, quiet),
            (Cause::Close, closes_apart(s, day)),
            (Cause::Relvol, self.relvol_jumps(s.now)),
        ];
        for (cause, words) in found {
            let key = format!("scanner.{}.{day}", cause.key());
            match words {
                Some(words) => {
                    if !self.on.contains_key(&cause) {
                        said.lines.push((key, format!("Scanner: {words}.")));
                    }
                    self.on.insert(cause, words);
                }
                None if self.on.remove(&cause).is_some() => {
                    let over = cause.over(&clock(s.now));
                    said.lines.push((format!("{key}.over"), over));
                }
                None => {}
            }
        }
        for (key, words) in [
            ("movers", self.movers_unread(s)),
            ("relvol", self.relvol_unread(s.now)),
        ] {
            if let Some(words) = words
                && self.noted.insert(key)
            {
                said.notes.push(words);
            }
        }
        said
    }

    fn take_rows(&mut self, s: &Seen) {
        let rows = s.table.and_then(|t| t["rows"].as_array());
        for r in rows.into_iter().flatten() {
            let Some(sym) = r["symbol"].as_str() else {
                continue;
            };
            if r["change_pct"].as_f64().is_some_and(|c| c >= UP) {
                self.up_since.entry(sym.into()).or_insert(s.now);
            } else {
                self.up_since.remove(sym);
            }
            let Some(v) = r["relvol"].as_f64().filter(|v| v.is_finite()) else {
                continue;
            };
            self.relvol_read.insert(sym.into());
            let was = self.relvol.entry(sym.into()).or_default();
            while was.front().is_some_and(|(at, _)| s.now - *at > JUMP_BACK) {
                was.pop_front();
            }
            let jumps = |w: f64| {
                let (low, high) = (v.min(w), v.max(w));
                high >= JUMP_LEAST && high >= low * JUMP
            };
            if was.iter().any(|(_, w)| jumps(*w)) {
                self.jumped.insert(sym.into(), s.now);
                was.clear();
            }
            if was.back().is_none_or(|(at, _)| s.now - *at >= SAMPLE_EVERY) {
                was.push_back((s.now, v));
            }
        }
    }

    fn relvol_jumps(&mut self, now: DateTime<Utc>) -> Option<String> {
        self.jumped.retain(|_, at| now - *at <= JUMPS_WITHIN);
        let n = self.jumped.len();
        (n >= JUMPS_LEAST)
            .then(|| format!("Relative volume jumped on {n} stocks within an hour, check it"))
    }

    /// Stocks a market list has up, which no read has reached.
    fn movers_unread(&mut self, s: &Seen) -> Option<String> {
        let unread = s.st.syms.iter().filter(|(sym, x)| {
            let up = x.print.as_ref().is_some_and(|p| {
                p.change_pct.is_some_and(|c| c >= UP) && p.last.is_some_and(|l| PRICES.contains(&l))
            });
            let read = s.st.asked.get(*sym).and_then(|a| a.at);
            up && MOVER_LISTS.iter().any(|l| x.found_by.contains(l))
                && read.is_none_or(|at| s.now - at > MOVER_READ_WITHIN)
        });
        let n = unread.count();
        if n < MOVERS_LEAST {
            self.movers_since = None;
            return None;
        }
        let since = *self.movers_since.get_or_insert(s.now);
        (s.now - since >= UNREAD_AFTER)
            .then(|| format!("{n} movers of the market lists have no price of the last 5 minutes"))
    }

    fn relvol_unread(&self, now: DateTime<Utc>) -> Option<String> {
        let listed = self
            .up_since
            .iter()
            .filter(|(_, t)| now - **t > UNREAD_AFTER);
        let listed: Vec<&String> = listed.map(|(sym, _)| sym).collect();
        let unread = |sym: &&&String| !self.relvol_read.contains(**sym);
        let n = listed.iter().filter(unread).count();
        (n >= MOVERS_LEAST && n * 2 > listed.len()).then(|| {
            let of = listed.len();
            format!("relative volume was never read for {n} of {of} stocks up 10% or more")
        })
    }
}

/// The closes the % is measured from, against the last regular candle of the session before.
fn closes_apart(s: &Seen, day: NaiveDate) -> Option<String> {
    let before = (1..=10)
        .map(|n| day - Duration::days(n))
        .find(|d| calendar::is_trading_day(*d))?;
    let end = calendar::close_time(before);
    let end = calendar::ny_time(before, end.hour(), end.minute());
    let last_bar = end - Duration::minutes(5)..end;
    let (mut of, mut apart) = (0, 0);
    for x in s.st.syms.values() {
        let Some(p) = x
            .print
            .as_ref()
            .filter(|p| s.now - p.read_at <= READ_WITHIN)
        else {
            continue;
        };
        let bars = x.bars.as_ref().filter(|b| b.tape == Tape::Whole);
        let Some(bar) =
            bars.and_then(|b| b.candles.iter().rev().find(|c| last_bar.contains(&c.at)))
        else {
            continue;
        };
        let Some(close) = previous_close(Some(p), x.day.as_ref(), day).close else {
            continue;
        };
        of += 1;
        apart += usize::from((close / bar.close - 1.0).abs() > CLOSES_APART);
    }
    (apart >= CLOSES_LEAST && apart * 10 >= of)
        .then(|| format!("Yesterday's close looks wrong for {apart} of {of} stocks, check their %"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scanner::engine::{Asked, Sym};
    use crate::scanner::feed::{BarVolumes, CandleBar, Print};

    fn at(h: u32, m: u32) -> DateTime<Utc> {
        calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 15).unwrap(), h, m)
    }

    fn seen<'a>(st: &'a State, table: Option<&'a Value>, now: DateTime<Utc>) -> Seen<'a> {
        Seen {
            now,
            open: true,
            price_at: now,
            st,
            table,
        }
    }

    fn keys(s: &Said) -> Vec<&str> {
        s.lines.iter().map(|(k, _)| k.as_str()).collect()
    }

    #[test]
    fn quiet_prices_are_said_once_and_once_when_they_are_back() {
        let st = State::default();
        let mut g = Guards::default();
        let quiet = |now| Seen {
            price_at: at(5, 28),
            ..seen(&st, None, now)
        };
        g.check(&quiet(at(5, 28)));
        assert_eq!(g.check(&quiet(at(5, 33))), Said::default());
        let said = g.check(&quiet(at(5, 34)));
        assert_eq!(said.lines[0].1, "Scanner: No new prices since 5:28 am.");
        assert_eq!(keys(&said), ["scanner.quiet.2026-12-15"]);
        assert_eq!(g.faults()[0]["tone"], "bad");
        assert_eq!(g.check(&quiet(at(5, 40))), Said::default());
        let over = g.check(&seen(&st, None, at(5, 41)));
        assert_eq!(keys(&over), ["scanner.quiet.2026-12-15.over"]);
        assert_eq!(
            over.lines[0].1,
            "The scanner has new prices again since 5:41 am."
        );
        assert_eq!(g.faults(), json!([]));
        // A closed market is not quiet, and nothing is over then.
        g.check(&quiet(at(5, 50)));
        let shut = Seen {
            open: false,
            ..quiet(at(20, 1))
        };
        assert_eq!(g.check(&shut), Said::default());
        assert_eq!(g.faults(), json!([]));
        // Switched on again, it first gets its five minutes.
        g.check(&quiet(at(10, 12)));
        g.check(&quiet(at(10, 17)));
        assert_eq!(g.faults(), json!([]));
        g.check(&quiet(at(10, 18)));
        assert_eq!(g.faults()[0]["words"], "No new prices since 10:12 am");
    }

    fn stock(now: DateTime<Utc>, close: f64, last_candle: f64) -> Sym {
        let bar = CandleBar {
            at: calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 14).unwrap(), 15, 55),
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: last_candle,
            volume: 1.0,
        };
        Sym {
            print: Some(Print {
                symbol: "ABCD".into(),
                last: Some(6.0),
                bid: None,
                ask: None,
                prev_close: Some(close),
                change_pct: Some(20.0),
                volume: None,
                high: None,
                low: None,
                open: None,
                week52_high: None,
                week52_low: None,
                regular_last: None,
                print_at: Some(now),
                realtime: Some(true),
                exchange: None,
                asset_sub_type: None,
                source: "t",
                tape: Tape::Whole,
                read_at: now,
            }),
            bars: Some(BarVolumes {
                bars: vec![],
                candles: vec![bar],
                minutes: 5,
                source: "t",
                tape: Tape::Whole,
                read_at: now,
            }),
            ..Default::default()
        }
    }

    #[test]
    fn closes_that_do_not_agree_are_said_from_five_stocks_and_a_tenth() {
        let now = at(8, 30);
        let with = |bad: usize, good: usize| {
            let mut st = State::default();
            for i in 0..bad + good {
                let close = if i < bad { 5.6 } else { 5.1 };
                st.syms.insert(format!("QQ{i}"), stock(now, close, 5.0));
            }
            Guards::default().check(&seen(&st, None, now))
        };
        assert_eq!(with(4, 0), Said::default());
        assert_eq!(with(5, 46), Said::default());
        let said = with(5, 45);
        assert_eq!(keys(&said), ["scanner.close.2026-12-15"]);
        assert!(said.lines[0].1.contains("5 of 50 stocks"));
    }

    #[test]
    fn relative_volume_that_jumps_on_twelve_stocks_is_said() {
        let st = State::default();
        let table = |n: usize, v: f64| {
            let row = |i| json!({"symbol": format!("QQ{i}"), "relvol": v, "change_pct": 1.0});
            json!({"rows": (0..n).map(row).collect::<Vec<_>>()})
        };
        let run = |n, from: f64, to: f64, apart: u32| {
            let mut g = Guards::default();
            g.check(&seen(&st, Some(&table(n, from)), at(9, 0)));
            g.check(&seen(&st, Some(&table(n, to)), at(9, apart)))
        };
        assert_eq!(run(11, 0.4, 9.0, 5), Said::default());
        assert_eq!(
            run(12, 0.1, 0.9, 5),
            Said::default(),
            "both sides are small"
        );
        assert_eq!(
            run(12, 2.0, 9.0, 5),
            Said::default(),
            "less than five times"
        );
        assert_eq!(run(12, 0.4, 9.0, 16), Said::default(), "too far apart");
        assert_eq!(keys(&run(12, 0.4, 9.0, 5)), ["scanner.relvol.2026-12-15"]);
        assert_eq!(keys(&run(12, 9.0, 0.4, 5)), ["scanner.relvol.2026-12-15"]);
    }

    #[test]
    fn unread_movers_and_unread_relative_volume_go_to_the_notes_only() {
        let mut st = State::default();
        for i in 0..5 {
            let mut x = stock(at(9, 0), 5.0, 5.0);
            x.found_by.insert(MOVER_LISTS[0]);
            st.syms.insert(format!("QQ{i}"), x);
        }
        let row = |i| json!({"symbol": format!("QQ{i}"), "relvol": null, "change_pct": 20.0});
        let table = json!({"rows": (0..5).map(row).collect::<Vec<_>>()});
        let mut g = Guards::default();
        assert_eq!(g.check(&seen(&st, Some(&table), at(9, 0))), Said::default());
        let said = g.check(&seen(&st, Some(&table), at(9, 11)));
        assert_eq!((said.lines.len(), said.notes.len()), (0, 2));
        assert_eq!(g.faults(), json!([]));
        let again = g.check(&seen(&st, Some(&table), at(9, 30)));
        assert_eq!(again, Said::default(), "once a day");

        let read = Asked {
            at: Some(at(9, 10)),
            ..Default::default()
        };
        for i in 0..5 {
            st.asked.insert(format!("QQ{i}"), read.clone());
        }
        let mut g = Guards::default();
        g.check(&seen(&st, None, at(9, 0)));
        assert_eq!(g.check(&seen(&st, None, at(9, 12))), Said::default());
    }
}
