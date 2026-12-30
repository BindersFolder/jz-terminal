use jzhistory::{days_from_date, write_pack, Info, Library, Pack, Size, SourceBar};
use std::path::PathBuf;

fn info(base: u32) -> Info {
    Info {
        market: "NQ".into(),
        name: "Nasdaq 100 futures".into(),
        tick: 0.25,
        decimals: 2,
        point_value: 20.0,
        base,
    }
}

/// 18:00 New York the evening before `date`, in summer (22:00 UTC) or winter (23:00 UTC).
fn open_of(date: u32, winter: bool) -> i64 {
    (days_from_date(date) - 1) * 86_400 + if winter { 23 } else { 22 } * 3600
}

fn bar(date: u32, open_utc: i64, dt: i64, price: f64) -> SourceBar {
    SourceBar {
        date,
        open_utc,
        time: open_utc + dt,
        ohlc: [price, price + 1.0, price - 0.5, price + 0.25],
        volume: 7,
        contract: "NQU4".into(),
    }
}

/// Every minute of a full session.
fn session(date: u32, winter: bool, price: f64) -> Vec<SourceBar> {
    let open = open_of(date, winter);
    (0..1380)
        .map(|m| bar(date, open, m * 60, price + (m % 10) as f64 * 0.25))
        .collect()
}

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("jzhistory-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn library(name: &str, minutes: &[SourceBar], seconds: &[SourceBar]) -> (Library, PathBuf) {
    let dir = folder(name);
    std::fs::write(
        dir.join("NQ-1m.jzh"),
        write_pack(&info(60), minutes).unwrap(),
    )
    .unwrap();
    if !seconds.is_empty() {
        std::fs::write(
            dir.join("NQ-1s.jzh"),
            write_pack(&info(1), seconds).unwrap(),
        )
        .unwrap();
    }
    let lib = Library::open(&dir);
    assert!(lib.refused.is_empty(), "{:?}", lib.refused);
    (lib, dir)
}

#[test]
fn the_evening_of_july_31_2024_is_sealed() {
    // 16:59 New York on July 31 is the last minute that may be shown.
    let last = session(20240731, false, 19_000.0);
    assert!(write_pack(&info(60), &last).is_ok());
    // One minute after 18:00 the same evening belongs to the August 1 session.
    let sealed = vec![bar(20240801, open_of(20240801, false), 60, 19_000.0)];
    let e = write_pack(&info(60), &sealed).unwrap_err().to_string();
    assert!(e.contains("sealed"), "{e}");
    // The same bar can't be slipped in under the allowed date either.
    let mut slipped = last;
    slipped.push(SourceBar {
        time: open_of(20240801, false) + 60,
        ..slipped[0].clone()
    });
    assert!(write_pack(&info(60), &slipped).is_err());
    let relabelled = vec![bar(20240731, open_of(20240801, false), 60, 19_000.0)];
    assert!(write_pack(&info(60), &relabelled).is_err());
}

#[test]
fn sessions_before_october_2021_are_sealed() {
    assert!(write_pack(&info(60), &session(20210930, false, 14_000.0)).is_err());
    assert!(write_pack(&info(60), &session(20211001, false, 14_000.0)).is_ok());
}

#[test]
fn a_file_edited_to_a_sealed_date_is_refused() {
    let dir = folder("edited");
    let mut bytes = write_pack(&info(60), &session(20240731, false, 19_000.0)).unwrap();
    let at = bytes
        .windows(4)
        .position(|w| w == 20240731u32.to_le_bytes())
        .unwrap();
    bytes[at..at + 4].copy_from_slice(&20240801u32.to_le_bytes());
    std::fs::write(dir.join("NQ-1m.jzh"), &bytes).unwrap();
    let lib = Library::open(&dir);
    assert!(lib.markets.is_empty());
    assert!(lib.refused[0].contains("sealed"), "{:?}", lib.refused);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn damaged_or_cut_files_are_errors_and_never_panic() {
    let dir = folder("damaged");
    let good = write_pack(&info(60), &session(20240731, false, 19_000.0)).unwrap();
    let path = dir.join("x.jzh");
    let mut n = 0;
    for cut in (0..good.len()).step_by(97) {
        std::fs::write(&path, &good[..cut]).unwrap();
        assert!(Pack::open(&path).is_err(), "cut at {cut}");
    }
    for at in (0..good.len()).step_by(61) {
        let mut b = good.clone();
        b[at] ^= 0x55;
        std::fs::write(&path, &b).unwrap();
        if let Ok(p) = Pack::open(&path) {
            n += usize::from(p.read(0).is_err());
        }
    }
    assert!(n > 50, "a changed byte in the bars must be noticed ({n})");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn what_goes_in_comes_out() {
    let mut bars = session(20240730, false, 19_000.0);
    bars.extend(session(20240731, false, 19_100.0));
    for b in bars.iter_mut().skip(200) {
        b.contract = "NQZ4".into();
    }
    let (lib, dir) = library("same", &bars, &[]);
    let pack = &lib.markets[0].minutes;
    assert_eq!(pack.info, info(60));
    let back: Vec<_> = (0..2).flat_map(|i| pack.read(i).unwrap()).collect();
    assert_eq!(back.len(), bars.len());
    for (a, b) in back.iter().zip(&bars) {
        assert_eq!(
            (a.time, [a.open, a.high, a.low, a.close], a.volume),
            (b.time, b.ohlc, b.volume as f64)
        );
    }
    assert_eq!(pack.sessions[0].roll, Some(("NQU4".into(), bars[200].time)));
    assert_eq!(pack.sessions[1].roll, None);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_contract_that_changes_at_the_open_is_marked() {
    let mut next = session(20220615, false, 11_100.0);
    next.iter_mut().for_each(|b| b.contract = "NQZ4".into());
    let days = [
        session(20220614, false, 11_000.0),
        next,
        session(20240730, false, 19_000.0),
    ];
    let (lib, dir) = library("open-roll", &days.concat(), &[]);
    let s = &lib.markets[0].minutes.sessions;
    assert_eq!(s[1].roll, Some(("NQU4".into(), s[1].open)));
    // Two years later is another stretch, not a change of contract.
    assert_eq!((&s[0].roll, &s[2].roll), (&None, &None));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_date_that_does_not_exist_is_refused() {
    for date in [20240699, 20239901, 20240732] {
        assert!(!jzhistory::allowed(date), "{date}");
    }
    let sealed = session(20240699, false, 19_000.0);
    assert!(write_pack(&info(60), &sealed).is_err());
}

#[test]
fn odd_input_is_refused() {
    let good = session(20240731, false, 19_000.0);
    let with = |f: &dyn Fn(&mut Vec<SourceBar>)| {
        let mut b = good.clone();
        f(&mut b);
        write_pack(&info(60), &b).is_err()
    };
    assert!(with(&|b| b[5].ohlc[0] = 19_000.1), "a price between ticks");
    assert!(with(&|b| b[5].ohlc[1] = 18_000.0), "a high under the open");
    assert!(with(&|b| b.swap(3, 4)), "bars out of order");
    assert!(with(&|b| b[5].time += 30), "half a minute");
    assert!(with(&|b| b[5].ohlc[0] = f64::NAN), "no price");
    assert!(with(&|b| b.clear()), "nothing");
}

#[test]
fn hours_and_days_follow_the_session() {
    let mut bars = session(20240729, false, 100.0);
    bars.extend(session(20240730, false, 200.0));
    bars.extend(session(20240731, false, 300.0));
    let (lib, dir) = library("sizes", &bars, &[]);
    let m = lib.market("nq").unwrap();
    let open = open_of(20240730, false);

    let four = m.around(Size::Seconds(4 * 3600), open, 2, 6).unwrap().bars;
    // 18, 22, 2, 6, 10 and 14 o'clock New York; the last one of a session is 3 hours long.
    let hours: Vec<i64> = four.iter().map(|b| (b.time - open) / 3600).collect();
    assert_eq!(hours, [-8, -4, 0, 4, 8, 12, 16, 20]);
    assert_eq!(four[7].volume, 180.0 * 7.0);

    let day = m.around(Size::Days(1), open, 5, 5).unwrap();
    assert_eq!(
        day.bars.iter().map(|b| b.time / 86_400).collect::<Vec<_>>(),
        [20240729, 20240730, 20240731].map(days_from_date)
    );
    assert_eq!(
        (
            day.bars[1].open,
            day.bars[1].high,
            day.bars[1].low,
            day.bars[1].volume
        ),
        (200.0, 203.25, 199.5, 1380.0 * 7.0)
    );
    assert!(!day.more);

    // July 29, 2024 was a Monday.
    let week = m.around(Size::Weeks(1), open, 5, 5).unwrap().bars;
    assert_eq!(
        (week.len(), week[0].time / 86_400),
        (1, days_from_date(20240729))
    );
    let month = m.around(Size::Months(1), open, 5, 5).unwrap().bars;
    assert_eq!(
        (month.len(), month[0].time / 86_400),
        (1, days_from_date(20240701))
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_window_has_what_was_asked_for_and_says_when_history_ends() {
    let mut bars = session(20240729, false, 100.0);
    bars.extend(session(20240730, false, 200.0));
    bars.extend(session(20240731, false, 300.0));
    let (lib, dir) = library("window", &bars, &[]);
    let m = &lib.markets[0];
    let at = open_of(20240730, false) + 930 * 60; // 9:30
    let w = m.around(Size::Seconds(60), at, 1000, 500).unwrap();
    assert_eq!((w.bars.len(), w.more), (1500, true));
    assert_eq!(w.bars[1000].time, at);
    assert!(w.bars.windows(2).all(|p| p[0].time < p[1].time));

    // Following on from the end gives the next bars, with none missed or doubled.
    let more = m
        .next(Size::Seconds(60), w.bars[1499].time, 10_000)
        .unwrap();
    assert!(!more.more);
    assert_eq!(more.bars[0].time, w.bars[1499].time + 60);
    assert_eq!(more.bars.last().unwrap().time, bars.last().unwrap().time);
    assert!(m
        .next(Size::Seconds(60), more.bars.last().unwrap().time, 10)
        .unwrap()
        .bars
        .is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn seconds_never_jump_from_one_month_to_the_other() {
    let minutes = session(20240731, false, 100.0);
    let seconds = |date: u32| -> Vec<SourceBar> {
        (0..500)
            .map(|s| bar(date, open_of(date, false), s, 100.0))
            .collect()
    };
    let mut s = seconds(20220630);
    s.extend(seconds(20240701));
    let (lib, dir) = library("seconds", &minutes, &s);
    let m = &lib.markets[0];
    let w = m
        .around(Size::Seconds(1), open_of(20240701, false) + 100, 2000, 50)
        .unwrap();
    assert_eq!(
        (w.bars.len(), w.bars[0].time),
        (150, open_of(20240701, false))
    );
    let w = m
        .around(Size::Seconds(1), open_of(20220630, false) + 100, 0, 5000)
        .unwrap();
    assert_eq!((w.bars.len(), w.more), (400, false));
    assert!(m
        .around(Size::Seconds(1), open_of(20230315, false), 10, 10)
        .is_err());
    std::fs::remove_dir_all(dir).unwrap();
}
