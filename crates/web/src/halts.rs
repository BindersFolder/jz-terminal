//! The trading halts in effect now, from Nasdaq's trade-halt list. Kept in memory and replaced whole
//! by every good read, so a halt clears when the list says trading resumed.

use std::collections::HashMap;

use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use chrono::{DateTime, Duration, Utc};
use news::{Halt, HaltList};
use serde_json::{Value, json};

use super::{Answer, App, Inner};
use alerts::Messenger;
use engine::OrderPort;

/// Nasdaq made the list longer ago than this: it is old.
pub const STALE_MIN: i64 = 3;
/// How long a halt is still shown after trading resumed.
pub const RESUMED_MIN: i64 = 10;
pub const SRC: &str = "Nasdaq's trade-halt list (nasdaqtrader.com), read once a minute";

#[derive(Default)]
pub struct Halts {
    /// The newest halt of each symbol.
    rows: HashMap<String, Halt>,
    /// When Nasdaq made the list held. Everything said from it is said as of then, not as of the read.
    as_of: Option<DateTime<Utc>>,
    /// The first try, while no list has been read.
    tried_at: Option<DateTime<Utc>>,
    /// What is missing from the list held, in words.
    short: Option<String>,
    failed: Option<String>,
}

/// The ending of a share class, preferred, warrant or unit in one form each; none when it is not known here.
fn ending(e: &str) -> Option<String> {
    Some(match e.as_bytes() {
        b"W" | b"WS" | b"WT" => "WS".into(),
        b"U" | b"UN" => "U".into(),
        b"PR" => "PR".into(),
        [b'P', c] | [b'P', b'R', c] if c.is_ascii_uppercase() => format!("PR{}", *c as char),
        // A right: how the list writes one is not known.
        b"R" => return None,
        [c] if c.is_ascii_uppercase() => e.to_string(),
        _ => return None,
    })
}

/// The names a symbol can have here, likeliest first, and whether its ending is known.
/// The list writes a preferred BW-A or CEQP-, a warrant SBEV.W, a unit SPCE= and a share class LGF.B.
/// Brokers write BW.PRA, SBEV/WS, SPCE.U and LGF B, and some write a share class LGF-B too.
fn names(symbol: &str) -> (Vec<String>, bool) {
    let s = symbol.trim().to_ascii_uppercase();
    let Some(at) = s.find(|c: char| !c.is_ascii_alphanumeric()) else {
        return (vec![s], true);
    };
    let (root, rest) = s.split_at(at);
    let mut chars = rest.chars();
    let mark = chars.next().unwrap_or_default();
    let end: String = chars
        .filter(|c| !matches!(c, ' ' | '.' | '/' | '-'))
        .collect();
    let mut ends: Vec<String> = match (mark, end.as_str()) {
        ('=', "") => vec!["U".into()],
        ('+', "") => vec!["WS".into()],
        ('-', "") => vec!["PR".into()],
        ('-', e) if e.len() == 1 => ending(&format!("PR{e}"))
            .into_iter()
            .chain(ending(e))
            .collect(),
        (' ' | '.' | '/' | '-', e) => ending(e).into_iter().collect(),
        _ => vec![],
    };
    let known = !ends.is_empty();
    if !known {
        ends.push(if matches!(mark, ' ' | '.' | '/' | '-') {
            end
        } else {
            rest.to_string()
        });
    }
    let all = ends.iter().map(|e| format!("{root} {e}")).collect();
    (all, known)
}

/// The list's reason codes in plain words (nasdaqtrader.com, Trade Halt Codes).
pub fn reason(code: &str) -> String {
    match code {
        "LUDP" | "M" => "volatility pause",
        "LUDS" => "volatility pause (straddle)",
        "T1" | "P" => "news pending",
        "T2" => "news released",
        "T3" => "news out, resume time set",
        "T5" => "paused after a 10% move",
        "T6" => "unusual market activity",
        "T7" => "quotes only, trading still paused",
        "T8" => "ETF halt",
        "T12" => "Nasdaq asked for information",
        "H4" => "does not meet listing rules",
        "H9" => "filings not current",
        "H10" => "SEC suspension",
        "H11" => "regulatory concern",
        "O1" => "operations halt",
        "D" => "removed from listing",
        "M1" => "corporate action",
        "M2" => "no quotes available",
        "IPO1" => "new listing, not trading yet",
        "IPOQ" => "new listing, quotes only",
        "IPOE" => "new listing, start put off",
        "MWC1" => "market-wide circuit breaker, level 1",
        "MWC2" => "market-wide circuit breaker, level 2",
        "MWC3" => "market-wide circuit breaker, level 3",
        "MWC0" => "market-wide circuit breaker, from the day before",
        "MWCQ" => "market-wide circuit breaker ending",
        "R1" | "R2" => "new issue available",
        "R4" | "C4" => "listing question settled",
        "R9" | "C9" => "filings question settled",
        "C3" => "company news not coming",
        "C11" => "another regulator's halt ended",
        "" => "no reason given",
        c => return format!("code {c}"),
    }
    .to_string()
}

fn row_json(h: &Halt, state: &str) -> Value {
    json!({
        "symbol": h.symbol,
        "state": state,
        "halted_at": h.halted_at.to_rfc3339(),
        "resume_at": h.trade_at.map(|t| t.to_rfc3339()),
        "code": h.code,
        "reason": reason(&h.code),
        "market": h.market,
    })
}

fn when(t: DateTime<Utc>) -> String {
    let (day, t) = engine::calendar::ny(t);
    format!(
        "{}, {} New York",
        day.format("%b %-d"),
        t.format("%-I:%M %p")
    )
}

impl Halts {
    /// `cut`: the text was longer than can be read. A list older than the one held (an old copy) is not taken.
    pub fn read(&mut self, list: HaltList, cut: bool, now: DateTime<Utc>) {
        let made = list.made_at.min(now);
        if self.as_of.is_some_and(|t| made < t) {
            self.failed = Some("the last read gave a list older than this one".into());
            return;
        }
        let (n, unread) = (list.rows.len(), list.unread);
        self.short = if cut {
            Some(format!(
                "the halts feed is longer than can be read: the newest {n} are shown"
            ))
        } else {
            (unread > 0).then(|| {
                format!(
                    "{unread} of the {} rows on Nasdaq's list could not be read",
                    n + unread
                )
            })
        };
        self.rows.clear();
        for h in list.rows {
            let k = names(&h.symbol).0.swap_remove(0);
            let newer = |old: &Halt| (h.halted_at, h.trade_at) > (old.halted_at, old.trade_at);
            if self.rows.get(&k).is_none_or(newer) {
                self.rows.insert(k, h);
            }
        }
        self.as_of = Some(made);
        self.failed = None;
    }

    /// The rows of the last good read stay, with their age.
    pub fn failed(&mut self, why: &str, now: DateTime<Utc>) {
        self.tried_at.get_or_insert(now);
        self.failed = Some(format!("the last read failed: {why}"));
    }

    pub fn stale(&self, now: DateTime<Utc>) -> bool {
        self.as_of.is_none_or(|t| old(t, now))
    }

    /// Since when there is no good list, once that is long enough to call it old. After a start, from the first try.
    pub fn out_since(&self, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
        self.as_of.or(self.tried_at).filter(|t| old(*t, now))
    }

    /// Trading resumed only once a list made at that time or later still says so: before it, the time is a
    /// plan that can be put off.
    fn state(&self, h: &Halt, now: DateTime<Utc>) -> Option<&'static str> {
        let Some(t) = h.trade_at else {
            return Some("halted");
        };
        if t > now {
            Some("resuming")
        } else if self.as_of.is_none_or(|made| made < t) {
            Some("due")
        } else {
            (now - t < Duration::minutes(RESUMED_MIN)).then_some("resumed")
        }
    }

    pub fn problem(&self, now: DateTime<Utc>) -> Option<String> {
        let aged = match self.as_of {
            None => self.failed.is_none().then(|| "not read yet".to_string()),
            Some(t) => old(t, now).then(|| format!("the list is old: Nasdaq made it {}", when(t))),
        };
        let all: Vec<String> = [self.failed.clone(), aged, self.short.clone()]
            .into_iter()
            .flatten()
            .collect();
        (!all.is_empty()).then(|| all.join("; "))
    }

    pub fn json(&self, now: DateTime<Utc>) -> Value {
        let mut rows: Vec<(&Halt, &str)> = self
            .rows
            .values()
            .filter_map(|h| self.state(h, now).map(|s| (h, s)))
            .collect();
        rows.sort_by(|(a, _), (b, _)| (b.halted_at, &a.symbol).cmp(&(a.halted_at, &b.symbol)));
        json!({
            "as_of": self.as_of.map(|t| t.to_rfc3339()),
            "stale": self.stale(now),
            "cut": self.short.is_some(),
            "problem": self.problem(now),
            "src": SRC,
            "rows": rows.into_iter().map(|(h, s)| row_json(h, s)).collect::<Vec<_>>(),
        })
    }

    pub fn of(&self, symbol: &str, now: DateTime<Utc>) -> Option<Value> {
        let said: Vec<(&Halt, &str)> = names(symbol)
            .0
            .iter()
            .filter_map(|k| self.rows.get(k))
            .filter_map(|h| self.state(h, now).map(|s| (h, s)))
            .collect();
        let (h, s) = said
            .iter()
            .find(|(_, s)| *s != "resumed")
            .or(said.first())?;
        Some(row_json(h, s))
    }

    /// Whether a symbol not on the list can be said to have no halt: the list is new and whole, and the
    /// symbol is one that can be looked for.
    pub fn vouches(&self, symbol: &str, now: DateTime<Utc>) -> bool {
        !self.stale(now) && self.short.is_none() && names(symbol).1
    }
}

fn old(t: DateTime<Utc>, now: DateTime<Utc>) -> bool {
    now - t > Duration::minutes(STALE_MIN)
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    /// A symbol's halt now, and whether the list behind it can be relied on.
    pub(crate) fn halt_now(&self, symbol: &str, now: DateTime<Utc>) -> (Option<Value>, Value) {
        let h = self.halts.lock().expect("halts");
        let about = json!({
            "read": h.vouches(symbol, now),
            "as_of": h.as_of.map(|t| t.to_rfc3339()),
            "problem": h.problem(now),
        });
        (h.of(symbol, now), about)
    }
}

/// Takes a halt list as its minute's read does.
#[doc(hidden)]
pub fn list_for_tests<P: OrderPort, M: Messenger + Clone>(app: &App<P, M>, list: HaltList) {
    let now = app.host.now();
    app.halts.lock().expect("halts").read(list, false, now);
}

pub async fn list<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    let v = app.halts.lock().expect("halts").json(app.host.now());
    Ok(Json(v))
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = include_str!("../../news/tests/fixtures/nasdaq_halts_now.xml");

    fn list(xml: &str) -> HaltList {
        let f = news::FEEDS
            .iter()
            .find(|f| f.code == "NASDAQ-HALTS")
            .unwrap();
        news::parse_halts(f, xml, false).unwrap()
    }
    /// The list as Nasdaq made it at a time.
    fn made(xml: &str, at: &str) -> HaltList {
        HaltList {
            made_at: ny(at),
            ..list(xml)
        }
    }
    /// A New York time on the fixture's day.
    fn ny(hms: &str) -> DateTime<Utc> {
        format!("2026-11-30T{hms}-05:00")
            .parse::<DateTime<Utc>>()
            .unwrap()
    }
    fn read(xml: &str, at: &str) -> Halts {
        let mut h = Halts::default();
        h.read(made(xml, at), false, ny(at));
        h
    }
    fn state_of(h: &Halts, sym: &str, at: &str) -> Value {
        h.of(sym, ny(at))
            .map_or(Value::Null, |v| v["state"].clone())
    }

    #[test]
    fn a_quote_time_alone_never_ends_a_halt() {
        let h = read(XML, "09:34:00");
        for at in ["09:34:00", "09:59:00", "15:00:00"] {
            assert_eq!(state_of(&h, "ABCD", at), "halted", "{at}");
        }
        let v = h.of("ABCD", ny("09:34:00")).unwrap();
        assert!(v["resume_at"].is_null(), "{v}");
        assert_eq!(v["reason"], "volatility pause");
        assert_eq!(state_of(&h, "QRST", "09:34:00"), "halted");
        assert_eq!(state_of(&h, "UVWX", "09:34:00"), "halted");
    }

    #[test]
    fn a_halt_clears_ten_minutes_after_its_trade_time_comes() {
        let mut h = read(XML, "09:34:00");
        assert_eq!(state_of(&h, "ABCD", "09:34:00"), "halted");
        let ended = XML.replacen(
            "<ndaq:ResumptionQuoteTime>09:32:59</ndaq:ResumptionQuoteTime>\n      <ndaq:ResumptionTradeTime />",
            "<ndaq:ResumptionQuoteTime>09:37:59</ndaq:ResumptionQuoteTime>\n      <ndaq:ResumptionTradeTime>09:42:59</ndaq:ResumptionTradeTime>",
            1,
        );
        assert_ne!(ended, XML);
        h.read(made(&ended, "09:43:30"), false, ny("09:44:00"));
        assert_eq!(state_of(&h, "ABCD", "09:44:00"), "resumed");
        assert_eq!(state_of(&h, "ABCD", "09:52:58"), "resumed");
        assert_eq!(state_of(&h, "ABCD", "09:52:59"), Value::Null);
        // A row that leaves the list is gone with the next read.
        let mut left = made(XML, "09:45:00");
        left.rows.retain(|x| x.symbol != "MNOP");
        h.read(left, false, ny("09:45:00"));
        assert_eq!(state_of(&h, "MNOP", "09:45:00"), Value::Null);
    }

    #[test]
    fn a_resume_time_ahead_stays_halted_with_the_time() {
        let h = read(XML, "09:34:00");
        let v = h.of("EFGH", ny("09:35:30")).unwrap();
        assert_eq!(v["state"], "resuming", "{v}");
        assert_eq!(v["resume_at"], "2026-11-30T14:35:31+00:00");
    }

    #[test]
    fn a_resume_time_is_only_a_plan_until_a_list_made_after_it_still_gives_it() {
        let mut h = read(XML, "09:34:00");
        // The time came and went and no newer list was read: never "resumed", and never gone.
        for at in ["09:35:31", "09:45:31", "15:00:00"] {
            assert_eq!(state_of(&h, "EFGH", at), "due", "{at}");
        }
        // Read after the time, but made before it.
        h.read(made(XML, "09:35:30"), false, ny("09:36:20"));
        assert_eq!(state_of(&h, "EFGH", "09:36:20"), "due");
        h.read(made(XML, "09:35:31"), false, ny("09:36:21"));
        assert_eq!(state_of(&h, "EFGH", "09:36:21"), "resumed");
        // Put off: the newer list says so.
        let later = XML.replace(
            "<ndaq:ResumptionTradeTime>09:35:31<",
            "<ndaq:ResumptionTradeTime>09:50:00<",
        );
        assert_ne!(later, XML);
        h.read(made(&later, "09:37:00"), false, ny("09:37:30"));
        assert_eq!(state_of(&h, "EFGH", "09:37:30"), "resuming");
    }

    #[test]
    fn the_lists_age_is_from_when_nasdaq_made_it_and_an_older_copy_is_not_taken() {
        let mut h = Halts::default();
        // The same old copy served again and again.
        for at in ["09:34:30", "09:35:30", "09:36:30"] {
            h.read(made(XML, "09:34:00"), false, ny(at));
            assert!(!h.stale(ny(at)), "{at}");
        }
        h.read(made(XML, "09:34:00"), false, ny("09:37:30"));
        assert!(h.stale(ny("09:37:30")));
        assert!(!h.vouches("GLDM", ny("09:37:30")));
        assert_eq!(
            h.problem(ny("09:37:30")).unwrap(),
            "the list is old: Nasdaq made it Nov 30, 9:34 AM New York"
        );
        // An older list after a newer one does not bring its halts back.
        let mut newer = made(XML, "09:38:00");
        newer.rows.retain(|x| x.symbol != "MNOP");
        h.read(newer, false, ny("09:38:10"));
        h.read(made(XML, "09:37:00"), false, ny("09:39:10"));
        assert_eq!(state_of(&h, "MNOP", "09:39:10"), Value::Null);
        let v = h.json(ny("09:39:10"));
        assert_eq!(v["as_of"], "2026-11-30T14:38:00+00:00");
        assert_eq!(
            v["problem"],
            "the last read gave a list older than this one"
        );
        // A clock at Nasdaq ahead of this one never makes a list from the future.
        h.read(made(XML, "09:45:00"), false, ny("09:40:00"));
        assert_eq!(h.json(ny("09:40:00"))["as_of"], "2026-11-30T14:40:00+00:00");
    }

    #[test]
    fn a_feed_is_out_only_once_its_list_is_old() {
        let mut h = Halts::default();
        assert_eq!(h.out_since(ny("09:30:00")), None);
        // Nothing read since a start: from the first try.
        h.failed("HTTP 503", ny("09:30:00"));
        h.failed("HTTP 503", ny("09:32:00"));
        assert_eq!(h.out_since(ny("09:33:00")), None);
        assert_eq!(h.out_since(ny("09:33:01")), Some(ny("09:30:00")));
        h.read(made(XML, "09:34:00"), false, ny("09:34:20"));
        h.failed("HTTP 503", ny("09:36:00"));
        assert_eq!(h.out_since(ny("09:37:00")), None);
        assert_eq!(h.out_since(ny("09:37:01")), Some(ny("09:34:00")));
    }

    #[test]
    fn the_newest_halt_of_a_symbol_decides_in_any_order() {
        let mut all = made(XML, "09:34:00");
        for _ in 0..2 {
            let mut h = Halts::default();
            h.read(all.clone(), false, ny("09:34:00"));
            let v = h.of("YZAB", ny("09:34:00")).unwrap();
            assert_eq!(
                (&v["state"], &v["code"]),
                (&json!("halted"), &json!("LUDP"))
            );
            all.rows.reverse();
        }
    }

    #[test]
    fn an_old_failed_or_cut_list_never_vouches_for_no_halt() {
        let mut h = Halts::default();
        let v = h.json(ny("09:34:00"));
        assert_eq!((&v["stale"], &v["as_of"]), (&json!(true), &Value::Null));
        assert_eq!(v["problem"], "not read yet");
        assert!(!h.vouches("GLDM", ny("09:34:00")));
        h.read(made(XML, "09:34:00"), false, ny("09:34:00"));
        assert!(h.vouches("GLDM", ny("09:37:00")));
        h.failed("HTTP 503", ny("09:35:00"));
        let v = h.json(ny("09:35:00"));
        assert_eq!(
            v["stale"], false,
            "the list of a minute ago still stands: {v}"
        );
        assert_eq!(v["problem"], "the last read failed: HTTP 503");
        let v = h.json(ny("09:37:01"));
        assert_eq!(v["stale"], true, "{v}");
        assert_eq!(v["as_of"], "2026-11-30T14:34:00+00:00");
        assert_eq!(
            v["problem"],
            "the last read failed: HTTP 503; the list is old: Nasdaq made it Nov 30, 9:34 AM New York"
        );
        assert!(!h.vouches("GLDM", ny("09:37:01")));
        assert_eq!(state_of(&h, "ABCD", "09:37:01"), "halted");
        h.read(made(XML, "09:38:00"), true, ny("09:38:00"));
        let v = h.json(ny("09:38:00"));
        assert_eq!((&v["stale"], &v["cut"]), (&json!(false), &json!(true)));
        assert!(!h.vouches("GLDM", ny("09:38:00")));
        assert_eq!(
            v["problem"],
            "the halts feed is longer than can be read: the newest 8 are shown"
        );
        // A row that could not be read may be any symbol's.
        let mut some = made(XML, "09:39:00");
        some.unread = 1;
        h.read(some, false, ny("09:39:00"));
        assert!(!h.vouches("GLDM", ny("09:39:00")));
        assert_eq!(
            h.problem(ny("09:39:00")).unwrap(),
            "1 of the 9 rows on Nasdaq's list could not be read"
        );
        assert_eq!(state_of(&h, "ABCD", "09:39:00"), "halted");
    }

    #[test]
    fn a_share_class_is_found_however_it_is_written() {
        let h = read(&XML.replace("ABCD", "AB.B"), "09:34:00");
        for s in ["AB.B", "AB B", "ab-b", "AB/B"] {
            assert_eq!(state_of(&h, s, "09:34:00"), "halted", "{s}");
        }
        assert_eq!(state_of(&h, "ABB", "09:34:00"), Value::Null);
        assert_eq!(state_of(&h, "AB.PRB", "09:34:00"), Value::Null);
        assert_eq!(reason("ZZ9"), "code ZZ9");
        assert_eq!(reason("T12"), "Nasdaq asked for information");
    }

    /// The same cases as halts.test.ts: as the list writes it, as brokers do, and symbols it must not be taken for.
    #[test]
    fn a_preferred_a_warrant_and_a_unit_are_found_however_a_broker_writes_them() {
        for (listed, same, other) in [
            (
                "BW-A",
                &["BW-A", "BW.PRA", "BW/PRA", "BW PRA", "BW-PA", "bw pr a"][..],
                &["BW", "BW.A", "BW.PRB", "BWA", "BW.PR"][..],
            ),
            (
                "CEQP-",
                &["CEQP-", "CEQP.PR", "CEQP/PR", "CEQP PR"],
                &["CEQP", "CEQP.PRA"],
            ),
            (
                "SBEV.W",
                &["SBEV.W", "SBEV.WS", "SBEV/WS", "SBEV WS", "SBEV-WT"],
                &["SBEV", "SBEV.U", "SBEVW"],
            ),
            (
                "SPCE=",
                &["SPCE=", "SPCE.U", "SPCE/U", "SPCE U", "SPCE.UN"],
                &["SPCE", "SPCE.WS", "SPCEU"],
            ),
            (
                "LGF.B",
                &["LGF.B", "LGF B", "LGF/B", "LGF-B"],
                &["LGF", "LGF.A", "LGF.PRB"],
            ),
        ] {
            let h = read(&XML.replace("ABCD", listed), "09:34:00");
            for s in same {
                assert_eq!(state_of(&h, s, "09:34:00"), "halted", "{listed} as {s}");
            }
            for s in other {
                assert_eq!(
                    state_of(&h, s, "09:34:00"),
                    Value::Null,
                    "{listed}, not {s}"
                );
                assert!(h.vouches(s, ny("09:34:00")), "{s}");
            }
        }
        // An ending not known here is never said to have no halt.
        let h = read(XML, "09:34:00");
        for s in [
            "ABC.RT",
            "ABC/RT",
            "ABC.R",
            "ABC.WSA",
            "ABC^",
            "ABC.PR.CL",
            "ABC.",
        ] {
            assert!(!h.vouches(s, ny("09:34:00")), "{s}");
        }
    }
}
