use std::future::Future;
use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use broker::{BarTime, BrokerResult, PROBE, Pair, TimedBar};
use chrono::{DateTime, NaiveTime, Utc};
use engine::calendar;

/// Between one answer and the next question. IBKR's pacing: 60 history
/// requests in ten minutes, and none the same within 15 seconds.
pub const PAUSE: Duration = Duration::from_secs(4);

pub fn refused_at(now: DateTime<Utc>) -> Option<String> {
    if calendar::gateway_quiet(now) {
        return Some("it is the Gateway's quiet window (8:20 to 9:35 am New York)".into());
    }
    let (_, t) = calendar::ny(now);
    let from = NaiveTime::from_hms_opt(15, 50, 0).expect("time");
    let to = NaiveTime::from_hms_opt(16, 30, 0).expect("time");
    (t >= from && t < to).then(|| "it is 3:50 to 4:30 pm New York".into())
}

pub struct Row {
    pub pair: Pair,
    pub secs: f64,
    pub answer: Result<(usize, Option<BarTime>, Option<BarTime>), String>,
}

fn shown(t: Option<BarTime>) -> String {
    match t {
        None => "-".into(),
        Some(BarTime::Day(d)) => d.to_string(),
        Some(BarTime::At(s)) => match DateTime::from_timestamp(s, 0) {
            Some(dt) => {
                let (d, t) = calendar::ny(dt);
                format!(
                    "{} ({} {} NY)",
                    dt.format("%Y-%m-%dT%H:%M:%SZ"),
                    d,
                    t.format("%H:%M")
                )
            }
            None => s.to_string(),
        },
    }
}

pub fn line(n: usize, r: &Row) -> String {
    let head = format!(
        "{n:>2}. {:<3} {:<8} span {:<6} {:>5.1}s",
        r.pair.range,
        r.pair.size.sent(),
        r.pair.span.sent(),
        r.secs
    );
    match &r.answer {
        Ok((count, first, last)) => format!(
            "{head}  {count} bars, first {}, last {}",
            shown(*first),
            shown(*last)
        ),
        Err(e) => format!("{head}  REFUSED: {e}"),
    }
}

pub async fn run<A, F, S, SF>(
    ask: A,
    now: &dyn Fn() -> DateTime<Utc>,
    pause: S,
    say: &mut dyn FnMut(String),
) -> Vec<Row>
where
    A: Fn(Pair) -> F,
    F: Future<Output = BrokerResult<Vec<TimedBar>>>,
    S: Fn(Duration) -> SF,
    SF: Future<Output = ()>,
{
    let mut rows = vec![];
    for (i, p) in PROBE.iter().enumerate() {
        if i > 0 {
            pause(PAUSE).await;
        }
        if let Some(why) = refused_at(now()) {
            say(format!(
                "stopped before request {} of {}: {why}",
                i + 1,
                PROBE.len()
            ));
            break;
        }
        let t = Instant::now();
        let got = ask(*p).await;
        let row = Row {
            pair: *p,
            secs: t.elapsed().as_secs_f64(),
            answer: got
                .map(|b| (b.len(), b.first().map(|x| x.at), b.last().map(|x| x.at)))
                .map_err(|e| e.to_string()),
        };
        say(line(i + 1, &row));
        rows.push(row);
    }
    rows
}

pub fn table(rows: &[Row]) -> String {
    let mut out =
        String::from("| # | range | size | span sent | bars | first | last | secs | refused |\n");
    out.push_str("|---|---|---|---|---|---|---|---|---|\n");
    for (i, r) in rows.iter().enumerate() {
        let (bars, first, last, err) = match &r.answer {
            Ok((n, f, l)) => (n.to_string(), shown(*f), shown(*l), String::new()),
            Err(e) => ("-".into(), "-".into(), "-".into(), e.replace('|', "/")),
        };
        out.push_str(&format!(
            "| {} | {} | {} | {} | {bars} | {first} | {last} | {:.1} | {err} |\n",
            i + 1,
            r.pair.range,
            r.pair.size.sent(),
            r.pair.span.sent(),
            r.secs
        ));
    }
    out
}

fn symbol_ok(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 12
        && s.chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '.')
}

pub async fn main(root: &Path, symbol: &str) -> Result<()> {
    let symbol = symbol.trim().to_ascii_uppercase();
    if !symbol_ok(&symbol) {
        bail!("not a symbol: {symbol}");
    }
    if let Some(why) = refused_at(Utc::now()) {
        bail!("bars-probe asks nothing now: {why}");
    }
    let env = station_core::Env::load(root)?;
    let (link, id) = engine::paper_read_link(&env);
    let account = match tokio::time::timeout(Duration::from_secs(60), link.account()).await {
        Ok(Ok(a)) => a,
        Ok(Err(e)) => bail!("the paper Gateway did not answer as paper: {e}"),
        Err(_) => bail!("no answer from the paper Gateway in 60 s"),
    };
    if !station_core::live::is_paper_id(&account) {
        bail!("the account is not a paper account; nothing was asked");
    }
    println!(
        "bars-probe {symbol}: paper Gateway (port {}), account {}, client id {id}; {} requests, {} s apart; read-only",
        broker::port_of(station_core::Mode::Paper),
        station_core::live::mask(&account),
        PROBE.len(),
        PAUSE.as_secs()
    );
    let rows = run(
        |p: Pair| {
            let (link, symbol) = (link.clone(), symbol.clone());
            async move { link.history_bars(&symbol, p.size, p.span).await }
        },
        &Utc::now,
        tokio::time::sleep,
        &mut |l| println!("{l}"),
    )
    .await;
    println!();
    print!("{}", table(&rows));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;
    use std::sync::{Arc, Mutex};

    fn at(h: u32, m: u32) -> DateTime<Utc> {
        calendar::ny_time(NaiveDate::from_ymd_opt(2026, 11, 30).unwrap(), h, m)
    }

    async fn stand_in(p: Pair) -> BrokerResult<Vec<TimedBar>> {
        if let Some(e) = broker::history_refusal(p.size, p.span) {
            return Err(e);
        }
        let at = if p.size.intraday() {
            BarTime::At(1_796_049_000)
        } else {
            BarTime::Day(NaiveDate::from_ymd_opt(2026, 11, 27).unwrap())
        };
        Ok(vec![TimedBar {
            at,
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: 1.0,
            volume: 1.0,
        }])
    }

    #[test]
    fn it_refuses_in_the_quiet_window_and_around_the_close() {
        assert!(refused_at(at(8, 19)).is_none());
        assert!(refused_at(at(8, 20)).is_some());
        assert!(refused_at(at(9, 34)).is_some());
        assert!(refused_at(at(9, 35)).is_none());
        assert!(refused_at(at(15, 49)).is_none());
        assert!(refused_at(at(15, 50)).is_some());
        assert!(refused_at(at(16, 29)).is_some());
        assert!(refused_at(at(16, 30)).is_none());
    }

    #[tokio::test]
    async fn it_asks_every_pair_once_in_order_with_a_pause_between() {
        let asked = Arc::new(Mutex::new(vec![]));
        let pauses = Arc::new(Mutex::new(vec![]));
        let mut said = vec![];
        let rows = run(
            |p: Pair| {
                asked.lock().unwrap().push(p);
                stand_in(p)
            },
            &|| at(10, 0),
            |d| {
                pauses.lock().unwrap().push(d);
                async {}
            },
            &mut |l| said.push(l),
        )
        .await;
        assert_eq!(rows.len(), 29);
        assert_eq!(*asked.lock().unwrap(), PROBE.to_vec());
        assert_eq!(pauses.lock().unwrap().len(), 28);
        assert!(pauses.lock().unwrap().iter().all(|d| *d >= PAUSE));
        assert_eq!(said.len(), 29);
        assert!(
            said[0].contains("1 min") && said[0].contains("span 1 D"),
            "{}",
            said[0]
        );
        assert!(
            said[0].contains("2026-11-30T14:30:00Z (2026-11-30 09:30 NY)"),
            "{}",
            said[0]
        );
        let t = table(&rows);
        assert_eq!(t.lines().count(), 31);
        assert!(t.contains("| 20 | 1Y | 1 day | 365 D | 1 |"), "{t}");
        assert!(t.contains("| 21 | 1Y | 1 day | 1 Y | 1 |"), "{t}");
    }

    #[tokio::test]
    async fn it_stops_when_the_time_runs_into_a_refused_window() {
        let n = Arc::new(Mutex::new(0usize));
        let mut said = vec![];
        let rows = run(
            |p: Pair| {
                *n.lock().unwrap() += 1;
                stand_in(p)
            },
            &|| {
                if *n.lock().unwrap() < 3 {
                    at(15, 49)
                } else {
                    at(15, 50)
                }
            },
            |_| async {},
            &mut |l| said.push(l),
        )
        .await;
        assert_eq!(rows.len(), 3);
        assert!(
            said.last()
                .unwrap()
                .starts_with("stopped before request 4 of 29")
        );
    }

    #[test]
    fn a_refusal_is_one_line_with_ibkrs_own_words() {
        let r = Row {
            pair: PROBE[0],
            secs: 0.4,
            answer: Err(broker::days_refusal(1825).unwrap().to_string()),
        };
        let l = line(1, &r);
        assert!(l.contains("REFUSED: broker: daily bars: [321]"), "{l}");
    }
}
