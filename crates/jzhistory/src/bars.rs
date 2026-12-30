//! Bars and bar sizes. Intraday bars start at the session's 18:00 New York open, not at UTC hours.

use crate::{days_from_date, pack::Session};

/// One bar. `time` is its start in UTC seconds (UTC midnight of the session date from 1D up).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bar {
    pub time: i64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
}

impl Bar {
    fn add(&mut self, b: &Bar) {
        self.high = self.high.max(b.high);
        self.low = self.low.min(b.low);
        self.close = b.close;
        self.volume += b.volume;
    }
}

/// A bar size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Size {
    /// Under a day, in seconds.
    Seconds(u32),
    Days(u32),
    Weeks(u32),
    Months(u32),
}

impl Size {
    /// The base the bars are built from.
    pub fn base(self) -> u32 {
        match self {
            Size::Seconds(s) if s % 60 != 0 => 1,
            _ => 60,
        }
    }

    /// Roughly how long one bar lasts.
    pub fn seconds(self) -> i64 {
        match self {
            Size::Seconds(s) => i64::from(s),
            Size::Days(n) => i64::from(n) * 86_400,
            Size::Weeks(n) => i64::from(n) * 7 * 86_400,
            Size::Months(n) => i64::from(n) * 30 * 86_400,
        }
    }

    /// When the bar holding `time` of session `s` starts.
    fn start(self, s: &Session, time: i64) -> i64 {
        let day = days_from_date(s.date);
        match self {
            Size::Seconds(n) => s.open + (time - s.open).div_euclid(i64::from(n)) * i64::from(n),
            Size::Days(n) => day.div_euclid(i64::from(n)) * i64::from(n) * 86_400,
            // Day 4 (January 5, 1970) was a Monday.
            Size::Weeks(n) => {
                ((day - 4).div_euclid(7 * i64::from(n)) * 7 * i64::from(n) + 4) * 86_400
            }
            Size::Months(n) => {
                let month = (s.date / 10_000 * 12 + s.date / 100 % 100 - 1) / n * n;
                days_from_date(month / 12 * 10_000 + (month % 12 + 1) * 100 + 1) * 86_400
            }
        }
    }
}

/// Adds a session's base bars to `out`, joined into bars of `size`.
pub fn resample(out: &mut Vec<Bar>, s: &Session, base: &[Bar], size: Size) {
    for b in base {
        let time = size.start(s, b.time);
        match out.last_mut() {
            Some(last) if last.time == time => last.add(b),
            _ => out.push(Bar { time, ..*b }),
        }
    }
}
