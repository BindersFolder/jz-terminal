//! Prints each time a setup goes off in stored 1-minute candles, with its strength from the
//! candles alone, and counts them.

use std::collections::BTreeMap;

use anyhow::{Context, Result, anyhow, bail};
use chrono::{Datelike, NaiveDate, NaiveDateTime, Timelike};
use strategies::candles::Candle;
use strategies::setups::{Chart, Minute, Settings, Strength, Style, replay, weigh};
use strategies::typed::{Day, clock_words, dec, minutes, price_words};

const USAGE: &str = "setups day.csv ... [close=4.10] [news=9:12] [dip=16] [name=value ...]
Each line of a file: time,open,high,low,close,volume with New York's time, 2026-12-22 09:30.
close  the close of the day before a file's first day; a day right after another takes it from there
news   there was news at this time, on every day: without it Breaking news never goes off
dip    Fits my style, with a dip of at most this many percent
name   any setting, as rise_pct=4
A halt is only seen as minutes without a candle. The two readings 3 s apart are not checked.";

/// The files' times are taken as they are: New York's midnight is the day's own.
fn read(line: &str) -> Option<(NaiveDate, i64, Candle)> {
    let f: Vec<&str> = line.split(',').map(str::trim).collect();
    let [time, open, high, low, close, volume] = f[..] else {
        return None;
    };
    let time = time.replace('T', " ");
    let at = ["%Y-%m-%d %H:%M:%S", "%Y-%m-%d %H:%M"]
        .iter()
        .find_map(|form| NaiveDateTime::parse_from_str(&time, form).ok())?;
    let n = |t: &str| t.parse::<f64>().ok();
    let c = Candle {
        open: n(open)?,
        high: n(high)?,
        low: n(low)?,
        close: n(close)?,
        volume: n(volume)?,
    };
    Some((at.date(), at.and_utc().timestamp_millis(), c))
}

/// No weekday between them.
fn follows(a: NaiveDate, b: NaiveDate) -> bool {
    let mut between = a.iter_days().skip(1).take_while(|d| *d < b);
    !between.any(|d| d.weekday().number_from_monday() < 6)
}

fn main() -> Result<()> {
    let mut set = Settings::default();
    let (mut files, mut news, mut first_close, mut style) = (vec![], None, None, None);
    for arg in std::env::args().skip(1) {
        match arg.split_once('=') {
            None => files.push(arg),
            Some(("news", t)) => news = Some(minutes(t).context("news is a time, as 9:12")?),
            Some(("close", p)) => first_close = Some(dec(p).context("close is a price")?),
            Some(("dip", p)) => {
                let dip = dec(p).context("dip is a percent")?;
                style = Some(Style { dip, stop: None });
            }
            Some((name, v)) => set.set(name, v).map_err(|e| anyhow!(e))?,
        }
    }
    if files.is_empty() {
        bail!(USAGE);
    }
    let mut counts: BTreeMap<&str, BTreeMap<Strength, usize>> = BTreeMap::new();
    let (mut days, mut unread) = (0, 0);
    for file in &files {
        let text = std::fs::read_to_string(file).with_context(|| file.clone())?;
        let mut by_day: BTreeMap<NaiveDate, Vec<(i64, Candle)>> = BTreeMap::new();
        for (i, line) in text
            .lines()
            .enumerate()
            .filter(|(_, l)| !l.trim().is_empty())
        {
            match read(line) {
                Some((date, at, c)) => by_day.entry(date).or_default().push((at, c)),
                // The first line may be a heading.
                None => unread += usize::from(i > 0),
            }
        }
        let (mut close_before, mut day_before) = (first_close, None);
        for (date, candles) in &by_day {
            days += 1;
            if day_before.is_some_and(|d| !follows(d, *date)) {
                close_before = None;
            }
            day_before = Some(*date);
            let day = Day {
                midnight_ms: date
                    .and_time(chrono::NaiveTime::MIN)
                    .and_utc()
                    .timestamp_millis(),
                close: 16 * 60,
                end: 20 * 60,
            };
            let c: Vec<Minute> = (candles.iter())
                .filter_map(|(at, c)| Minute::new(*at, *c))
                .collect();
            let chart = Chart {
                day,
                at: day.ms(day.end),
                candles: &c,
                halts: &[],
                news: news.map(|min| day.ms(min)),
                usual: None,
                style,
            };
            for (off, mut facts) in replay(&chart, &set) {
                facts.close_before = close_before;
                let kind = off.mark.kind;
                let w = weigh(kind, &off.order, &day, &facts, 0, &set);
                let strength = w.strength.unwrap_or(Strength::Held);
                *(counts.entry(kind.name()).or_default().entry(strength)).or_default() += 1;
                let time = chrono::DateTime::from_timestamp_millis(off.at).unwrap_or_default();
                let words = |r: &[strategies::setups::Reason]| {
                    r.iter()
                        .map(|r| r.words.as_str())
                        .collect::<Vec<_>>()
                        .join(". ")
                };
                println!(
                    "{date} {} | {} | {} | limit {} stop {} target {} | {} points, {} | for: {} | against: {}",
                    clock_words(time.hour() * 60 + time.minute()),
                    kind.name(),
                    off.words,
                    price_words(off.order.limit),
                    price_words(off.order.stop),
                    price_words(off.order.target),
                    w.points,
                    strength.name(),
                    words(&w.pros),
                    words(&w.cons),
                );
            }
            let last = candles.iter().filter(|(at, _)| *at < day.ms(day.close));
            let last = last.max_by_key(|(at, _)| *at);
            close_before = last.and_then(|(_, c)| dec(&format!("{:.4}", c.close)));
        }
    }
    println!("\n{days} days. Lines that could not be read: {unread}");
    println!("Without the tape, Level 2, the market, the news and the spread: Good at the most");
    for (name, by) in counts {
        let all: usize = by.values().sum();
        let by = by.iter().rev().map(|(s, n)| format!("{} {n}", s.name()));
        println!("{name}: {all} ({})", by.collect::<Vec<_>>().join(", "));
    }
    Ok(())
}
