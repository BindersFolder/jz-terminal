use std::time::Duration;

use ibapi::market_data::historical::{BarTimestamp, Duration as IbSpan};
use ibapi::prelude::{Client, HistoricalBarSize, HistoricalWhatToShow, TradingHours};
use tokio::time::timeout;

use crate::{BarSpan, BrokerError, BrokerResult, berr, stock};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BarSize {
    M1,
    M2,
    M3,
    M5,
    M10,
    M15,
    M30,
    H1,
    H2,
    H3,
    H4,
    D1,
}

impl BarSize {
    pub const ALL: [BarSize; 12] = [
        BarSize::M1,
        BarSize::M2,
        BarSize::M3,
        BarSize::M5,
        BarSize::M10,
        BarSize::M15,
        BarSize::M30,
        BarSize::H1,
        BarSize::H2,
        BarSize::H3,
        BarSize::H4,
        BarSize::D1,
    ];

    pub fn name(self) -> &'static str {
        match self {
            BarSize::M1 => "1m",
            BarSize::M2 => "2m",
            BarSize::M3 => "3m",
            BarSize::M5 => "5m",
            BarSize::M10 => "10m",
            BarSize::M15 => "15m",
            BarSize::M30 => "30m",
            BarSize::H1 => "1h",
            BarSize::H2 => "2h",
            BarSize::H3 => "3h",
            BarSize::H4 => "4h",
            BarSize::D1 => "1d",
        }
    }

    pub fn parse(s: &str) -> Option<BarSize> {
        BarSize::ALL.into_iter().find(|b| b.name() == s)
    }

    pub fn intraday(self) -> bool {
        self != BarSize::D1
    }

    fn ibkr(self) -> HistoricalBarSize {
        match self {
            BarSize::M1 => HistoricalBarSize::Min,
            BarSize::M2 => HistoricalBarSize::Min2,
            BarSize::M3 => HistoricalBarSize::Min3,
            BarSize::M5 => HistoricalBarSize::Min5,
            BarSize::M10 => HistoricalBarSize::Min10,
            BarSize::M15 => HistoricalBarSize::Min15,
            BarSize::M30 => HistoricalBarSize::Min30,
            BarSize::H1 => HistoricalBarSize::Hour,
            BarSize::H2 => HistoricalBarSize::Hour2,
            BarSize::H3 => HistoricalBarSize::Hour3,
            BarSize::H4 => HistoricalBarSize::Hour4,
            BarSize::D1 => HistoricalBarSize::Day,
        }
    }

    pub fn sent(self) -> String {
        self.ibkr().to_string()
    }

    fn what(self) -> String {
        match self {
            BarSize::D1 => "daily bars".into(),
            s => format!("{} bars", s.sent()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SpanUnit {
    Seconds,
    Days,
    Weeks,
    Months,
    Years,
}

/// How far back a read goes, in the unit IBKR wants for its length. More
/// than 365 days cannot be made: IBKR refuses it (error 321).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Span {
    count: u32,
    unit: SpanUnit,
}

impl Span {
    pub const fn of(count: u32, unit: SpanUnit) -> Span {
        assert!(count > 0);
        assert!(!matches!(unit, SpanUnit::Days) || count <= 365);
        Span { count, unit }
    }

    pub fn parse(s: &str) -> Result<Span, String> {
        let (n, u) = s
            .trim()
            .split_once(' ')
            .ok_or_else(|| format!("not a span: {s}"))?;
        let count: u32 = n.parse().map_err(|_| format!("not a span: {s}"))?;
        let unit = match u {
            "S" => SpanUnit::Seconds,
            "D" => SpanUnit::Days,
            "W" => SpanUnit::Weeks,
            "M" => SpanUnit::Months,
            "Y" => SpanUnit::Years,
            _ => return Err(format!("not a span: {s}")),
        };
        if count == 0 || count > 100_000 {
            return Err(format!("not a span: {s}"));
        }
        if unit == SpanUnit::Days && count > 365 {
            return Err(format!(
                "{count} D: IBKR takes more than 365 days only in years"
            ));
        }
        Ok(Span { count, unit })
    }

    pub fn sent(self) -> String {
        let u = match self.unit {
            SpanUnit::Seconds => 'S',
            SpanUnit::Days => 'D',
            SpanUnit::Weeks => 'W',
            SpanUnit::Months => 'M',
            SpanUnit::Years => 'Y',
        };
        format!("{} {u}", self.count)
    }

    pub fn unit(self) -> SpanUnit {
        self.unit
    }

    pub fn count(self) -> u32 {
        self.count
    }

    pub fn as_bar_span(self) -> Option<BarSpan> {
        match self.unit {
            SpanUnit::Days => Some(BarSpan::Days(self.count)),
            SpanUnit::Years => Some(BarSpan::Years(self.count)),
            _ => None,
        }
    }

    fn ibkr(self) -> IbSpan {
        let n = self.count as i32;
        match self.unit {
            SpanUnit::Seconds => IbSpan::seconds(n),
            SpanUnit::Days => IbSpan::days(n),
            SpanUnit::Weeks => IbSpan::weeks(n),
            SpanUnit::Months => IbSpan::months(n),
            SpanUnit::Years => IbSpan::years(n),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BarTime {
    Day(chrono::NaiveDate),
    At(i64),
}

#[derive(Debug, Clone, PartialEq)]
pub struct TimedBar {
    pub at: BarTime,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pair {
    pub range: &'static str,
    pub size: BarSize,
    pub span: Span,
}

const fn p(range: &'static str, size: BarSize, count: u32, unit: SpanUnit) -> Pair {
    Pair {
        range,
        size,
        span: Span::of(count, unit),
    }
}

pub const PROBE: &[Pair] = &[
    p("1D", BarSize::M1, 1, SpanUnit::Days),
    p("1D", BarSize::M5, 1, SpanUnit::Days),
    p("1D", BarSize::M15, 1, SpanUnit::Days),
    p("1D", BarSize::M30, 1, SpanUnit::Days),
    p("5D", BarSize::M1, 5, SpanUnit::Days),
    p("5D", BarSize::M5, 5, SpanUnit::Days),
    p("5D", BarSize::M15, 5, SpanUnit::Days),
    p("5D", BarSize::M30, 5, SpanUnit::Days),
    p("5D", BarSize::H1, 5, SpanUnit::Days),
    p("1M", BarSize::M15, 1, SpanUnit::Months),
    p("1M", BarSize::M30, 1, SpanUnit::Months),
    p("1M", BarSize::H1, 1, SpanUnit::Months),
    p("1M", BarSize::H4, 1, SpanUnit::Months),
    p("1M", BarSize::D1, 1, SpanUnit::Months),
    p("3M", BarSize::H1, 3, SpanUnit::Months),
    p("3M", BarSize::H4, 3, SpanUnit::Months),
    p("3M", BarSize::D1, 3, SpanUnit::Months),
    p("6M", BarSize::H4, 6, SpanUnit::Months),
    p("6M", BarSize::D1, 6, SpanUnit::Months),
    p("1Y", BarSize::D1, 365, SpanUnit::Days),
    p("1Y", BarSize::D1, 1, SpanUnit::Years),
    p("2Y", BarSize::D1, 2, SpanUnit::Years),
    p("5Y", BarSize::D1, 5, SpanUnit::Years),
    p("10Y", BarSize::D1, 10, SpanUnit::Years),
    p("1D", BarSize::M2, 1, SpanUnit::Days),
    p("1D", BarSize::M3, 1, SpanUnit::Days),
    p("5D", BarSize::M10, 5, SpanUnit::Days),
    p("1M", BarSize::H2, 1, SpanUnit::Months),
    p("1M", BarSize::H3, 1, SpanUnit::Months),
];

pub const OVER_365_DAYS: &str = "[321] Error validating request.-'D' : cause - Historical data requests for durations longer than 365 days must be made in years.";

pub fn days_refusal(days: u32) -> Option<BrokerError> {
    (days > 365).then(|| BrokerError::Broker(format!("daily bars: {OVER_365_DAYS}")))
}

pub fn span_refusal(span: BarSpan) -> Option<BrokerError> {
    match span {
        BarSpan::Days(d) => days_refusal(d),
        BarSpan::Years(_) => None,
    }
}

pub fn history_refusal(_size: BarSize, _span: Span) -> Option<BrokerError> {
    None
}

pub(crate) async fn history_bars(
    c: &Client,
    symbol: &str,
    size: BarSize,
    span: Span,
    t: Duration,
) -> BrokerResult<Vec<TimedBar>> {
    let what = size.what();
    let contract = stock(symbol);
    let fetch = c
        .historical_data(&contract, size.ibkr())
        .what_to_show(HistoricalWhatToShow::Trades)
        .trading_hours(TradingHours::Regular)
        .duration(span.ibkr())
        .fetch();
    let data = timeout(t, fetch)
        .await
        .map_err(|_| BrokerError::Timeout(what.clone()))?
        .map_err(|e| berr(&what, e))?;
    data.bars
        .iter()
        .map(|b| {
            Ok(TimedBar {
                at: bar_time(b.date)?,
                open: b.open,
                high: b.high,
                low: b.low,
                close: b.close,
                volume: b.volume,
            })
        })
        .collect()
}

fn bar_time(d: BarTimestamp) -> BrokerResult<BarTime> {
    Ok(match d {
        BarTimestamp::Date(d) => BarTime::Day(
            chrono::NaiveDate::from_ymd_opt(d.year(), d.month() as u32, d.day() as u32)
                .ok_or_else(|| BrokerError::Broker("bad bar date".into()))?,
        ),
        BarTimestamp::DateTime(t) => BarTime::At(t.unix_timestamp()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans_are_sent_in_the_unit_ibkr_wants() {
        assert_eq!(Span::of(5, SpanUnit::Days).sent(), "5 D");
        assert_eq!(Span::of(1, SpanUnit::Years).sent(), "1 Y");
        assert_eq!(Span::of(3, SpanUnit::Months).ibkr().to_string(), "3 M");
        assert_eq!(Span::parse("365 D").unwrap().sent(), "365 D");
        assert_eq!(Span::parse("10 Y").unwrap().sent(), "10 Y");
        assert!(Span::parse("366 D").is_err());
        assert!(Span::parse("1825 D").is_err());
        assert!(Span::parse("0 D").is_err());
        assert!(Span::parse("5D").is_err());
        assert!(Span::parse("5 X").is_err());
        for p in PROBE {
            assert_eq!(Span::parse(&p.span.sent()), Ok(p.span));
            assert!(p.span.unit() != SpanUnit::Days || p.span.count() <= 365);
        }
    }

    #[test]
    fn sizes_by_name_and_in_ibkrs_words() {
        for s in BarSize::ALL {
            assert_eq!(BarSize::parse(s.name()), Some(s));
        }
        assert_eq!(BarSize::M1.sent(), "1 min");
        assert_eq!(BarSize::M5.sent(), "5 mins");
        assert_eq!(BarSize::H4.sent(), "4 hours");
        assert_eq!(BarSize::D1.sent(), "1 day");
        assert_eq!(BarSize::D1.what(), "daily bars");
        assert_eq!(BarSize::M15.what(), "15 mins bars");
        assert!(BarSize::parse("45m").is_none());
    }

    #[test]
    fn the_probe_asks_each_pair_once() {
        assert_eq!(PROBE.len(), 29);
        for (i, a) in PROBE.iter().enumerate() {
            assert!(
                !PROBE[i + 1..]
                    .iter()
                    .any(|b| b.size == a.size && b.span == a.span)
            );
        }
    }

    #[test]
    fn a_stand_in_refuses_what_ibkr_refused() {
        let e = days_refusal(1825).unwrap().to_string();
        assert!(
            e.contains("[321]") && e.contains("must be made in years"),
            "{e}"
        );
        assert!(days_refusal(365).is_none());
        assert!(span_refusal(BarSpan::Days(366)).is_some());
        assert!(span_refusal(BarSpan::Years(5)).is_none());
    }

    #[test]
    fn an_intraday_bar_is_an_instant_and_a_day_bar_a_date() {
        let t = time::OffsetDateTime::from_unix_timestamp(1_796_049_000).unwrap();
        assert_eq!(
            bar_time(BarTimestamp::DateTime(t)).unwrap(),
            BarTime::At(1_796_049_000)
        );
        let d = time::Date::from_calendar_date(2026, time::Month::November, 27).unwrap();
        assert_eq!(
            bar_time(BarTimestamp::Date(d)).unwrap(),
            BarTime::Day(chrono::NaiveDate::from_ymd_opt(2026, 11, 27).unwrap())
        );
    }
}
