//! Each account's day figure kept by New York trading day, and the Week's, Month's and Year's
//! P&L made from them for the Accounts page. Display only.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Duration as Wait;

use alerts::Messenger;
use chrono::{DateTime, Datelike, Days, Duration, NaiveDate, NaiveTime, Utc};
use engine::OrderPort;
use engine::calendar::{is_trading_day, next_trading_day, ny, ny_time, open_time};
use store::AccountDay;

use crate::accounts::{Acct, cents};
use crate::{App, Inner};

/// Builder defaults: how often the clock is looked at, and how long one nightly pass waits for
/// the brokers' answers.
const LOOK_EVERY: Wait = Wait::from_secs(60);
const PASS_WAITS: Wait = Wait::from_secs(90);

pub const NOT_READ: &str = "not read";
pub const NO_DAY: &str = "no day figure";
pub const NONE_KEPT: &str = "no days kept yet";
pub const DEPOSITS_UNREAD: &str = "deposits not read";
pub const TRANSFER_UNCLEAR: &str = "a transfer could not be counted";
pub const OPEN_ONLY: &str = "closed trades not counted";
pub const FROM_OPEN: &str = "today counts from 9:30";

#[derive(Default)]
pub struct DState {
    /// The last day whose nightly read is done.
    done: Mutex<Option<NaiveDate>>,
    /// When the last nightly pass began.
    passed: Mutex<Option<DateTime<Utc>>>,
    pub(crate) wake: tokio::sync::Notify,
}

/// Money or holdings moved into or out of an account.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Transfer {
    /// When the entry was made, and its own date, each as the broker wrote it.
    pub created_at: Option<String>,
    pub date: Option<String>,
    /// Into the account above zero, out of it below. None: not known in dollars.
    pub dollars: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Period {
    pub key: &'static str,
    pub label: &'static str,
    pub dollars: f64,
    /// The first day counted, and whether it is later than the period's own first trading day.
    pub from: NaiveDate,
    pub late: bool,
    /// Trading days between `from` and today with no figure.
    pub missing: usize,
    /// Today's figure is left out until the open.
    pub waits: bool,
    pub worked: bool,
    pub src: String,
}

fn hm(h: u32, m: u32) -> NaiveTime {
    NaiveTime::from_hms_opt(h, m, 0).expect("time")
}

fn spans(today: NaiveDate) -> [(&'static str, &'static str, NaiveDate); 3] {
    let monday = today - Days::new(today.weekday().num_days_from_monday().into());
    let first = |m| NaiveDate::from_ymd_opt(today.year(), m, 1).expect("date");
    [
        ("week", "Week's P&L", monday),
        ("month", "Month's P&L", first(today.month())),
        ("year", "Year's P&L", first(1)),
    ]
}

/// Ten days before the earliest day any period begins: what the kept days and the transfers are
/// read from.
pub(crate) fn reach(now: DateTime<Utc>) -> NaiveDate {
    let [week, _, year] = spans(ny(now).0);
    week.2.min(year.2) - Days::new(10)
}

fn starts_late(from: NaiveDate, start: NaiveDate) -> bool {
    !is_trading_day(start) && next_trading_day(start).is_some_and(|d| from > d)
        || is_trading_day(start) && from > start
}

/// The row a card's read keeps: its day figure, read from the open to the end of after hours on a
/// trading day. Outside those hours a broker may still show the day before, or already the next.
fn row_of(a: &Acct) -> Option<AccountDay> {
    let at = a.read_at?;
    let (day, t) = ny(at);
    let p = a.pnls.iter().find(|p| p.key == "day")?;
    (is_trading_day(day) && t >= open_time() && t < hm(20, 0)).then(|| AccountDay {
        account: a.days_key.clone(),
        day,
        dollars: p.dollars,
        worked: p.worked(),
        value: a.figure("equity"),
        read_at: store::stamp(at),
    })
}

/// Whether today's figure cannot be told from the last day's yet: before the open a broker may
/// still show that one, moved since it was kept, and it must not count twice.
fn waits_for_open(a: &Acct, rows: &[&AccountDay], now: DateTime<Utc>) -> bool {
    let live = a.pnls.iter().find(|p| p.key == "day");
    let (Some(p), Some(at)) = (live, a.read_at) else {
        return false;
    };
    let (day, t) = ny(at);
    is_trading_day(day)
        && day == ny(now).0
        && t < open_time()
        && p.dollars != 0.0
        && rows.iter().any(|r| r.day < day)
}

/// The account's value as kept on the last trading day before today (a day runs from 4 AM); None
/// when that day was not read.
pub(crate) fn value_before_today(
    store: &store::Store,
    account: &str,
    now: DateTime<Utc>,
) -> Option<f64> {
    let mut day = engine::calendar::scanner_day(now).pred_opt()?;
    for _ in 0..10 {
        if is_trading_day(day) {
            break;
        }
        day = day.pred_opt()?;
    }
    let rows = store.account_days(day).ok()?;
    rows.into_iter()
        .find(|r| r.day == day && r.account == account)?
        .value
}

/// The kept days added up, with the card's own figure for the day it was read.
fn summed(a: &Acct, rows: &[&AccountDay], now: DateTime<Utc>) -> Vec<Period> {
    let today = ny(now).0;
    let mut days: BTreeMap<NaiveDate, f64> = rows.iter().map(|r| (r.day, r.dollars)).collect();
    let waits = waits_for_open(a, rows, now);
    let live = a.pnls.iter().find(|p| p.key == "day");
    if let (Some(p), Some(at)) = (live, a.read_at) {
        let (day, t) = ny(at);
        let ended = t >= hm(20, 0) && days.contains_key(&day);
        if is_trading_day(day) && t >= hm(4, 0) && !waits && !ended {
            days.insert(day, p.dollars);
        }
    }
    let mut out = vec![];
    for (key, label, start) in spans(today) {
        let Some((&from, _)) = days.range(start..=today).next() else {
            continue;
        };
        let missing = from
            .iter_days()
            .take_while(|d| *d < today)
            .filter(|d| is_trading_day(*d) && !days.contains_key(d))
            .count();
        out.push(Period {
            key,
            label,
            dollars: cents(days.range(start..=today).map(|(_, d)| d).sum()),
            from,
            late: starts_late(from, start),
            missing,
            waits,
            worked: false,
            src: format!("{}'s own day figures since {from}, added up", a.broker),
        });
    }
    out
}

/// The dollars moved into the account after `from` and up to `to`; None where a transfer has no
/// dollars, or cannot be told to be before or after either.
fn moved(list: &[Transfer], from: DateTime<Utc>, to: DateTime<Utc>) -> Option<f64> {
    let first = ny(from).0;
    let mut sum = 0.0;
    for m in list {
        let at = match &m.created_at {
            Some(t) => Some(DateTime::parse_from_rfc3339(t).ok()?.with_timezone(&Utc)),
            None => None,
        };
        let day: Option<NaiveDate> = match &m.date {
            Some(d) => Some(d.get(..10)?.parse().ok()?),
            None => None,
        };
        let after = match (at, day) {
            (Some(t), _) if t > to - Duration::minutes(1) => return None,
            (Some(t), Some(d)) if t > from && d < first || t <= from && d > first => return None,
            (Some(t), _) => t > from,
            (None, Some(d)) if d != first => d > first,
            _ => return None,
        };
        if after {
            sum += m.dollars?;
        }
    }
    Some(sum)
}

/// Alpaca's day figure, its value now less its value at its last close, with the money moved in
/// since taken off; None where a transfer cannot be told. Before 4:00, after 20:00 and on a
/// closed day either of the two last closes may be the one Alpaca counts from.
pub(crate) fn day_less_moved(raw: f64, list: &[Transfer], at: DateTime<Utc>) -> Option<f64> {
    let (day, t) = ny(at);
    let open = is_trading_day(day) && t >= hm(4, 0) && t < hm(20, 0);
    let mut nets = (0..=15)
        .map(|n| day - Days::new(n))
        .filter(|d| is_trading_day(*d) && !(open && *d == day))
        .map(|d| ny_time(d, 16, 0))
        .filter(|close| *close <= at)
        .take(if open { 1 } else { 2 })
        .map(|close| moved(list, close, at));
    let net = nets.next()??;
    nets.all(|n| n == Some(net)).then_some(raw - net)
}

/// The card's own day figure without the deposits and withdrawals, or the words that they may be
/// in it. After the periods, which are worked out from Alpaca's own.
fn take_moved_off_day(a: &mut Acct, list: Option<&[Transfer]>) {
    let (Some(at), Some(value)) = (a.read_at, a.figure("equity")) else {
        return;
    };
    let Some(p) = a.pnls.iter_mut().find(|p| p.key == "day") else {
        return;
    };
    let last = value - p.dollars;
    let why = match list.map(|l| day_less_moved(p.dollars, l, at)) {
        Some(Some(dollars)) => {
            p.dollars = dollars;
            p.pct = (last > 0.0).then(|| dollars / last * 100.0);
            p.src += ", less deposits and withdrawals since (GET /v2/account/activities)";
            return;
        }
        Some(None) => TRANSFER_UNCLEAR,
        None => DEPOSITS_UNREAD,
    };
    p.src += &format!("; {why}: deposits and withdrawals may be in it");
}

/// Alpaca's day figure has deposits in it, so its periods go from value to value instead: the
/// account's value now, less its value at the last close before the first kept day, less what was
/// moved in since. A day between with no row is inside it all the same.
fn by_value(
    a: &Acct,
    rows: &[&AccountDay],
    transfers: Option<&[Transfer]>,
    now: DateTime<Utc>,
) -> (Vec<Period>, Option<&'static str>) {
    let (Some(at), Some(value)) = (a.read_at, a.figure("equity")) else {
        return (vec![], Some(NO_DAY));
    };
    let today = ny(now).0;
    let mut starts: BTreeMap<NaiveDate, f64> = rows
        .iter()
        .filter_map(|r| Some((r.day, r.value? - r.dollars)))
        .collect();
    let (day, t) = ny(at);
    if let Some(p) = a.pnls.iter().find(|p| p.key == "day")
        && is_trading_day(day)
        && t >= hm(4, 0)
    {
        starts.entry(day).or_insert(value - p.dollars);
    }
    let mut out = vec![];
    let mut why = None;
    for (key, label, start) in spans(today) {
        let Some((&from, begun)) = starts.range(start..=today).next() else {
            continue;
        };
        let Some(transfers) = transfers else {
            return (vec![], Some(DEPOSITS_UNREAD));
        };
        let close = (1..=15)
            .map(|n| from - Days::new(n))
            .find(|d| is_trading_day(*d))
            .map(|d| ny_time(d, 16, 0));
        let Some(net) = close.and_then(|c| moved(transfers, c, at)) else {
            why = Some(TRANSFER_UNCLEAR);
            continue;
        };
        out.push(Period {
            key,
            label,
            dollars: cents(value - begun - net),
            from,
            late: starts_late(from, start),
            missing: 0,
            waits: false,
            worked: true,
            src: format!(
                "worked out: Alpaca's account value now, less its value at the close before {from}, less deposits and withdrawals since (GET /v2/account/activities)"
            ),
        });
    }
    if out.is_empty() && why.is_none() {
        why = Some(NONE_KEPT);
    }
    (out, why)
}

/// An account's periods, or in few words why it has none.
fn periods_of(
    a: &Acct,
    rows: &[&AccountDay],
    transfers: Option<&[Transfer]>,
    now: DateTime<Utc>,
) -> (Vec<Period>, Option<&'static str>) {
    let has_day = a.pnls.iter().any(|p| p.key == "day");
    match a.broker {
        _ if a.read_at.is_none() || a.figures.is_empty() => (vec![], Some(NOT_READ)),
        "Alpaca" => by_value(a, rows, transfers, now),
        "Webull" if has_day || !rows.is_empty() => {
            let out = summed(a, rows, now);
            let why = match out.len() {
                0..3 if waits_for_open(a, rows, now) => Some(FROM_OPEN),
                0 => Some(NONE_KEPT),
                _ => None,
            };
            (out, why)
        }
        // Its day figure adds up only the positions still held.
        "Schwab" if has_day => (vec![], Some(OPEN_ONLY)),
        _ => (vec![], Some(NO_DAY)),
    }
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    /// Keeps the cards' day figures and gives each card its periods; true when one still waits for
    /// its transfers. A store that does not answer costs the periods, never the page.
    pub(crate) fn account_periods(&self, accts: &mut [Acct]) -> bool {
        let now = self.host.now();
        let mut rows = match self.store().account_days(reach(now)) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("screen: the kept day figures did not read: {e}");
                return false;
            }
        };
        for new in accts.iter().filter_map(row_of) {
            let old = rows
                .iter()
                .position(|r| r.account == new.account && r.day == new.day);
            if old.is_some_and(|i| rows[i].read_at >= new.read_at) {
                continue;
            }
            if let Err(e) = self.store().keep_account_day(&new) {
                eprintln!("screen: a day figure was not kept: {e}");
            }
            match old {
                Some(i) => rows[i] = new,
                None => rows.push(new),
            }
        }
        let mut waits = false;
        for a in accts {
            let mine: Vec<&AccountDay> = rows.iter().filter(|r| r.account == a.days_key).collect();
            let transfers = self.alpaca_transfers_of(a);
            waits |= a.broker == "Alpaca" && a.read_at.is_some() && transfers.is_none();
            (a.periods, a.periods_why) = periods_of(a, &mine, transfers.as_deref(), now);
            if a.broker == "Alpaca" {
                let last = self.alpaca_transfers_last(&a.days_key);
                take_moved_off_day(a, last.as_deref());
            }
        }
        waits
    }

    /// One look of the clock: Alpaca's transfers where its money was read since, and from 19:55 to
    /// 20:00 New York on a trading day the accounts, read as the page's Refresh reads them, again
    /// while one with days kept this week has not answered, but whatever woke it no sooner than
    /// LOOK_EVERY after the last. Reads only.
    pub async fn account_days_step(&self) {
        self.alpaca_transfers_read().await;
        let now = self.host.now();
        let (day, t) = ny(now);
        let due = is_trading_day(day) && t >= hm(19, 55) && t < hm(20, 0);
        if !due || *self.days.done.lock().expect("days") == Some(day) {
            return;
        }
        {
            let mut passed = self.days.passed.lock().expect("days");
            if passed.is_some_and(|p| now - p < Duration::seconds(LOOK_EVERY.as_secs() as i64)) {
                return;
            }
            *passed = Some(now);
        }
        self.start_account_reads(true);
        let landed = async {
            self.alpaca.money_reads_done().await;
            self.webull.money_reads_done().await;
            self.moomoo_money_read_done().await;
        };
        let _ = tokio::time::timeout(PASS_WAITS, landed).await;
        let mut accts = self.all_accounts(true).await;
        self.account_periods(&mut accts);
        let from = ny_time(day, 19, 55);
        let read = |key: &str| {
            accts
                .iter()
                .any(|a| a.days_key == key && a.read_at.is_some_and(|t| t >= from))
        };
        let whole = self
            .store()
            .account_days(day - Days::new(7))
            .is_ok_and(|rows| rows.iter().all(|r| read(&r.account)));
        if whole {
            *self.days.done.lock().expect("days") = Some(day);
        }
    }
}

pub fn start<P: OrderPort + 'static, M: Messenger + Clone + 'static>(app: &App<P, M>) {
    let a = app.clone();
    tokio::spawn(async move {
        loop {
            let _ = tokio::time::timeout(LOOK_EVERY, a.days.wake.notified()).await;
            a.account_days_step().await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::{AlpacaMoney, WebullMoney, alpaca_acct, webull_acct};
    use crate::broker::Shelf;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    fn webull(dollars: &str, at: DateTime<Utc>) -> Acct {
        let money = WebullMoney {
            cash: Some("100".into()),
            settled_cash: None,
            unsettled_cash: None,
            buying_power: None,
            net_liquidation: Some("1000".into()),
            figures: vec![("day_profit_loss", dollars.into())],
        };
        webull_acct(
            true,
            "ACCT1",
            "CASH",
            Some(&money),
            "x",
            &Shelf::default(),
            Some(at),
        )
    }

    fn alpaca(equity: &str, last: &str, at: DateTime<Utc>) -> Acct {
        let money = AlpacaMoney {
            number: "…789".into(),
            cash: equity.into(),
            buying_power: equity.into(),
            equity: Some(equity.into()),
            last_equity: Some(last.into()),
            figures: vec![],
        };
        alpaca_acct(true, Some(&money), "x", &Shelf::default(), Some(at))
    }

    fn row(day: NaiveDate, dollars: f64, value: Option<f64>) -> AccountDay {
        AccountDay {
            account: "a".into(),
            day,
            dollars,
            worked: false,
            value,
            read_at: String::new(),
        }
    }

    /// Each period as its key, dollars, first day, whether it starts late, and days missing.
    fn said(p: &[Period]) -> Vec<(&str, f64, NaiveDate, bool, usize)> {
        p.iter()
            .map(|p| (p.key, p.dollars, p.from, p.late, p.missing))
            .collect()
    }

    #[test]
    fn money_moved_since_alpaca_s_close_is_no_part_of_its_day() {
        let one = |dollars: Option<f64>, at: &str| {
            vec![Transfer {
                created_at: Some(at.into()),
                date: Some(at[..10].into()),
                dollars,
            }]
        };
        let wed = d(2026, 12, 16);
        let noon = ny_time(wed, 12, 0);
        let day = |l: &[Transfer], at| day_less_moved(-500.0, l, at);
        let out = |at: &str| one(Some(-500.0), at);
        assert_eq!(day(&[], noon), Some(-500.0));
        assert_eq!(day(&out("2026-12-16T15:00:00Z"), noon), Some(0.0));
        assert_eq!(day(&out("2026-12-15T23:00:00Z"), noon), Some(0.0));
        assert_eq!(day(&out("2026-12-15T20:00:00Z"), noon), Some(-500.0));
        assert_eq!(day(&one(None, "2026-12-16T15:00:00Z"), noon), None);
        assert_eq!(day(&one(None, "2026-12-14T15:00:00Z"), noon), Some(-500.0));
        // After the close it still counts from the day before's, and from 20:00 on it may not.
        let moved_today = out("2026-12-16T15:00:00Z");
        assert_eq!(day(&moved_today, ny_time(wed, 19, 59)), Some(0.0));
        assert_eq!(day(&moved_today, ny_time(wed, 20, 0)), None);
        assert_eq!(day(&moved_today, ny_time(d(2026, 12, 17), 3, 59)), None);
        assert_eq!(
            day(&moved_today, ny_time(d(2026, 12, 17), 4, 0)),
            Some(-500.0)
        );
        let sat = ny_time(d(2026, 12, 19), 12, 0);
        assert_eq!(day(&out("2026-12-19T14:00:00Z"), sat), Some(0.0));
        assert_eq!(day(&out("2026-12-18T15:00:00Z"), sat), None);
        assert_eq!(day(&moved_today, sat), Some(-500.0));
        // On Monday what was moved on the weekend counts too.
        let monday = ny_time(d(2026, 12, 21), 10, 0);
        assert_eq!(day(&out("2026-12-19T14:00:00Z"), monday), Some(0.0));
    }

    #[test]
    fn a_read_is_kept_only_for_a_trading_day_and_in_its_hours() {
        let day = |at| row_of(&webull("12.5", at)).map(|r| r.day);
        let wed = d(2026, 12, 23);
        assert_eq!(day(ny_time(wed, 9, 30)), Some(wed));
        assert_eq!(day(ny_time(wed, 19, 59)), Some(wed));
        for (h, m) in [(0, 0), (9, 29), (20, 0), (23, 59)] {
            assert_eq!(day(ny_time(wed, h, m)), None, "{h}:{m}");
        }
        for off in [d(2026, 12, 25), d(2026, 12, 26), d(2026, 12, 27)] {
            assert_eq!(day(ny_time(off, 12, 0)), None, "{off}");
        }
        assert_eq!(day(ny_time(d(2026, 12, 24), 19, 55)), Some(d(2026, 12, 24)));
    }

    #[test]
    fn webull_s_days_add_up_with_the_card_s_own_figure_for_today() {
        let kept = [
            row(d(2026, 12, 24), 100.0, None),
            row(d(2026, 12, 28), 10.0, None),
            row(d(2026, 12, 30), -4.0, None),
            row(d(2026, 12, 31), 999.0, None),
        ];
        let rows: Vec<&AccountDay> = kept.iter().collect();
        let thu = d(2026, 12, 31);
        let noon = ny_time(thu, 12, 0);
        let whole = summed(&webull("5.25", noon), &rows, noon);
        assert_eq!(
            said(&whole),
            [
                ("week", 11.25, d(2026, 12, 28), false, 1),
                ("month", 111.25, d(2026, 12, 24), true, 1),
                ("year", 111.25, d(2026, 12, 24), true, 1),
            ]
        );
        // After 20:00 the broker may have begun its next day: the day's kept figure stands.
        let night = ny_time(thu, 21, 0);
        assert_eq!(summed(&webull("0", night), &rows, night)[0].dollars, 1005.0);
        // On the weekend after New Year the week is still the old year's, and the new month and
        // year have no day yet.
        let sat = ny_time(d(2027, 1, 2), 12, 0);
        assert_eq!(
            said(&summed(&webull("999", sat), &rows, sat)),
            [("week", 1005.0, d(2026, 12, 28), false, 1)]
        );
        // Monday before the open the card still shows Thursday's figure: it is not Monday's.
        let early = ny_time(d(2027, 1, 4), 8, 0);
        assert_eq!(summed(&webull("999", early), &rows, early), []);
        let monday = ny_time(d(2027, 1, 4), 10, 0);
        let first = d(2027, 1, 4);
        assert_eq!(
            said(&summed(&webull("7", monday), &rows, monday)),
            [
                ("week", 7.0, first, false, 0),
                ("month", 7.0, first, false, 0),
                ("year", 7.0, first, false, 0),
            ]
        );
        // Yesterday's read, still kept today, is yesterday's.
        let late = summed(&webull("999", noon), &rows, ny_time(d(2027, 1, 1), 12, 0));
        assert_eq!(late[0].dollars, 1005.0);
    }

    #[test]
    fn before_the_open_webull_s_figure_is_not_yet_today_s() {
        let kept = [row(d(2026, 12, 28), 100.0, None)];
        let rows: Vec<&AccountDay> = kept.iter().collect();
        let of = |dollars: &str, day: u32, h: u32, m: u32| {
            let at = ny_time(d(2026, 12, day), h, m);
            let (p, why) = periods_of(&webull(dollars, at), &rows, None, at);
            (
                p.iter().map(|p| (p.dollars, p.waits)).collect::<Vec<_>>(),
                why,
            )
        };
        // Monday's 100 moved to 130 overnight: Tuesday morning it is not 230.
        assert_eq!(of("130", 29, 8, 0), (vec![(100.0, true); 3], None));
        assert_eq!(of("130", 29, 9, 29), (vec![(100.0, true); 3], None));
        assert_eq!(of("7", 29, 9, 30), (vec![(107.0, false); 3], None));
        assert_eq!(of("0", 29, 8, 0), (vec![(100.0, false); 3], None));
        // The next Monday, a new week and year: nothing of theirs is known until the open.
        let at = ny_time(d(2027, 1, 4), 8, 0);
        assert_eq!(
            periods_of(&webull("130", at), &rows, None, at),
            (vec![], Some(FROM_OPEN))
        );
        // With no day kept there is nothing to count twice.
        let at = ny_time(d(2026, 12, 29), 8, 0);
        let (p, why) = periods_of(&webull("130", at), &[], None, at);
        assert_eq!((p[0].dollars, p[0].waits, why), (130.0, false, None));
    }

    fn transfer(created_at: &str, dollars: Option<f64>) -> Transfer {
        Transfer {
            created_at: Some(created_at.into()),
            date: Some(created_at[..10].into()),
            dollars,
        }
    }

    #[test]
    fn a_deposit_at_alpaca_is_never_a_profit() {
        // Kept first on the 24th, worth 1,000 after making 10: it began at 990.
        let kept = [row(d(2026, 12, 24), 10.0, Some(1000.0))];
        let rows: Vec<&AccountDay> = kept.iter().collect();
        let now = ny_time(d(2026, 12, 28), 12, 0);
        let a = alpaca("1560", "1020", now);
        let of = |list: &[Transfer]| periods_of(&a, &rows, Some(list), now);
        let deposit = transfer("2026-12-28T15:00:00Z", Some(500.0));
        let before = transfer("2026-12-22T15:00:00Z", Some(900.0));
        let (p, why) = of(&[before.clone(), deposit.clone()]);
        assert_eq!(
            said(&p),
            [
                ("week", 40.0, d(2026, 12, 28), false, 0),
                ("month", 70.0, d(2026, 12, 24), true, 0),
                ("year", 70.0, d(2026, 12, 24), true, 0),
            ]
        );
        assert!(why.is_none() && p.iter().all(|p| p.worked));
        let out = transfer("2026-12-24T22:00:00Z", Some(-100.0));
        assert_eq!(of(&[deposit.clone(), out]).0[1].dollars, 170.0);

        assert_eq!(
            periods_of(&a, &rows, None, now),
            (vec![], Some(DEPOSITS_UNREAD))
        );
        // Shares moved in, a deposit seconds before the read, one whose two dates disagree on the
        // side of the start, and one that cannot be read: no figure is made around any of them.
        let shares = transfer("2026-12-28T15:00:00Z", None);
        let just = transfer("2026-12-28T16:59:30Z", Some(500.0));
        let torn = Transfer {
            date: Some("2026-12-20".into()),
            ..deposit.clone()
        };
        let blank = Transfer {
            created_at: None,
            date: None,
            dollars: Some(1.0),
        };
        for bad in [shares, just, torn, blank] {
            assert_eq!(
                of(std::slice::from_ref(&bad)),
                (vec![], Some(TRANSFER_UNCLEAR)),
                "{bad:?}"
            );
        }
        // Shares moved in before Monday's start leave the week whole.
        let (p, why) = of(&[transfer("2026-12-24T15:00:00Z", None)]);
        assert_eq!(
            (p.len(), p[0].key, why),
            (1, "week", Some(TRANSFER_UNCLEAR))
        );
    }

    #[test]
    fn a_broker_whose_figure_cannot_be_added_up_says_why() {
        let at = ny_time(d(2026, 12, 23), 12, 0);
        let of = |broker, a: Acct| periods_of(&Acct { broker, ..a }, &[], None, at);
        let with = webull("5", at);
        let without = Acct {
            pnls: vec![],
            ..with.clone()
        };
        assert_eq!(of("Schwab", with.clone()), (vec![], Some(OPEN_ONLY)));
        assert_eq!(of("Schwab", without.clone()), (vec![], Some(NO_DAY)));
        assert_eq!(of("Moomoo", without), (vec![], Some(NO_DAY)));
        let unread = Acct {
            read_at: None,
            ..with
        };
        assert_eq!(of("Webull", unread), (vec![], Some(NOT_READ)));
    }
}
