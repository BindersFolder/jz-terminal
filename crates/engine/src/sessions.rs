use chrono::{DateTime, Timelike, Utc};

use crate::calendar::{Phase, after_hours_end, limit_day, session_phase};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Session {
    Regular,
    Extended,
    Overnight,
}

pub const FRESH_SECS: i64 = 60;
pub const FAR_PCT: f64 = 10.0;
pub const SPREAD_PCT: f64 = 2.0;

impl Session {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "regular" => Some(Session::Regular),
            "extended" => Some(Session::Extended),
            "overnight" => Some(Session::Overnight),
            _ => None,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Session::Regular => "regular",
            Session::Extended => "extended",
            Session::Overnight => "overnight",
        }
    }

    pub fn hours(self) -> &'static str {
        match self {
            Session::Regular => "the regular session (9:30 am-4:00 pm)",
            Session::Extended => {
                "the extended session (pre-market 4:00-9:30 am, after hours 4:00-8:00 pm)"
            }
            Session::Overnight => "the overnight session (8:00 pm-4:00 am)",
        }
    }

    pub fn sendable(self, p: Phase) -> bool {
        match self {
            Session::Regular => true,
            Session::Extended => matches!(p, Phase::Pre | Phase::Post),
            Session::Overnight => p == Phase::Night,
        }
    }

    pub fn not_now(self, now: DateTime<Utc>) -> Option<String> {
        let p = session_phase(now);
        (!self.sendable(p)).then(|| {
            format!(
                "an order for {} goes only during it; it is {} now",
                self.hours(),
                match p {
                    Phase::Pre => "pre-market",
                    Phase::Regular => "the regular session",
                    Phase::Post => "after hours",
                    Phase::Night => "the overnight session",
                    Phase::Closed => "closed",
                }
            )
        })
    }

    pub fn words_unchecked(self) -> String {
        match self {
            Session::Regular => self.words(),
            _ => format!(
                "for {}: it can fill now, and may stay live into the next sessions until filled or cancelled",
                self.hours()
            ),
        }
    }

    /// For a broker whose DAY order, once marked for extended hours, works in every session
    /// until after hours ends on its trade date.
    pub fn words_to_day_end(self, now: DateTime<Utc>) -> String {
        let Some(day) = limit_day(now).filter(|_| self != Session::Regular) else {
            return self.words_unchecked();
        };
        let end = after_hours_end(day);
        format!(
            "for the {} session: it can fill now, and stays live through every session until {} New York on {}{} unless filled or cancelled",
            self.word(),
            end.format("%-I:%M %P"),
            day.format("%a %-d %b"),
            if end.hour() < 20 {
                " (an early close)"
            } else {
                ""
            }
        )
    }

    pub fn words(self) -> String {
        match self {
            Session::Regular => crate::calendar::QUEUED_WORDS.to_string(),
            Session::Extended => format!(
                "for {}: it can fill now, and ends unfilled at 8:00 pm",
                self.hours()
            ),
            Session::Overnight => format!(
                "for {}: it can fill tonight, by the broker's own day rules",
                self.hours()
            ),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct QuoteSeen {
    pub last: Option<f64>,
    pub bid: Option<f64>,
    pub ask: Option<f64>,
    pub at_ms: Option<i64>,
    pub src: String,
}

pub fn quote_fresh(now: DateTime<Utc>, q: &QuoteSeen) -> bool {
    let has_last = q.last.is_some_and(|p| p.is_finite() && p > 0.0);
    let fresh_time = q.at_ms.is_some_and(|at| {
        (-5..=FRESH_SECS).contains(&(now.timestamp_millis() - at).div_euclid(1000))
    });
    has_last && fresh_time
}

/// An age as a person says it: "45 s", "2 min 16 s", "4 h 22 min".
pub fn age_words(secs: i64) -> String {
    match secs {
        ..60 => format!("{secs} s"),
        60..3600 => format!("{} min {} s", secs / 60, secs % 60),
        _ => format!("{} h {} min", secs / 3600, secs % 3600 / 60),
    }
}

/// What the Preview says of a limit outside the regular session beside `price`, the newest there
/// is and when it was made. Notes only: a price that is old, far away or missing refuses nothing.
pub fn limit_notes(
    now: DateTime<Utc>,
    q: &QuoteSeen,
    price: Option<(f64, Option<i64>)>,
    limit: f64,
) -> Vec<String> {
    let pos = |x: Option<f64>| x.filter(|p| p.is_finite() && *p > 0.0);
    let mut notes = Vec::new();
    match price.filter(|(p, _)| p.is_finite() && *p > 0.0) {
        None => notes.push(format!("{} has no price to compare this limit with", q.src)),
        Some((p, at)) => {
            let far = (limit / p - 1.0) * 100.0;
            if far.abs() > FAR_PCT + 1e-9 {
                let way = if far > 0.0 { "above" } else { "below" };
                notes.push(format!(
                    "Check the limit: {limit:.2} is {:.0}% {way} the newest price, {p:.2} ({})",
                    far.abs(),
                    q.src
                ));
            }
            match at.map(|t| (now.timestamp_millis() - t).div_euclid(1000)) {
                None => notes.push(format!("{} has no time on its price, {p:.2}", q.src)),
                Some(age) if age > FRESH_SECS => notes.push(format!(
                    "The newest price, {p:.2}, is {} old ({})",
                    age_words(age),
                    q.src
                )),
                Some(_) => {}
            }
        }
    }
    notes.extend(wide_spread(pos(q.bid), pos(q.ask), &q.src));
    notes
}

fn wide_spread(bid: Option<f64>, ask: Option<f64>, src: &str) -> Option<String> {
    let (b, a) = bid.zip(ask).filter(|(b, a)| a >= b)?;
    let spread = (a - b) / ((a + b) / 2.0) * 100.0;
    (spread > SPREAD_PCT)
        .then(|| format!("Wide spread: bid {b:.2}, ask {a:.2}, {spread:.1}% of the mid ({src})"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::ny_time;
    use chrono::NaiveDate;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    #[test]
    fn the_paper_brokers_words_do_not_promise_an_end_time() {
        for s in [Session::Extended, Session::Overnight] {
            let w = s.words_unchecked();
            assert!(w.contains("may stay live into the next sessions"), "{w}");
            assert!(
                !w.contains("8:00 pm,") && !w.contains("ends unfilled"),
                "{w}"
            );
        }
        assert!(
            Session::Extended
                .words()
                .contains("ends unfilled at 8:00 pm")
        );
    }

    #[test]
    fn the_words_to_the_day_s_end_name_the_trade_date_and_an_early_close() {
        let end = |s: Session, day, h, m| {
            let w = s.words_to_day_end(ny_time(day, h, m));
            assert!(
                w.starts_with(&format!("for the {} session", s.word())),
                "{w}"
            );
            let (_, w) = w.split_once("until ").unwrap();
            w.strip_suffix(" unless filled or cancelled")
                .unwrap()
                .to_string()
        };
        let (wed, thu, sun) = (d(2026, 12, 23), d(2026, 12, 24), d(2026, 12, 27));
        let (ext, night) = (Session::Extended, Session::Overnight);
        assert_eq!(end(ext, wed, 7, 0), "8:00 pm New York on Wed 23 Dec");
        assert_eq!(end(ext, wed, 19, 59), "8:00 pm New York on Wed 23 Dec");
        let half = "5:00 pm New York on Thu 24 Dec (an early close)";
        assert_eq!(end(night, wed, 20, 0), half);
        assert_eq!(end(night, thu, 3, 59), half);
        assert_eq!(end(ext, thu, 16, 59), half);
        assert_eq!(end(night, sun, 20, 0), "8:00 pm New York on Mon 28 Dec");
        assert_eq!(
            Session::Regular.words_to_day_end(ny_time(wed, 7, 0)),
            crate::calendar::QUEUED_WORDS
        );
    }

    #[test]
    fn the_sessions_around_christmas_2026() {
        let (wed, thu, fri) = (d(2026, 12, 23), d(2026, 12, 24), d(2026, 12, 25));
        let (sat, sun, mon) = (d(2026, 12, 26), d(2026, 12, 27), d(2026, 12, 28));
        let open = |day, h, m| {
            let now = ny_time(day, h, m);
            [Session::Extended, Session::Overnight].map(|s| s.not_now(now).is_none())
        };
        let (none, ext, night) = ([false, false], [true, false], [false, true]);
        for (day, h, m, want) in [
            (wed, 19, 59, ext),
            (wed, 20, 0, night),
            (thu, 0, 0, night),
            (thu, 3, 59, night),
            (thu, 4, 0, ext),
            (thu, 9, 30, none),
            (thu, 12, 59, none),
            (thu, 13, 0, ext),
            (thu, 16, 59, ext),
            (thu, 17, 0, none),
            (thu, 20, 0, none),
            (thu, 23, 59, none),
            (fri, 0, 0, none),
            (fri, 3, 59, none),
            (fri, 8, 0, none),
            (fri, 12, 0, none),
            (fri, 17, 0, none),
            (fri, 21, 0, none),
            (sat, 12, 0, none),
            (sun, 19, 59, none),
            (sun, 20, 0, night),
            (mon, 3, 59, night),
            (mon, 4, 0, ext),
        ] {
            assert_eq!(open(day, h, m), want, "{day} {h}:{m:02}");
        }
        for (h, m) in [(17, 0), (20, 0)] {
            let w = Session::Overnight.not_now(ny_time(thu, h, m)).unwrap();
            assert!(w.ends_with("it is closed now"), "{w}");
        }
    }

    #[test]
    fn each_session_is_sent_only_during_itself() {
        let mon = d(2026, 12, 7);
        let at = |h, m| ny_time(mon, h, m);
        assert!(Session::Extended.not_now(at(4, 0)).is_none());
        assert!(Session::Extended.not_now(at(9, 29)).is_none());
        assert!(Session::Extended.not_now(at(9, 30)).is_some());
        assert!(Session::Extended.not_now(at(16, 0)).is_none());
        assert!(Session::Extended.not_now(at(19, 59)).is_none());
        assert!(Session::Extended.not_now(at(20, 0)).is_some());
        assert!(Session::Overnight.not_now(at(19, 59)).is_some());
        assert!(Session::Overnight.not_now(at(20, 0)).is_none());
        assert!(Session::Overnight.not_now(at(3, 59)).is_none());
        assert!(Session::Overnight.not_now(at(4, 0)).is_some());
        let fri = d(2026, 12, 4);
        assert!(Session::Overnight.not_now(ny_time(fri, 21, 0)).is_some());
        assert!(Session::Extended.not_now(ny_time(fri, 21, 0)).is_some());
        assert_eq!(Session::parse("overnight"), Some(Session::Overnight));
        assert_eq!(Session::parse("night"), None);
    }

    fn q(at_ms: Option<i64>) -> QuoteSeen {
        QuoteSeen {
            last: Some(5.00),
            bid: Some(4.99),
            ask: Some(5.01),
            at_ms,
            src: "Schwab's quote for SOFI".into(),
        }
    }

    fn notes(age: i64, limit: f64) -> Vec<String> {
        let now = ny_time(d(2026, 12, 7), 21, 0);
        let ms = now.timestamp_millis() - age * 1000;
        limit_notes(now, &q(Some(ms)), Some((5.0, Some(ms))), limit)
    }

    #[test]
    fn an_old_price_is_a_note_with_its_age() {
        assert_eq!(notes(60, 5.0), Vec::<String>::new());
        assert_eq!(notes(-30, 5.0), Vec::<String>::new());
        for (age, words) in [
            (61, "1 min 1 s"),
            (136, "2 min 16 s"),
            (15_738, "4 h 22 min"),
        ] {
            let want = format!("The newest price, 5.00, is {words} old (Schwab's quote for SOFI)");
            assert_eq!(notes(age, 5.0), [want]);
        }
        let now = ny_time(d(2026, 12, 7), 21, 0);
        let n = limit_notes(now, &q(None), Some((5.0, None)), 5.0);
        assert_eq!(
            n,
            ["Schwab's quote for SOFI has no time on its price, 5.00"]
        );
        let n = limit_notes(now, &q(None), None, 5.0);
        assert_eq!(
            n,
            ["Schwab's quote for SOFI has no price to compare this limit with"]
        );
    }

    #[test]
    fn a_limit_far_from_the_newest_price_is_a_note_too() {
        for near in [4.5, 5.5] {
            assert_eq!(notes(0, near), Vec::<String>::new());
        }
        let src = "(Schwab's quote for SOFI)";
        let above = format!("Check the limit: 50.00 is 900% above the newest price, 5.00 {src}");
        assert_eq!(notes(0, 50.0), [above]);
        let below = format!("Check the limit: 4.00 is 20% below the newest price, 5.00 {src}");
        assert_eq!(notes(61, 4.0)[0], below);
        assert_eq!(notes(61, 4.0).len(), 2);
    }

    #[test]
    fn a_spread_over_two_percent_is_a_note() {
        let now = ny_time(d(2026, 12, 7), 7, 0);
        let ms = Some(now.timestamp_millis());
        let with = |bid, ask| {
            let q = QuoteSeen { bid, ask, ..q(ms) };
            limit_notes(now, &q, Some((5.0, ms)), 5.0)
        };
        let w = with(Some(4.90), Some(5.10));
        assert_eq!(w.len(), 1);
        assert!(w[0].contains("4.0% of the mid"), "{w:?}");
        assert!(with(Some(4.96), Some(5.04)).is_empty());
        assert!(with(None, Some(5.10)).is_empty());
    }
}
