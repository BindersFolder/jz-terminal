use chrono::{DateTime, NaiveDate, NaiveTime, Utc};
use engine::calendar;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Job {
    PreOpen(NaiveDate),
    MorningCheck(NaiveDate),
    Evening(NaiveDate),
}

impl Job {
    pub fn key(&self) -> String {
        match self {
            Job::PreOpen(d) => format!("pre_open:{d}"),
            Job::MorningCheck(d) => format!("morning_check:{d}"),
            Job::Evening(d) => format!("evening:{d}"),
        }
    }

    pub fn day(&self) -> NaiveDate {
        match self {
            Job::PreOpen(d) | Job::MorningCheck(d) | Job::Evening(d) => *d,
        }
    }
}

fn hm(h: u32, m: u32) -> NaiveTime {
    NaiveTime::from_hms_opt(h, m, 0).expect("time")
}

pub fn pre_open_window() -> (NaiveTime, NaiveTime) {
    (hm(8, 35), hm(9, 12))
}

pub fn morning_check_window() -> (NaiveTime, NaiveTime) {
    (hm(9, 45), hm(12, 0))
}

pub fn evening_window(day: NaiveDate) -> (NaiveTime, NaiveTime) {
    (
        calendar::close_time(day) + chrono::Duration::minutes(20),
        hm(23, 30),
    )
}

/// The last look at a switch's sale before the open: from 9:27 until the
/// open on a trading day (a market-on-open order can still be cancelled).
pub fn open_check_due(now: DateTime<Utc>) -> bool {
    let (d, t) = calendar::ny(now);
    calendar::is_trading_day(d) && t >= hm(9, 27) && t < hm(9, 30)
}

pub fn due(now: DateTime<Utc>) -> Vec<Job> {
    let (d, t) = calendar::ny(now);
    if !calendar::is_trading_day(d) {
        return vec![];
    }
    let mut out = vec![];
    let inside = |(a, b): (NaiveTime, NaiveTime)| t >= a && t < b;
    if inside(pre_open_window()) {
        out.push(Job::PreOpen(d));
    }
    if inside(morning_check_window()) {
        out.push(Job::MorningCheck(d));
    }
    if inside(evening_window(d)) {
        out.push(Job::Evening(d));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use calendar::ny_time;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    #[test]
    fn a_trading_day_has_three_runs_in_order() {
        let mon = d(2026, 11, 30);
        assert!(due(ny_time(mon, 8, 30)).is_empty());
        assert_eq!(due(ny_time(mon, 8, 40)), vec![Job::PreOpen(mon)]);
        assert!(due(ny_time(mon, 9, 15)).is_empty());
        assert_eq!(due(ny_time(mon, 9, 50)), vec![Job::MorningCheck(mon)]);
        assert!(due(ny_time(mon, 16, 10)).is_empty());
        assert_eq!(due(ny_time(mon, 16, 25)), vec![Job::Evening(mon)]);
        assert!(due(ny_time(mon, 23, 45)).is_empty());
        assert!(!open_check_due(ny_time(mon, 9, 26)));
        assert!(open_check_due(ny_time(mon, 9, 27)));
        assert!(open_check_due(ny_time(mon, 9, 29)));
        assert!(!open_check_due(ny_time(mon, 9, 30)));
    }

    #[test]
    fn early_closes_and_closed_days() {
        let fri = d(2026, 11, 27);
        assert_eq!(due(ny_time(fri, 13, 25)), vec![Job::Evening(fri)]);
        assert!(due(ny_time(fri, 13, 10)).is_empty());
        assert!(due(ny_time(d(2026, 11, 26), 8, 40)).is_empty());
        assert!(due(ny_time(d(2026, 11, 26), 16, 30)).is_empty());
        assert!(due(ny_time(d(2026, 11, 28), 8, 40)).is_empty());
        assert!(due(ny_time(d(2026, 12, 25), 16, 30)).is_empty());
    }
}
