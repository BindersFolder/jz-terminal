use chrono::Timelike;
use chrono::{DateTime, Datelike, NaiveDate, NaiveTime, TimeZone, Utc, Weekday};
use chrono_tz::America::New_York;

const HOLIDAYS: &[(i32, u32, u32)] = &[
    (2024, 1, 1),
    (2024, 1, 15),
    (2024, 2, 19),
    (2024, 3, 29),
    (2024, 5, 27),
    (2024, 6, 19),
    (2024, 7, 4),
    (2024, 9, 2),
    (2024, 11, 28),
    (2024, 12, 25),
    (2025, 1, 1),
    (2025, 1, 9),
    (2025, 1, 20),
    (2025, 2, 17),
    (2025, 4, 18),
    (2025, 5, 26),
    (2025, 6, 19),
    (2025, 7, 4),
    (2025, 9, 1),
    (2025, 11, 27),
    (2025, 12, 25),
    (2026, 1, 1),
    (2026, 1, 19),
    (2026, 2, 16),
    (2026, 4, 3),
    (2026, 5, 25),
    (2026, 6, 19),
    (2026, 7, 3),
    (2026, 9, 7),
    (2026, 11, 26),
    (2026, 12, 25),
    (2027, 1, 1),
    (2027, 1, 18),
    (2027, 2, 15),
    (2027, 3, 26),
    (2027, 5, 31),
    (2027, 6, 18),
    (2027, 7, 5),
    (2027, 9, 6),
    (2027, 11, 25),
    (2027, 12, 24),
    (2028, 1, 17),
    (2028, 2, 21),
    (2028, 4, 14),
    (2028, 5, 29),
    (2028, 6, 19),
    (2028, 7, 4),
    (2028, 9, 4),
    (2028, 11, 23),
    (2028, 12, 25),
];

const EARLY_CLOSES: &[(i32, u32, u32)] = &[
    (2024, 7, 3),
    (2024, 11, 29),
    (2024, 12, 24),
    (2025, 7, 3),
    (2025, 11, 28),
    (2025, 12, 24),
    (2026, 11, 27),
    (2026, 12, 24),
    (2027, 11, 26),
    (2028, 7, 3),
    (2028, 11, 24),
];

const KNOWN_YEARS: std::ops::RangeInclusive<i32> = 2024..=2028;

/// The year these lists have no days for: this one, or from December 1 the next.
pub fn year_missing(today: NaiveDate) -> Option<i32> {
    let this = today.year();
    let last = if today.month() == 12 { this + 1 } else { this };
    (this..=last).find(|y| !KNOWN_YEARS.contains(y))
}

fn listed(list: &[(i32, u32, u32)], d: NaiveDate) -> bool {
    list.contains(&(d.year(), d.month(), d.day()))
}

pub fn is_trading_day(d: NaiveDate) -> bool {
    KNOWN_YEARS.contains(&d.year())
        && !matches!(d.weekday(), Weekday::Sat | Weekday::Sun)
        && !listed(HOLIDAYS, d)
}

pub fn open_time() -> NaiveTime {
    NaiveTime::from_hms_opt(9, 30, 0).expect("time")
}

pub fn moo_cutoff() -> NaiveTime {
    NaiveTime::from_hms_opt(9, 15, 0).expect("time")
}

pub fn close_time(d: NaiveDate) -> NaiveTime {
    if listed(EARLY_CLOSES, d) {
        NaiveTime::from_hms_opt(13, 0, 0).expect("time")
    } else {
        NaiveTime::from_hms_opt(16, 0, 0).expect("time")
    }
}

/// When after hours ends: earlier on a day the market closes early.
pub fn after_hours_end(d: NaiveDate) -> NaiveTime {
    if listed(EARLY_CLOSES, d) {
        hm(17, 0)
    } else {
        hm(20, 0)
    }
}

pub fn ny(now: DateTime<Utc>) -> (NaiveDate, NaiveTime) {
    let t = now.with_timezone(&New_York);
    (t.date_naive(), t.time())
}

pub fn next_trading_day(after: NaiveDate) -> Option<NaiveDate> {
    let mut d = after.succ_opt()?;
    for _ in 0..15 {
        if is_trading_day(d) {
            return Some(d);
        }
        d = d.succ_opt()?;
    }
    None
}

pub fn session_day(now: DateTime<Utc>) -> Option<NaiveDate> {
    let (d, t) = ny(now);
    if is_trading_day(d) && t < close_time(d) {
        Some(d)
    } else {
        next_trading_day(d)
    }
}

pub fn limit_day(now: DateTime<Utc>) -> Option<NaiveDate> {
    let (d, t) = ny(now);
    if is_trading_day(d) && t < hm(20, 0) {
        Some(d)
    } else {
        next_trading_day(d)
    }
}

pub fn limit_day_start(now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let day = limit_day(now)?;
    let mut d = day.pred_opt()?;
    for _ in 0..15 {
        if is_trading_day(d) {
            return Some(ny_time(d, 20, 0));
        }
        d = d.pred_opt()?;
    }
    None
}

pub fn is_open(now: DateTime<Utc>) -> bool {
    let (d, t) = ny(now);
    is_trading_day(d) && t >= open_time() && t < close_time(d)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Pre,
    Regular,
    Post,
    Night,
    Closed,
}

impl Phase {
    pub fn word(self) -> &'static str {
        match self {
            Phase::Pre => "pre",
            Phase::Regular => "regular",
            Phase::Post => "post",
            Phase::Night => "night",
            Phase::Closed => "closed",
        }
    }
}

fn hm(h: u32, m: u32) -> NaiveTime {
    NaiveTime::from_hms_opt(h, m, 0).expect("time")
}

pub fn session_phase(now: DateTime<Utc>) -> Phase {
    let (d, t) = ny(now);
    if t < hm(4, 0) {
        return if is_trading_day(d) {
            Phase::Night
        } else {
            Phase::Closed
        };
    }
    if t >= hm(20, 0) {
        return match d.succ_opt() {
            Some(n) if is_trading_day(n) => Phase::Night,
            _ => Phase::Closed,
        };
    }
    if !is_trading_day(d) {
        return Phase::Closed;
    }
    if t < open_time() {
        Phase::Pre
    } else if t < close_time(d) {
        Phase::Regular
    } else if t < after_hours_end(d) {
        Phase::Post
    } else {
        Phase::Closed
    }
}

pub const QUEUED_WORDS: &str = "a regular-session order (9:30 am-4:00 pm): queued for the 9:30 open, it does not trade before then";

pub fn scanner_day(now: DateTime<Utc>) -> NaiveDate {
    let (d, t) = ny(now);
    if t < hm(4, 0) {
        d.pred_opt().unwrap_or(d)
    } else {
        d
    }
}

pub fn scanner_day_start(now: DateTime<Utc>) -> DateTime<Utc> {
    ny_time(scanner_day(now), 4, 0)
}

pub fn gateway_quiet(now: DateTime<Utc>) -> bool {
    let (d, t) = ny(now);
    is_trading_day(d)
        && t >= NaiveTime::from_hms_opt(8, 20, 0).expect("time")
        && t < NaiveTime::from_hms_opt(9, 35, 0).expect("time")
}

pub fn ny_time(d: NaiveDate, h: u32, m: u32) -> DateTime<Utc> {
    New_York
        .from_local_datetime(&d.and_hms_opt(h, m, 0).expect("time"))
        .single()
        .expect("unambiguous")
        .with_timezone(&Utc)
}

/// Converts a wall-clock `America/New_York` timestamp to UTC, returning
/// `None` if it falls in a spring-forward gap and picking the earlier offset
/// if ambiguous during fall-back.
pub fn ny_datetime(dt: chrono::NaiveDateTime) -> Option<DateTime<Utc>> {
    New_York
        .from_local_datetime(&dt)
        .earliest()
        .map(|t| t.with_timezone(&Utc))
}

/// Returns the NY calendar `(year, month, day_anchor)` bucket for `1D`, `1W`, or `1M`.
pub fn ny_bar_bucket(dt: DateTime<Utc>, bar_size: &str) -> Option<(i32, u32, u32)> {
    let (d, _) = ny(dt);
    match bar_size {
        "1D" => Some((d.year(), d.month(), d.day())),
        "1W" => {
            let mon = d - chrono::Duration::days(d.weekday().num_days_from_monday() as i64);
            Some((mon.year(), mon.month(), mon.day()))
        }
        "1M" => Some((d.year(), d.month(), 1)),
        _ => None,
    }
}

/// Returns the exclusive NY calendar end boundary (00:00 NY next day / Monday / 1st of month).
pub fn ny_bar_end(dt: DateTime<Utc>, bar_size: &str) -> Option<DateTime<Utc>> {
    let (d, _) = ny(dt);
    match bar_size {
        "1D" => d.succ_opt().map(|n| ny_time(n, 0, 0)),
        "1W" => {
            let mon = d - chrono::Duration::days(d.weekday().num_days_from_monday() as i64);
            mon.checked_add_days(chrono::Days::new(7))
                .map(|n| ny_time(n, 0, 0))
        }
        "1M" => {
            let (y, m) = if d.month() == 12 {
                (d.year() + 1, 1)
            } else {
                (d.year(), d.month() + 1)
            };
            NaiveDate::from_ymd_opt(y, m, 1).map(|n| ny_time(n, 0, 0))
        }
        _ => None,
    }
}

pub fn allowance_end(now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let (d, t) = ny(now);
    let day = if is_trading_day(d) && t < open_time() {
        d
    } else {
        next_trading_day(d)?
    };
    let c = close_time(day);
    Some(ny_time(day, c.hour(), c.minute()))
}

#[cfg(test)]
mod tests {

    #[test]
    fn the_gateway_is_quiet_from_8_20_to_9_35_on_a_trading_day() {
        let mon = NaiveDate::from_ymd_opt(2026, 11, 30).unwrap();
        let sat = NaiveDate::from_ymd_opt(2026, 11, 28).unwrap();
        assert!(!gateway_quiet(ny_time(mon, 8, 19)));
        assert!(gateway_quiet(ny_time(mon, 8, 20)));
        assert!(gateway_quiet(ny_time(mon, 9, 10)));
        assert!(gateway_quiet(ny_time(mon, 9, 34)));
        assert!(!gateway_quiet(ny_time(mon, 9, 35)));
        assert!(!gateway_quiet(ny_time(sat, 9, 20)));
    }

    #[test]
    fn an_allowance_ends_at_the_close_of_the_next_session() {
        use super::*;
        let d = |m: u32, day: u32| NaiveDate::from_ymd_opt(2026, m, day).unwrap();
        assert_eq!(
            allowance_end(ny_time(d(11, 27), 18, 0)),
            Some(ny_time(d(11, 30), 16, 0))
        );
        assert_eq!(
            allowance_end(ny_time(d(11, 30), 8, 0)),
            Some(ny_time(d(11, 30), 16, 0))
        );
        assert_eq!(
            allowance_end(ny_time(d(11, 30), 10, 0)),
            Some(ny_time(d(12, 1), 16, 0))
        );
    }

    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    #[test]
    fn today_is_a_half_day() {
        let today = d(2026, 11, 27);
        assert!(is_trading_day(today));
        assert!(!is_trading_day(d(2026, 11, 26)));
        assert_eq!(
            close_time(today),
            NaiveTime::from_hms_opt(13, 0, 0).unwrap()
        );
        assert!(is_open(ny_time(today, 12, 59)));
        assert!(!is_open(ny_time(today, 13, 0)));
        assert!(!is_open(ny_time(today, 9, 29)));
        assert_eq!(session_day(ny_time(today, 13, 30)), Some(d(2026, 11, 30)));
        assert_eq!(session_day(ny_time(today, 8, 0)), Some(today));
    }

    #[test]
    fn phases_through_a_week_and_around_holidays() {
        use super::Phase::*;
        let p = |d: NaiveDate, h, m| session_phase(ny_time(d, h, m));
        let (sun, mon, fri, sat) = (
            d(2026, 12, 6),
            d(2026, 12, 7),
            d(2026, 12, 4),
            d(2026, 12, 5),
        );
        assert_eq!(p(sun, 19, 59), Closed);
        assert_eq!(p(sun, 20, 0), Night);
        assert_eq!(p(mon, 3, 59), Night);
        assert_eq!(p(mon, 4, 0), Pre);
        assert_eq!(p(mon, 9, 29), Pre);
        assert_eq!(p(mon, 9, 30), Regular);
        assert_eq!(p(mon, 15, 59), Regular);
        assert_eq!(p(mon, 16, 0), Post);
        assert_eq!(p(mon, 19, 59), Post);
        assert_eq!(p(mon, 20, 0), Night);
        assert_eq!(p(fri, 19, 59), Post);
        assert_eq!(p(fri, 20, 0), Closed);
        assert_eq!(p(sat, 2, 0), Closed);
        assert_eq!(p(sat, 21, 0), Closed);
        assert_eq!(p(sun, 12, 0), Closed);
        let (wed, thu, fri2) = (d(2026, 11, 25), d(2026, 11, 26), d(2026, 11, 27));
        assert_eq!(p(wed, 19, 0), Post);
        assert_eq!(p(wed, 21, 0), Closed);
        assert_eq!(p(thu, 2, 0), Closed);
        assert_eq!(p(thu, 10, 0), Closed);
        assert_eq!(p(thu, 21, 0), Night);
        assert_eq!(p(fri2, 3, 0), Night);
        assert_eq!(p(fri2, 12, 59), Regular);
        assert_eq!(p(fri2, 13, 0), Post);
        assert_eq!(p(fri2, 16, 59), Post);
        assert_eq!(p(fri2, 17, 0), Closed);
        assert_eq!(p(fri2, 20, 0), Closed);
        let (wed, thu, fri) = (d(2026, 12, 23), d(2026, 12, 24), d(2026, 12, 25));
        assert_eq!(p(wed, 20, 0), Night);
        assert_eq!(p(thu, 3, 59), Night);
        assert_eq!(p(thu, 4, 0), Pre);
        assert_eq!(p(thu, 12, 59), Regular);
        assert_eq!(p(thu, 13, 0), Post);
        assert_eq!(p(thu, 17, 0), Closed);
        assert_eq!(p(thu, 20, 0), Closed);
        assert_eq!(p(fri, 2, 0), Closed);
        assert_eq!(p(fri, 10, 0), Closed);
        assert_eq!(p(d(2026, 12, 27), 20, 0), Night);
    }

    #[test]
    fn phases_hold_across_the_clock_changes() {
        use super::Phase::*;
        let sun = d(2027, 3, 14);
        assert_eq!(session_phase(ny_time(sun, 20, 0)), Night);
        assert_eq!(session_phase(ny_time(d(2027, 3, 15), 3, 59)), Night);
        assert_eq!(session_phase(ny_time(d(2027, 3, 15), 4, 0)), Pre);
        assert_eq!(session_phase(ny_time(d(2027, 3, 15), 9, 30)), Regular);
        let end = d(2026, 11, 1);
        assert_eq!(session_phase(ny_time(end, 20, 0)), Night);
        assert_eq!(session_phase(ny_time(d(2026, 11, 2), 9, 30)), Regular);
    }

    #[test]
    fn the_scanner_day_starts_at_four_am() {
        let (sun, mon, tue) = (d(2026, 12, 6), d(2026, 12, 7), d(2026, 12, 8));
        assert_eq!(scanner_day(ny_time(sun, 21, 0)), sun);
        assert_eq!(scanner_day(ny_time(mon, 0, 0)), sun);
        assert_eq!(scanner_day(ny_time(mon, 3, 59)), sun);
        assert_eq!(scanner_day(ny_time(mon, 4, 0)), mon);
        assert_eq!(scanner_day(ny_time(mon, 23, 59)), mon);
        assert_eq!(scanner_day(ny_time(tue, 1, 0)), mon);
        assert_eq!(scanner_day_start(ny_time(tue, 1, 0)), ny_time(mon, 4, 0));
        let dst = d(2027, 3, 14);
        assert_eq!(scanner_day(ny_time(dst, 1, 30)), d(2027, 3, 13));
        assert_eq!(scanner_day(ny_time(dst, 4, 0)), dst);
        assert_eq!(scanner_day(ny_time(d(2026, 11, 1), 5, 0)), d(2026, 11, 1));
    }

    #[test]
    fn the_limit_day_turns_at_eight_pm_and_holds_a_night_whole() {
        let (fri, sat, sun, mon, tue) = (
            d(2026, 12, 4),
            d(2026, 12, 5),
            d(2026, 12, 6),
            d(2026, 12, 7),
            d(2026, 12, 8),
        );
        let l = |d: NaiveDate, h, m| limit_day(ny_time(d, h, m));
        assert_eq!(l(mon, 19, 59), Some(mon));
        assert_eq!(l(mon, 20, 0), Some(tue));
        assert_eq!(l(fri, 21, 0), Some(mon));
        assert_eq!(l(sat, 12, 0), Some(mon));
        assert_eq!(l(sun, 21, 0), Some(mon));
        assert_eq!(l(mon, 21, 0), l(tue, 1, 0));
        assert_eq!(l(tue, 1, 0), Some(tue));
        assert_eq!(l(mon, 17, 0), Some(mon));
        assert_eq!(session_day(ny_time(mon, 17, 0)), Some(tue));
        let (wed, thu, fri2) = (d(2026, 11, 25), d(2026, 11, 26), d(2026, 11, 27));
        assert_eq!(l(wed, 19, 59), Some(wed));
        assert_eq!(l(wed, 21, 0), Some(fri2));
        assert_eq!(l(thu, 10, 0), Some(fri2));
        assert_eq!(l(fri2, 3, 0), Some(fri2));
        let s = |d: NaiveDate, h, m| limit_day_start(ny_time(d, h, m));
        assert_eq!(s(tue, 1, 0), Some(ny_time(mon, 20, 0)));
        assert_eq!(s(mon, 19, 59), Some(ny_time(fri, 20, 0)));
        assert_eq!(s(sat, 12, 0), Some(ny_time(fri, 20, 0)));
        assert_eq!(s(mon, 20, 0), Some(ny_time(mon, 20, 0)));
        assert_eq!(s(fri2, 12, 0), Some(ny_time(wed, 20, 0)));
    }

    #[test]
    fn the_exchange_s_days_of_2028_are_known() {
        let days = d(2028, 1, 1).iter_days().take(366);
        assert_eq!(days.filter(|x| is_trading_day(*x)).count(), 251);
        assert_eq!(next_trading_day(d(2027, 12, 31)), Some(d(2028, 1, 3)));
        for (m, day) in [(1, 17), (4, 14), (6, 19), (7, 4), (11, 23), (12, 25)] {
            assert!(!is_trading_day(d(2028, m, day)), "{m}-{day}");
        }
        for short in [d(2028, 7, 3), d(2028, 11, 24)] {
            assert_eq!(close_time(short), hm(13, 0), "{short}");
        }
        assert_eq!(session_phase(ny_time(d(2028, 1, 3), 10, 0)), Phase::Regular);
    }

    #[test]
    fn a_year_with_no_days_is_missed_from_the_december_before() {
        let last = *KNOWN_YEARS.end();
        assert_eq!(year_missing(d(last - 1, 12, 31)), None);
        assert_eq!(year_missing(d(last, 11, 30)), None);
        assert_eq!(year_missing(d(last, 12, 1)), Some(last + 1));
        assert_eq!(year_missing(d(last + 1, 1, 1)), Some(last + 1));
    }

    #[test]
    fn weekends_holidays_and_unknown_years_are_closed() {
        assert!(!is_trading_day(d(2026, 11, 28)));
        assert!(!is_trading_day(d(2026, 12, 25)));
        assert!(is_trading_day(d(2026, 12, 24)));
        assert!(!is_trading_day(d(2029, 1, 3)));
        assert_eq!(next_trading_day(d(2026, 12, 31)), Some(d(2027, 1, 4)));
    }

    #[test]
    fn ny_datetime_handles_est_edt_and_dst_transitions() {
        let est =
            chrono::NaiveDateTime::parse_from_str("20261202 10:31:00", "%Y%m%d %H:%M:%S").unwrap();
        assert_eq!(
            ny_datetime(est).unwrap().to_rfc3339(),
            "2026-12-02T15:31:00+00:00"
        );
        let edt =
            chrono::NaiveDateTime::parse_from_str("20260702 10:31:00", "%Y%m%d %H:%M:%S").unwrap();
        assert_eq!(
            ny_datetime(edt).unwrap().to_rfc3339(),
            "2026-07-02T14:31:00+00:00"
        );
        // Spring-forward nonexistent hour returns None.
        let gap =
            chrono::NaiveDateTime::parse_from_str("20260308 02:30:00", "%Y%m%d %H:%M:%S").unwrap();
        assert!(ny_datetime(gap).is_none());
        // Fall-back ambiguous hour picks earliest (EDT, -04:00).
        let fold =
            chrono::NaiveDateTime::parse_from_str("20261101 01:30:00", "%Y%m%d %H:%M:%S").unwrap();
        assert_eq!(
            ny_datetime(fold).unwrap().to_rfc3339(),
            "2026-11-01T05:30:00+00:00"
        );
    }

    #[test]
    fn ny_bar_buckets_and_ends_handle_dst_and_partial_leading_buckets() {
        let spring = ny_time(d(2026, 3, 8), 0, 0);
        assert_eq!(
            ny_bar_end(spring, "1D").unwrap() - spring,
            chrono::Duration::hours(23)
        );
        let fall = ny_time(d(2026, 11, 1), 0, 0);
        assert_eq!(
            ny_bar_end(fall, "1D").unwrap() - fall,
            chrono::Duration::hours(25)
        );
        // Leading partial weekly bar: Fri Jan 16 -> Tue Jan 20 spans different weeks.
        let fri = ny_time(d(2026, 1, 16), 0, 0);
        let tue = ny_time(d(2026, 1, 20), 0, 0);
        assert!(ny_bar_bucket(fri, "1W") < ny_bar_bucket(tue, "1W"));
        let mon = ny_time(d(2026, 1, 12), 0, 0);
        assert_eq!(ny_bar_bucket(mon, "1W"), ny_bar_bucket(fri, "1W"));
        assert_eq!(ny_bar_end(fri, "1W"), Some(ny_time(d(2026, 1, 19), 0, 0)));
        // Leading partial monthly bar: Dec 16 -> Jan 2 spans different months; same-month matches.
        let dec16 = ny_time(d(2025, 12, 16), 0, 0);
        let jan2 = ny_time(d(2026, 1, 2), 0, 0);
        let jan26 = ny_time(d(2026, 1, 26), 0, 0);
        assert!(ny_bar_bucket(dec16, "1M") < ny_bar_bucket(jan2, "1M"));
        assert_eq!(ny_bar_bucket(jan2, "1M"), ny_bar_bucket(jan26, "1M"));
        assert_eq!(ny_bar_end(dec16, "1M"), Some(ny_time(d(2026, 1, 1), 0, 0)));
    }
}
