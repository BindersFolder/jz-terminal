//! Recorded futures bars for replay, shared by JZ Charts and JZ Terminal.
//!
//! One pack file holds one market at one base size (1 minute, or 1 second for a few months).
//! Bars are stored session by session, so a chart reads only the days it needs.
//!
//! The price action lab keeps two date ranges sealed for its own tests. This crate refuses any
//! session outside [`FIRST_SESSION`]..=[`LAST_SESSION`], when packing and again when reading.
//! The rule goes by session date: a session opens at 18:00 New York the evening before, so the
//! evening of July 31, 2024 already belongs to the first sealed session.

mod bars;
mod library;
mod pack;

pub use bars::{resample, Bar, Size};
pub use library::{Library, Market, Window};
pub use pack::{write_pack, Info, Pack, Session, SourceBar};

/// First and last session dates that may be shown, as `yyyymmdd`.
pub const FIRST_SESSION: u32 = 20_211_001;
pub const LAST_SESSION: u32 = 20_240_731;
/// A session runs 23 hours: 18:00 to 17:00 New York.
pub const SESSION_SECONDS: u32 = 23 * 3600;

/// True when a session of this date (`yyyymmdd`) may be packed or shown.
pub fn allowed(date: u32) -> bool {
    // By calendar day too: a date that doesn't exist (July 99) stands for a later one.
    let day = days_from_date(date);
    (FIRST_SESSION..=LAST_SESSION).contains(&date)
        && (days_from_date(FIRST_SESSION)..=days_from_date(LAST_SESSION)).contains(&day)
}

/// Days since 1970-01-01 of a `yyyymmdd` date.
pub fn days_from_date(date: u32) -> i64 {
    let (y, m, d) = (
        (date / 10_000) as i64,
        (date / 100 % 100) as i64,
        (date % 100) as i64,
    );
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

/// `2024-07-31` for `20240731`.
pub fn date_text(date: u32) -> String {
    format!(
        "{:04}-{:02}-{:02}",
        date / 10_000,
        date / 100 % 100,
        date % 100
    )
}
