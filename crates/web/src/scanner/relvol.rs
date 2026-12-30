//! A stock's volume today against its normal, both of the whole market.

use chrono::{DateTime, Duration, NaiveDate, Timelike, Utc};
use engine::calendar;
use serde::Serialize;

use super::engine::Sym;
use super::feed::{BarVolumes, DayVolumes, Tape};
use super::pillars::{self, MIN_NORMAL_SHARES, Profile};

/// How long a whole-market volume still counts while the feeds bring only one exchange's.
const HELD_FOR: Duration = Duration::minutes(15);

const ONE_EXCHANGE: &str = "one exchange only";

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct RelVol {
    #[serde(skip)]
    pub value: Option<f64>,
    /// What the pillar goes by: a ratio that is sure, or none.
    #[serde(skip)]
    pub scored: Option<f64>,
    #[serde(skip)]
    pub by_time: Option<f64>,
    #[serde(skip)]
    pub day: Option<f64>,
    #[serde(skip)]
    pub avg: Option<f64>,
    /// `by_time`: against the same time of earlier days. `at_least`: that normal is under
    /// `MIN_NORMAL_SHARES` and counts as that many. `day`: against whole days.
    pub basis: Option<&'static str>,
    pub volume: Option<f64>,
    pub at: Option<DateTime<Utc>>,
    pub source: Option<&'static str>,
    pub tape: Option<Tape>,
    pub normal: Option<f64>,
    pub normal_source: Option<&'static str>,
    /// Why the pillar is unknown.
    pub why: Option<String>,
}

fn whole_day(s: &Sym) -> Option<&DayVolumes> {
    s.day.as_ref().filter(|d| d.tape == Tape::Whole)
}

fn whole_bars(s: &Sym) -> Option<&BarVolumes> {
    s.bars.as_ref().filter(|b| b.tape == Tape::Whole)
}

/// The average of the last `n` days before `today`, none where only one exchange was read.
pub fn average(s: &Sym, today: NaiveDate, n: usize) -> Option<f64> {
    pillars::average_daily(&whole_day(s)?.days, today, n)
}

/// The normal day by its minutes, of trading days only, none where only one exchange was read.
/// The oldest day is left out where there are others: the read may begin in the middle of it.
pub fn normal_day(s: &Sym, today: NaiveDate) -> Option<Profile> {
    let b = whole_bars(s)?;
    let day = |t: DateTime<Utc>| pillars::minute_of(t).0;
    let mut past = b.bars.clone();
    past.retain(|(t, _)| day(*t) < today && calendar::is_trading_day(day(*t)));
    let oldest = past.iter().map(|(t, _)| day(*t)).min()?;
    if past.iter().any(|(t, _)| day(*t) > oldest) {
        past.retain(|(t, _)| day(*t) > oldest);
    }
    pillars::profile(&past, b.minutes, today)
}

/// Who read the volume in the print, and when; the price in it may be newer.
fn volume_read(s: &Sym) -> Option<(&'static str, DateTime<Utc>)> {
    let own = s.print.as_ref().map(|p| (p.source, p.read_at));
    s.volume_held.or(own)
}

/// The day's volume so far and the time it is of, none once it was held too long. From 8 pm on
/// it is the whole day's and stands.
pub fn volume_now(s: &Sym, now: DateTime<Utc>) -> Option<(f64, DateTime<Utc>)> {
    let volume = s.print.as_ref()?.whole_volume()?;
    let end = calendar::ny_time(calendar::scanner_day(now), 20, 0);
    let (at, now) = (volume_read(s)?.1.min(end), now.min(end));
    (s.volume_held.is_none() || now - at < HELD_FOR).then_some((volume, at))
}

/// `line` is the least that meets the pillar. A ratio that can only be too low is scored from
/// there on, and unknown under it.
pub fn of(s: &Sym, now: DateTime<Utc>, days: usize, line: f64) -> RelVol {
    let today = calendar::scanner_day(now);
    let p = s.print.as_ref().filter(|p| p.volume.is_some());
    let read = volume_read(s).filter(|_| p.is_some());
    let mut r = RelVol {
        avg: average(s, today, days),
        volume: p.and_then(|p| p.volume),
        tape: p.map(|p| p.tape),
        source: read.map(|r| r.0),
        at: read.map(|r| r.1),
        ..RelVol::default()
    };
    let Some((volume, at)) = volume_now(s, now) else {
        r.why = Some(match (r.tape, r.at) {
            (Some(Tape::Whole), Some(at)) => {
                let t = calendar::ny(at).1;
                let clock = format!("{}:{:02}", t.hour(), t.minute());
                format!("whole-market volume last read at {clock}")
            }
            (Some(Tape::OneExchange), _) => ONE_EXCHANGE.into(),
            _ => "no volume read yet today".into(),
        });
        return r;
    };
    let minute = pillars::minute_of(at).1;
    let usual = normal_day(s, today);
    let by_now = usual.as_ref().map(|n| pillars::normal_by(n, minute));
    let small = by_now.is_some_and(|n| n < MIN_NORMAL_SHARES);
    r.by_time = pillars::relvol_by_time(Some(volume), usual.as_ref(), at, MIN_NORMAL_SHARES);
    r.day = pillars::ratio(Some(volume), r.avg);
    let at_least = Some(volume / MIN_NORMAL_SHARES).filter(|x| small && *x >= line);
    let of_day = s.day.as_ref().map(|d| d.source);
    let of_bars = s.bars.as_ref().map(|b| b.source);
    (r.value, r.basis, r.normal, r.normal_source) = if r.by_time.is_some() {
        (r.by_time, Some("by_time"), by_now, of_bars)
    } else if at_least > r.day {
        (at_least, Some("at_least"), Some(MIN_NORMAL_SHARES), of_bars)
    } else if r.day.is_some() {
        (r.day, Some("day"), r.avg, of_day)
    } else {
        (None, None, by_now, of_bars.filter(|_| small))
    };
    r.scored = r.value.filter(|x| r.by_time.is_some() || *x >= line);
    if r.scored.is_none() {
        r.why = Some(why_unknown(s, today, days, small));
    }
    r
}

fn why_unknown(s: &Sym, today: NaiveDate, days: usize, small: bool) -> String {
    let one = |t: Option<Tape>| t == Some(Tape::OneExchange);
    let past = whole_day(s).map_or(0, |d| d.days.iter().filter(|x| x.0 < today).count());
    if small {
        "normal volume too small".into()
    } else if one(s.bars.as_ref().map(|b| b.tape)) || one(s.day.as_ref().map(|d| d.tape)) {
        ONE_EXCHANGE.into()
    } else if (1..days).contains(&past) {
        format!("under {days} days old")
    } else {
        "no candles yet".into()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::sync::{Arc, Mutex};

    use chrono::{DateTime, Duration, NaiveDate, Utc};
    use engine::calendar;
    use serde_json::Value;

    use crate::scanner::engine::{
        self as eng, EnrichmentPatch, EnrichmentPayload, Given, Settings, State, Sym,
    };
    use crate::scanner::feed::{
        BarVolumes, CandleBar, DailyBar, DayVolumes, Feed, Found, News, Print, Sources, Tape,
    };
    use crate::scanner::pillars;

    fn at(h: u32, m: u32, s: i64) -> DateTime<Utc> {
        calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 7).unwrap(), h, m)
            + Duration::seconds(s)
    }

    fn given<'a>(s: &'a Settings, now: DateTime<Utc>) -> Given<'a> {
        Given {
            now,
            settings: s,
            extra: &[],
            excluded: &|_| None,
            manual: &|_| None,
            news_asked: &|_| None,
            former_momo: &|_| None,
            fade_history: &|_| None,
        }
    }

    fn on() -> Settings {
        Settings {
            on: true,
            relvol_days: 30,
            ..Settings::default()
        }
    }

    fn print(
        sym: &str,
        last: f64,
        prev: f64,
        volume: f64,
        tape: Tape,
        now: DateTime<Utc>,
    ) -> Print {
        Print {
            symbol: sym.into(),
            last: Some(last),
            bid: Some(last - 0.01),
            ask: Some(last + 0.01),
            prev_close: Some(prev),
            change_pct: Some((last / prev - 1.0) * 100.0),
            volume: Some(volume),
            high: Some(last),
            low: Some(last),
            open: Some(prev),
            week52_high: None,
            week52_low: None,
            regular_last: None,
            print_at: Some(now),
            realtime: Some(true),
            exchange: None,
            asset_sub_type: None,
            source: if tape == Tape::Whole {
                "Webull"
            } else {
                "Alpaca"
            },
            tape,
            read_at: now,
        }
    }

    /// `n` past weekdays of one volume each, newest last.
    fn day(n: i64, volume: f64, tape: Tape, now: DateTime<Utc>) -> DayVolumes {
        let today = calendar::scanner_day(now);
        let candles: Vec<DailyBar> = (1..=n)
            .rev()
            .map(|i| DailyBar {
                date: today - Duration::days(i),
                open: 4.0,
                high: 4.2,
                low: 3.8,
                close: 4.0,
                volume,
            })
            .collect();
        DayVolumes {
            days: candles.iter().map(|c| (c.date, c.volume)).collect(),
            candles,
            split_adjusted: None,
            source: if tape == Tape::Whole {
                "Webull"
            } else {
                "Alpaca"
            },
            tape,
            read_at: now,
        }
    }

    /// Five past days whose volume up to 10:00 is `by_ten`, all of it in the 9:30 candle.
    fn bars(by_ten: f64, tape: Tape, now: DateTime<Utc>) -> BarVolumes {
        let today = calendar::scanner_day(now);
        let candles: Vec<CandleBar> = (1..=5)
            .map(|i| CandleBar {
                at: calendar::ny_time(today - Duration::days(i), 9, 30),
                open: 4.0,
                high: 4.1,
                low: 3.9,
                close: 4.0,
                volume: by_ten,
            })
            .collect();
        BarVolumes {
            bars: candles.iter().map(|c| (c.at, c.volume)).collect(),
            candles,
            minutes: 5,
            source: if tape == Tape::Whole {
                "Webull"
            } else {
                "Alpaca"
            },
            tape,
            read_at: now,
        }
    }

    fn volume_of(tape: Tape) -> f64 {
        if tape == Tape::Whole {
            10_350_000.0
        } else {
            61_000.0
        }
    }

    /// Answers for the whole market or for one exchange, as it is set, and counts what it is asked.
    struct Turning {
        tape: Mutex<Tape>,
        names: Vec<(String, f64)>,
        asked: Mutex<Vec<(DateTime<Utc>, &'static str, String)>>,
    }

    impl Turning {
        fn new(names: Vec<(String, f64)>, tape: Tape) -> Arc<Self> {
            Arc::new(Self {
                tape: Mutex::new(tape),
                names,
                asked: Mutex::new(vec![]),
            })
        }
        fn turn(&self, t: Tape) {
            *self.tape.lock().unwrap() = t;
        }
        fn count(&self, now: DateTime<Utc>, what: &'static str, sym: &str) -> Tape {
            self.asked.lock().unwrap().push((now, what, sym.into()));
            *self.tape.lock().unwrap()
        }
        fn sources(self: &Arc<Self>) -> Sources {
            Sources {
                market_wide: vec![self.clone()],
                sweep: None,
                prints: self.clone(),
                history: self.clone(),
                float: self.clone(),
                news: self.clone(),
                instrument: None,
                overnight: None,
            }
        }
    }

    impl Feed for Turning {
        fn name(&self) -> &'static str {
            "turning"
        }
        fn discover(&self, now: DateTime<Utc>) -> Result<Vec<Found>, String> {
            let tape = *self.tape.lock().unwrap();
            let found = |(i, (s, last)): (usize, &(String, f64))| Found {
                symbol: s.clone(),
                feed: "turning",
                rank: Some(i as u32 + 1),
                at: now,
                print: Some(print(s, *last, 4.0, volume_of(tape), tape, now)),
            };
            Ok(self.names.iter().enumerate().map(found).collect())
        }
        fn prints(&self, symbols: &[String], now: DateTime<Utc>) -> Result<Vec<Print>, String> {
            let tape = self.count(now, "prints", "");
            let volume = volume_of(tape);
            let last = |s: &String| self.names.iter().find(|n| n.0 == *s).map_or(5.0, |n| n.1);
            Ok(symbols
                .iter()
                .map(|s| print(s, last(s), 4.0, volume, tape, now))
                .collect())
        }
        fn day_volumes(&self, s: &str, now: DateTime<Utc>) -> Result<DayVolumes, String> {
            let tape = self.count(now, "day", s);
            let volume = if tape == Tape::Whole {
                9_000_000.0
            } else {
                53_000.0
            };
            Ok(day(60, volume, tape, now))
        }
        fn bar_volumes(&self, s: &str, now: DateTime<Utc>) -> Result<BarVolumes, String> {
            let tape = self.count(now, "bars", s);
            let normal = if tape == Tape::Whole {
                5_782_000.0
            } else {
                34_105.0
            };
            Ok(bars(normal, tape, now))
        }
        fn minute_bars(
            &self,
            s: &str,
            now: DateTime<Utc>,
        ) -> Result<crate::scanner::feed::MinuteBars, String> {
            let tape = self.count(now, "minute", s);
            Ok(crate::scanner::feed::MinuteBars {
                bars: vec![],
                source: "turning",
                tape,
                read_at: now,
            })
        }
        fn news(&self, _: &str, _: DateTime<Utc>, _: DateTime<Utc>) -> Result<News, String> {
            Ok(News::NotChecked { why: "w".into() })
        }
    }

    fn row(st: &State, sym: &str, s: &Settings, now: DateTime<Utc>) -> Value {
        eng::row_json(sym, &st.syms[sym], &given(s, now), &pillars::FIVE_PILLARS)
    }

    fn pillar(r: &Value) -> String {
        let checks = r["score"]["checks"].as_array().unwrap();
        let c = checks.iter().find(|c| c[0] == "rel_vol").unwrap();
        c[1].as_str().unwrap().to_string()
    }

    fn file(st: &mut State, sym: &str, now: DateTime<Utc>, payload: EnrichmentPayload) {
        let patch = EnrichmentPatch {
            day: calendar::scanner_day(now),
            now,
            sym: sym.into(),
            feed_name: "stand-in",
            payload,
        };
        eng::apply_enrichment_patches(st, vec![patch], calendar::scanner_day(now));
    }

    #[test]
    fn a_sunday_evening_and_a_day_cut_in_the_middle_are_no_normal_days() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 15).unwrap();
        let of = |d: u32, h: u32, v: f64| {
            let day = NaiveDate::from_ymd_opt(2026, 12, d).unwrap();
            (calendar::ny_time(day, h, 0), v)
        };
        let mut b = bars(1.0, Tape::Whole, calendar::ny_time(today, 10, 0));
        b.bars = vec![
            of(8, 15, 5_000.0),
            of(9, 9, 100_000.0),
            of(10, 9, 100_000.0),
            of(11, 9, 100_000.0),
            of(13, 20, 50.0),
            of(14, 9, 100_000.0),
        ];
        let mut s = Sym {
            bars: Some(b),
            ..Sym::default()
        };
        let normal = super::normal_day(&s, today).unwrap();
        assert_eq!(
            (normal.days, pillars::normal_by(&normal, 600)),
            (4, 100_000.0)
        );
        s.bars.as_mut().unwrap().bars = vec![of(14, 9, 70_000.0)];
        let normal = super::normal_day(&s, today).unwrap();
        assert_eq!(
            (normal.days, pillars::normal_by(&normal, 600)),
            (1, 70_000.0)
        );
    }

    #[test]
    fn a_feed_that_changes_tape_between_reads_leaves_one_steady_number() {
        let s = on();
        let f = Turning::new(vec![("JUNS".into(), 5.0)], Tape::Whole);
        let src = f.sources();
        let mut st = State::default();
        let mut seen = vec![];
        for (min, prints, candles) in [
            (35, Tape::Whole, Tape::Whole),
            (40, Tape::Whole, Tape::OneExchange),
            (45, Tape::Whole, Tape::Whole),
            (50, Tape::OneExchange, Tape::Whole),
            (55, Tape::OneExchange, Tape::OneExchange),
        ] {
            let now = at(10, min, 0);
            f.turn(prints);
            eng::tick(&src, &mut st, &given(&s, now));
            f.turn(candles);
            let cycle = (now, 1);
            let res = f.bar_volumes("JUNS", now);
            file(
                &mut st,
                "JUNS",
                now,
                EnrichmentPayload::AuditBars { cycle, res },
            );
            file(
                &mut st,
                "JUNS",
                now,
                EnrichmentPayload::Day(f.day_volumes("JUNS", now)),
            );
            let r = row(&st, "JUNS", &s, now);
            seen.push((
                (r["relvol"].as_f64().unwrap_or(-1.0) * 100.0).round() / 100.0,
                pillar(&r),
            ));
        }
        let steady = (1.79, "fail".to_string());
        assert_eq!(seen, vec![steady; 5]);
    }

    #[test]
    fn one_exchange_alone_is_unknown_with_its_reason_and_hides_nothing() {
        let s = on();
        let now = at(10, 0, 0);
        let mut st = State {
            day: Some(calendar::scanner_day(now)),
            ..State::default()
        };
        // 30,000 of one exchange's shares against its usual 3,000: ten times, and no pass.
        st.syms.insert(
            "HTCR".into(),
            Sym {
                print: Some(print("HTCR", 6.0, 4.0, 30_000.0, Tape::OneExchange, now)),
                day: Some(day(60, 3_000.0, Tape::OneExchange, now)),
                bars: Some(bars(10_500.0, Tape::OneExchange, now)),
                float: Some(float(12.0e6, now)),
                ..Sym::default()
            },
        );
        let r = row(&st, "HTCR", &s, now);
        assert_eq!(r["relvol"], Value::Null, "{r}");
        assert_eq!(r["relvol_read"]["why"], "one exchange only");
        assert_eq!(r["relvol_read"]["tape"], "one_exchange");
        assert_eq!(pillar(&r), "unknown");
        assert_eq!(
            r["below_floor"], false,
            "$180,000 of one exchange is no thin stock"
        );
        assert_eq!(r["low_volume"], false);
        assert_eq!(r["rotation"], Value::Null);
        assert_eq!(r["avg_vol_20d"], Value::Null);
        assert_eq!(r["pm_vol_pct"], Value::Null);
        assert_eq!(r["volume"], 30_000.0, "what was read still shows");
        assert_eq!(st.syms["HTCR"].print.as_ref().unwrap().source, "Alpaca");
    }

    fn float(shares: f64, now: DateTime<Utc>) -> crate::scanner::feed::FloatRead {
        crate::scanner::feed::FloatRead {
            float: Some((shares, calendar::scanner_day(now))),
            ceiling: None,
            stale: None,
            foreign: false,
            profile: None,
            corporate_actions: None,
            ipo: None,
            source: "SEC",
            short_interest: None,
            read_at: now,
        }
    }

    #[test]
    fn candles_of_one_exchange_stay_due_and_give_way_to_the_whole_market() {
        let s = on();
        let f = Turning::new(vec![("GPRO".into(), 5.0)], Tape::Whole);
        let src = f.sources();
        let mut st = State::default();
        let start = at(9, 45, 0);
        eng::tick(&src, &mut st, &given(&s, start));
        f.turn(Tape::OneExchange);
        file(
            &mut st,
            "GPRO",
            start,
            EnrichmentPayload::Day(f.day_volumes("GPRO", start)),
        );
        file(
            &mut st,
            "GPRO",
            start,
            EnrichmentPayload::Bars(f.bar_volumes("GPRO", start)),
        );
        let r = row(&st, "GPRO", &s, start);
        assert_eq!(r["relvol"], Value::Null, "{r}");
        assert_eq!(r["relvol_read"]["why"], "one exchange only");
        let next = |st: &State, now| {
            let b = eng::pick_enrichment_batch(st, &given(&s, now), false, &BTreeSet::new());
            (b.keys().first().map(|k| k.1), b.backlog)
        };
        let soon = start + Duration::minutes(1);
        assert_eq!(next(&st, soon).0, Some("minute"), "not asked again at once");
        let later = start + Duration::minutes(6);
        let gpro = st.syms.get_mut("GPRO").unwrap();
        gpro.minute_tried = Some(later);
        gpro.float_tried = Some(calendar::scanner_day(later));
        assert_eq!(next(&st, later).0, Some("day"), "but still due");
        f.turn(Tape::Whole);
        file(
            &mut st,
            "GPRO",
            later,
            EnrichmentPayload::Day(f.day_volumes("GPRO", later)),
        );
        file(
            &mut st,
            "GPRO",
            later,
            EnrichmentPayload::Bars(f.bar_volumes("GPRO", later)),
        );
        let r = row(&st, "GPRO", &s, later);
        assert_eq!(r["relvol_basis"], "by_time", "{r}");
        assert_eq!(r["relvol_read"]["normal"], 5_782_000.0);
        assert_eq!(
            next(&st, at(15, 0, 0)).0,
            Some("minute"),
            "whole ones are for the day"
        );
    }

    #[test]
    fn five_minutes_and_premarket_count_only_the_whole_market() {
        let s = on();
        let f = Turning::new(vec![("FRGT".into(), 5.0)], Tape::Whole);
        let src = f.sources();
        let mut st = State::default();
        for min in 0..8 {
            f.turn(if min == 3 {
                Tape::OneExchange
            } else {
                Tape::Whole
            });
            eng::tick(&src, &mut st, &given(&s, at(9, 20 + min, 0)));
        }
        let sym = &st.syms["FRGT"];
        assert!(
            sym.readings.iter().all(|r| r.1 == 10_350_000.0),
            "{:?}",
            sym.readings
        );
        assert_eq!(sym.pm_volume_seen, Some(10_350_000.0));
        let mut st = State::default();
        let none = Turning::new(vec![], Tape::OneExchange);
        st.pending.insert(
            "FRGT".into(),
            eng::Pending {
                feed: "turning",
                rank: None,
                added: at(9, 20, 0),
                last_asked: None,
                asks: 0,
            },
        );
        st.day = Some(calendar::scanner_day(at(9, 20, 0)));
        eng::tick(&none.sources(), &mut st, &given(&s, at(9, 20, 0)));
        let sym = &st.syms["FRGT"];
        assert_eq!(sym.print.as_ref().unwrap().volume, Some(61_000.0));
        assert!(
            sym.readings.is_empty(),
            "one exchange's count is no reading"
        );
        assert_eq!(sym.pm_volume_seen, None);
    }

    #[test]
    fn a_one_exchange_read_brings_only_its_price() {
        let s = on();
        let f = Turning::new(vec![("FRGT".into(), 5.0)], Tape::Whole);
        let src = f.sources();
        let mut st = State::default();
        eng::tick(&src, &mut st, &given(&s, at(10, 0, 0)));
        let now = at(10, 1, 0);
        // The small feed's last close is not adjusted for the split, the held one is.
        let mut p = print("FRGT", 5.6, 1.0, 900.0, Tape::OneExchange, now);
        p.open = Some(9.0);
        p.high = Some(5.8);
        struct One(Print);
        impl Feed for One {
            fn name(&self) -> &'static str {
                "one"
            }
            fn prints(&self, _: &[String], _: DateTime<Utc>) -> Result<Vec<Print>, String> {
                Ok(vec![self.0.clone()])
            }
        }
        let mut src = f.sources();
        src.prints = Arc::new(One(p));
        eng::tick(&src, &mut st, &given(&s, now));
        let got = st.syms["FRGT"].print.clone().unwrap();
        assert_eq!((got.last, got.source), (Some(5.6), "Alpaca"));
        assert_eq!(
            (got.volume, got.prev_close),
            (Some(10_350_000.0), Some(4.0))
        );
        assert!(
            (got.change_pct.unwrap() - 40.0).abs() < 1e-9,
            "{:?}",
            got.change_pct
        );
        assert_eq!((got.high, got.low), (Some(5.8), Some(5.0)));
        assert_eq!(got.open, Some(4.0));
        let r = row(&st, "FRGT", &s, now);
        assert_eq!(r["relvol_read"]["source"], "Webull", "{r}");
        assert_eq!(r["relvol_read"]["at"], serde_json::json!(at(10, 0, 0)));
    }

    #[test]
    fn the_days_number_stands_through_the_night() {
        struct Night;
        impl Feed for Night {
            fn name(&self) -> &'static str {
                "night"
            }
            fn prints(&self, s: &[String], now: DateTime<Utc>) -> Result<Vec<Print>, String> {
                let mut p = print(&s[0], 5.6, 1.0, 700.0, Tape::OneExchange, now);
                (p.high, p.low) = (Some(9.0), Some(1.0));
                Ok(vec![p])
            }
        }
        struct Quiet;
        impl Feed for Quiet {
            fn name(&self) -> &'static str {
                "quiet"
            }
        }
        let s = on();
        let f = Turning::new(vec![("ABCD".into(), 5.0)], Tape::Whole);
        let mut src = f.sources();
        let mut st = State::default();
        let evening = at(19, 59, 0);
        eng::tick(&src, &mut st, &given(&s, evening));
        let candles = f.bar_volumes("ABCD", evening);
        file(&mut st, "ABCD", evening, EnrichmentPayload::Bars(candles));
        let was = row(&st, "ABCD", &s, evening);
        assert_eq!(was["relvol_basis"], "by_time");
        src.prints = Arc::new(Quiet);
        src.overnight = Some(Arc::new(Night));
        for hours in [1, 6] {
            let now = evening + Duration::hours(hours);
            eng::tick(&src, &mut st, &given(&s, now));
            let r = row(&st, "ABCD", &s, now);
            assert_eq!(r["price"], 5.6);
            for k in ["relvol", "relvol_basis", "volume", "high", "prev_close"] {
                assert_eq!(r[k], was[k], "{k} {hours} hours on");
            }
            assert!(r["relvol_read"]["why"].is_null(), "{r}");
            assert_eq!(st.syms["ABCD"].print.as_ref().unwrap().low, Some(5.0));
        }
        struct Early;
        impl Feed for Early {
            fn name(&self) -> &'static str {
                "early"
            }
            fn prints(&self, s: &[String], now: DateTime<Utc>) -> Result<Vec<Print>, String> {
                Ok(vec![print(&s[0], 5.6, 1.0, 40_000.0, Tape::Whole, now)])
            }
        }
        src.prints = Arc::new(Early);
        src.overnight = None;
        let now = evening + Duration::minutes(451);
        eng::tick(&src, &mut st, &given(&s, now));
        let r = row(&st, "ABCD", &s, now);
        assert_eq!(
            (&r["relvol"], &r["volume"]),
            (&was["relvol"], &was["volume"])
        );

        let mut none = bars(1.0, Tape::Whole, now);
        none.bars.clear();
        none.candles.clear();
        file(&mut st, "ABCD", now, EnrichmentPayload::Bars(Ok(none)));
        assert_eq!(row(&st, "ABCD", &s, now)["relvol"], was["relvol"]);
    }

    #[test]
    fn a_held_volume_is_set_against_the_normal_of_its_own_time() {
        let s = on();
        let f = Turning::new(vec![("ABCD".into(), 5.0)], Tape::Whole);
        let src = f.sources();
        let mut st = State::default();
        let early = at(10, 0, 0);
        eng::tick(&src, &mut st, &given(&s, early));
        let start = at(11, 0, 0);
        eng::tick(&src, &mut st, &given(&s, start));
        let today = calendar::scanner_day(start);
        let mut b = bars(1_000_000.0, Tape::Whole, start);
        for i in 1..=5 {
            b.bars.push((
                calendar::ny_time(today - Duration::days(i), 11, 0),
                90_000_000.0,
            ));
        }
        file(&mut st, "ABCD", start, EnrichmentPayload::Bars(Ok(b)));
        assert_eq!(row(&st, "ABCD", &s, start)["relvol"], 10.35);
        f.turn(Tape::OneExchange);
        let later = at(11, 10, 0);
        eng::tick(&src, &mut st, &given(&s, later));
        assert_eq!(row(&st, "ABCD", &s, later)["relvol"], 10.35, "set at 11:00");
        let old = at(11, 20, 0);
        eng::tick(&src, &mut st, &given(&s, old));
        let r = row(&st, "ABCD", &s, old);
        assert_eq!(r["relvol"], Value::Null, "{r}");
        assert_eq!(
            r["relvol_read"]["why"],
            "whole-market volume last read at 11:00"
        );
        assert_eq!(r["volume"], 10_350_000.0);
    }

    fn one_name(
        p: Print,
        d: Option<DayVolumes>,
        b: Option<BarVolumes>,
        now: DateTime<Utc>,
    ) -> Value {
        let mut st = State::default();
        let sym = p.symbol.clone();
        st.syms.insert(
            sym.clone(),
            Sym {
                print: Some(p),
                day: d,
                bars: b,
                ..Sym::default()
            },
        );
        row(&st, &sym, &on(), now)
    }

    #[test]
    fn a_tiny_normal_never_turns_a_real_mover_into_unknown() {
        let now = at(10, 0, 0);
        let whole = Tape::Whole;
        // Usually 1,956 shares by this minute and 1.2 million a day; now 3 million.
        let r = one_name(
            print("CGTL", 6.0, 4.0, 3.0e6, whole, now),
            Some(day(60, 1.2e6, whole, now)),
            Some(bars(1_956.0, whole, now)),
            now,
        );
        assert_eq!(pillar(&r), "pass", "{r}");
        assert_eq!(
            r["relvol"], 300.0,
            "at least: against 10,000 shares, which it never had"
        );
        assert_eq!(r["relvol_basis"], "at_least");
        // 40,000 shares may be four times or a hundred times: not known, and it says why.
        let r = one_name(
            print("CGTL", 6.0, 4.0, 40_000.0, whole, now),
            Some(day(60, 1.2e6, whole, now)),
            Some(bars(1_956.0, whole, now)),
            now,
        );
        assert_eq!(pillar(&r), "unknown", "{r}");
        assert_eq!(r["relvol_read"]["why"], "normal volume too small");
    }

    #[test]
    fn a_saved_row_and_alert_keep_what_the_number_was_made_of() {
        let now = at(10, 0, 0);
        let whole = Tape::Whole;
        let r = one_name(
            print("ABCD", 6.0, 4.0, 400_000.0, whole, now),
            Some(day(60, 1e6, whole, now)),
            Some(bars(50_000.0, whole, now)),
            now,
        );
        let table = serde_json::json!({"preset": "5 PILLARS", "thresholds": {}, "rows": [r]});
        let hit = &crate::scanner::alerts::hits_of(&table, &mut State::default(), now, &|_| None)
            [0]
        .snapshot;
        let alert = crate::scanner::view::snapshot_of(&r, &table["preset"]);
        for saved in [hit, &alert] {
            let read = &saved["relvol_read"];
            assert_eq!(saved["relvol"], 8.0);
            assert_eq!(read["basis"], "by_time");
            assert_eq!(read["volume"], 400_000.0);
            assert_eq!(read["normal"], 50_000.0);
            assert_eq!(read["tape"], "whole");
            assert_eq!(read["source"], "Webull");
            assert!(read["why"].is_null());
        }
    }

    #[test]
    fn a_blank_says_why_in_plain_words() {
        let now = at(10, 0, 0);
        let whole = Tape::Whole;
        let p = || print("ABCD", 6.0, 4.0, 400_000.0, whole, now);
        let why = |r: Value| {
            r["relvol_read"]["why"]
                .as_str()
                .unwrap_or("none")
                .to_string()
        };
        assert_eq!(why(one_name(p(), None, None, now)), "no candles yet");
        let young = one_name(p(), Some(day(12, 9e6, whole, now)), None, now);
        assert_eq!(why(young), "under 30 days old");
        let full = one_name(
            p(),
            Some(day(60, 1e6, whole, now)),
            Some(bars(50_000.0, whole, now)),
            now,
        );
        assert_eq!(full["relvol"], 8.0);
        assert_eq!(full["relvol_read"]["why"], Value::Null);
        assert_eq!(full["relvol_read"]["volume"], 400_000.0);
        assert_eq!(full["relvol_read"]["normal"], 50_000.0);
        assert_eq!(full["relvol_read"]["basis"], "by_time");
        assert_eq!(full["relvol_read"]["tape"], "whole");
        assert_eq!(full["relvol_read"]["source"], "Webull");
    }

    #[test]
    fn a_real_mover_outside_the_short_list_gets_its_history_too() {
        let s = on();
        let now = at(10, 0, 0);
        let today = calendar::scanner_day(now);
        let read = |mut x: Sym| {
            x.history_tried = (Some(today), Some(today));
            x.float_tried = Some(today);
            x.minute_tried = Some(now - Duration::seconds(5));
            x
        };
        let mut st = State {
            day: Some(today),
            ..State::default()
        };
        for i in 0..40 {
            let k = format!("Q{i:02}");
            let quiet = print(
                &k,
                5.0 + f64::from(i) / 1000.0,
                5.0,
                4.0e6,
                Tape::Whole,
                now,
            );
            let x = Sym {
                print: Some(quiet),
                ..Sym::default()
            };
            st.syms.insert(k, read(x));
        }
        let mut wide = print("EUDA", 6.0, 4.0, 1.3e6, Tape::Whole, now);
        wide.bid = Some(5.0);
        let thin = print("CSBR", 5.2, 4.0, 9_000.0, Tape::Whole, now);
        for p in [wide, thin] {
            let x = Sym {
                print: Some(p.clone()),
                float_tried: Some(today),
                ..Sym::default()
            };
            st.syms.insert(p.symbol, x);
        }
        let mut dear = print("DEAR", 60.0, 40.0, 9_000.0, Tape::Whole, now);
        dear.bid = Some(50.0);
        st.syms.insert(
            "DEAR".into(),
            Sym {
                print: Some(dear),
                float_tried: Some(today),
                ..Sym::default()
            },
        );
        let g = given(&s, now);
        let mut asked = vec![];
        for _ in 0..5 {
            let b = eng::pick_enrichment_batch(&st, &g, false, &BTreeSet::new());
            assert_eq!(b.backlog, 0, "the pace of the loop stays as it is");
            let Some((sym, what)) = b.keys().first().cloned() else {
                break;
            };
            let payload = if what == "day" {
                EnrichmentPayload::Day(Ok(day(60, 1e5, Tape::Whole, now)))
            } else {
                EnrichmentPayload::Bars(Ok(bars(20_000.0, Tape::Whole, now)))
            };
            asked.push((sym.clone(), what));
            file(&mut st, &sym, now, payload);
        }
        let want = |s: &str, w| (s.to_string(), w);
        assert_eq!(
            asked,
            [
                want("EUDA", "day"),
                want("EUDA", "bars"),
                want("CSBR", "day"),
                want("CSBR", "bars"),
            ],
            "biggest move first; one outside the price range waits for nothing"
        );
        assert_eq!(row(&st, "EUDA", &s, now)["relvol"], 65.0);
        // A minute candle that waited too long goes before a name off the list.
        for x in st.syms.values_mut() {
            x.minute_tried = Some(now - Duration::seconds(120));
        }
        st.syms.get_mut("CSBR").unwrap().history_tried = (None, None);
        let b = eng::pick_enrichment_batch(&st, &g, false, &BTreeSet::new());
        assert_eq!(b.keys().first().map(|k| k.1), Some("minute"));
    }

    /// Requests a minute, history and prints, over simulated minutes at the loops' own paces.
    fn rates(tape: Tape, minutes: i64) -> Vec<(usize, usize)> {
        let names = (0..70)
            .map(|i| (format!("N{i:02}"), 8.0 - f64::from(i) * 0.02))
            .collect();
        let f = Turning::new(names, tape);
        let src = f.sources();
        let s = on();
        let mut st = State::default();
        let start = at(10, 0, 0);
        let (mut half_seconds, mut next) = (0, 4);
        while half_seconds < minutes * 120 {
            let now = start + Duration::milliseconds(half_seconds * 500);
            if half_seconds % 10 == 0 {
                eng::tick(&src, &mut st, &given(&s, now));
            }
            if half_seconds >= next {
                let g = given(&s, now);
                let b = eng::pick_enrichment_batch(&st, &g, false, &BTreeSet::new());
                let today = calendar::scanner_day(now);
                let patches = eng::run_enrichment_batch(&src, &b, today, now);
                eng::apply_enrichment_patches(&mut st, patches, today);
                next = half_seconds + if b.backlog > 0 { 1 } else { 4 };
            }
            half_seconds += 1;
        }
        let asked = f.asked.lock().unwrap();
        (0..minutes)
            .map(|m| {
                let (a, b) = (
                    start + Duration::minutes(m),
                    start + Duration::minutes(m + 1),
                );
                let within: Vec<_> = asked.iter().filter(|x| x.0 >= a && x.0 < b).collect();
                let prints = within.iter().filter(|x| x.1 == "prints").count();
                (within.len() - prints, prints)
            })
            .collect()
    }

    #[test]
    fn the_scanner_asks_no_faster_than_its_loop() {
        let whole = rates(Tape::Whole, 30);
        let one = rates(Tape::OneExchange, 45);
        println!("RATE whole {whole:?}\nRATE one exchange {one:?}");
        for (i, (history, prints)) in whole.iter().chain(&one).enumerate() {
            assert!(*history <= 75 && *prints <= 6, "{i}: {history} {prints}");
        }
        for v in [&whole, &one] {
            let after_start: usize = v[1..].iter().map(|x| x.0).sum();
            assert!(after_start <= 31 * (v.len() - 1), "{v:?}");
        }
    }
}
