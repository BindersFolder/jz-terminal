use std::sync::Arc;

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};

use super::sec;

pub const NOT_OFFERED: &str = "not offered by this source";

/// The trades a volume counts. Only two of the same kind are ever divided by each other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Tape {
    /// Every trade of every US market.
    Whole,
    /// The trades of one small exchange: a part of the volume, from none of it to about a fifth.
    OneExchange,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Print {
    pub symbol: String,
    pub last: Option<f64>,
    pub bid: Option<f64>,
    pub ask: Option<f64>,
    pub prev_close: Option<f64>,
    pub change_pct: Option<f64>,
    pub volume: Option<f64>,
    pub high: Option<f64>,
    pub low: Option<f64>,
    pub open: Option<f64>,
    pub week52_high: Option<f64>,
    pub week52_low: Option<f64>,
    /// The last price of the regular session, where the source keeps it beside a later trade.
    pub regular_last: Option<f64>,
    pub print_at: Option<DateTime<Utc>>,
    pub realtime: Option<bool>,
    pub exchange: Option<String>,
    pub asset_sub_type: Option<String>,
    pub source: &'static str,
    pub tape: Tape,
    pub read_at: DateTime<Utc>,
}

impl Print {
    /// The day's volume where it is the whole market's.
    pub fn whole_volume(&self) -> Option<f64> {
        self.volume
            .filter(|v| self.tape == Tape::Whole && v.is_finite() && *v >= 0.0)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Found {
    pub symbol: String,
    pub feed: &'static str,
    pub rank: Option<u32>,
    pub at: DateTime<Utc>,
    pub print: Option<Print>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LastRow {
    pub symbol: String,
    pub change_pct: Option<f64>,
    pub price: Option<f64>,
    pub volume: Option<f64>,
    pub sources: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LastSession {
    pub at: DateTime<Utc>,
    pub source: String,
    pub rows: Vec<LastRow>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DailyBar {
    pub date: NaiveDate,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DayVolumes {
    pub days: Vec<(NaiveDate, f64)>,
    pub candles: Vec<DailyBar>,
    pub split_adjusted: Option<bool>,
    pub source: &'static str,
    pub tape: Tape,
    pub read_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CandleBar {
    pub at: DateTime<Utc>,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BarVolumes {
    pub bars: Vec<(DateTime<Utc>, f64)>,
    pub candles: Vec<CandleBar>,
    pub minutes: u32,
    pub source: &'static str,
    pub tape: Tape,
    pub read_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MinuteBar {
    pub at: DateTime<Utc>,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MinuteBars {
    pub bars: Vec<MinuteBar>,
    pub source: &'static str,
    pub tape: Tape,
    pub read_at: DateTime<Utc>,
}

/// Whether a candle can be gone by at `now`: one read while it still ran holds only a part of
/// its time, so it is left out from the moment that time is over.
fn whole(at: DateTime<Utc>, minutes: i64, read_at: DateTime<Utc>, now: DateTime<Utc>) -> bool {
    let end = at + chrono::Duration::minutes(minutes);
    end <= read_at || end > now
}

impl MinuteBars {
    pub fn whole(&self, now: DateTime<Utc>) -> Vec<MinuteBar> {
        let ok = |b: &&MinuteBar| whole(b.at, 1, self.read_at, now);
        self.bars.iter().filter(ok).cloned().collect()
    }
}

impl BarVolumes {
    pub fn whole(&self, now: DateTime<Utc>) -> Vec<CandleBar> {
        let ok = |b: &&CandleBar| whole(b.at, i64::from(self.minutes), self.read_at, now);
        self.candles.iter().filter(ok).cloned().collect()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FloatRead {
    pub float: Option<(f64, NaiveDate)>,
    pub ceiling: Option<sec::Fact>,
    pub stale: Option<(sec::Filing, &'static str)>,
    pub foreign: bool,
    pub profile: Option<sec::Profile>,
    pub corporate_actions: Option<sec::CorporateActions>,
    pub ipo: Option<sec::IpoDetails>,
    pub short_interest: Option<f64>,
    pub source: &'static str,
    pub read_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LatestHeadline {
    pub headline: String,
    pub source: String,
    pub at: DateTime<Utc>,
    pub id: String,
    pub screen_only: bool,
    pub link: Option<String>,
}

impl LatestHeadline {
    pub fn is_screen_only(&self) -> bool {
        self.screen_only || store::is_screen_only_source(&self.source)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct NewsSnapshot {
    pub latest: Option<LatestHeadline>,
    pub reverse_split_headline: Option<LatestHeadline>,
}

impl NewsSnapshot {
    pub fn has_screen_only(&self) -> bool {
        self.latest
            .as_ref()
            .is_some_and(LatestHeadline::is_screen_only)
            || self
                .reverse_split_headline
                .as_ref()
                .is_some_and(LatestHeadline::is_screen_only)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum News {
    Found {
        headline: String,
        source: String,
        at: DateTime<Utc>,
        id: String,
        screen_only: bool,
    },
    NoneFound {
        source: String,
        asked_at: DateTime<Utc>,
        screen_only: bool,
    },
    NotChecked {
        why: String,
    },
}

impl News {
    pub fn is_screen_only(&self) -> bool {
        match self {
            News::Found {
                source,
                screen_only,
                ..
            }
            | News::NoneFound {
                source,
                screen_only,
                ..
            } => *screen_only || store::is_screen_only_source(source),
            News::NotChecked { .. } => false,
        }
    }
}

pub trait Feed: Send + Sync {
    fn name(&self) -> &'static str;
    fn set_universe(&self, _symbols: &[String]) {}
    fn needs_current_print(&self) -> bool {
        false
    }
    fn discover(&self, _now: DateTime<Utc>) -> Result<Vec<Found>, String> {
        Err(NOT_OFFERED.into())
    }
    fn prints(&self, _symbols: &[String], _now: DateTime<Utc>) -> Result<Vec<Print>, String> {
        Err(NOT_OFFERED.into())
    }
    /// The prices of `symbols`, and in the same requests those of `also`, for which no further
    /// source is asked.
    fn prints_and(
        &self,
        symbols: &[String],
        also: &[String],
        now: DateTime<Utc>,
    ) -> Result<Vec<Print>, String> {
        self.prints(&[symbols, also].concat(), now)
    }
    fn day_volumes(&self, _symbol: &str, _now: DateTime<Utc>) -> Result<DayVolumes, String> {
        Err(NOT_OFFERED.into())
    }
    /// As `day_volumes`, but from the first source whose candles reach `day`.
    fn day_volumes_to(
        &self,
        symbol: &str,
        _day: NaiveDate,
        now: DateTime<Utc>,
    ) -> Result<DayVolumes, String> {
        self.day_volumes(symbol, now)
    }
    fn bar_volumes(&self, _symbol: &str, _now: DateTime<Utc>) -> Result<BarVolumes, String> {
        Err(NOT_OFFERED.into())
    }
    fn minute_bars(&self, _symbol: &str, _now: DateTime<Utc>) -> Result<MinuteBars, String> {
        Err(NOT_OFFERED.into())
    }
    fn float(&self, _symbol: &str, _now: DateTime<Utc>) -> Result<FloatRead, String> {
        Err(NOT_OFFERED.into())
    }
    fn news(
        &self,
        _symbol: &str,
        _since: DateTime<Utc>,
        _now: DateTime<Utc>,
    ) -> Result<News, String> {
        Err(NOT_OFFERED.into())
    }
    fn news_snapshot(&self, _symbol: &str, _now: DateTime<Utc>) -> Result<NewsSnapshot, String> {
        Err(NOT_OFFERED.into())
    }
    fn news_ahead(&self, _symbols: &[String], _now: DateTime<Utc>) {}
    fn instrument_status(
        &self,
        _symbol: &str,
        _now: DateTime<Utc>,
    ) -> Result<InstrumentStatus, String> {
        Err(NOT_OFFERED.into())
    }
    fn last_session(&self) -> Option<LastSession> {
        None
    }
    /// Lines of a second list read inside discover, said on its own line.
    fn side_lines(&self) -> Vec<(&'static str, Result<usize, String>)> {
        vec![]
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct InstrumentStatus {
    pub buy_blocked: Option<bool>,
    pub liquidate_only: Option<bool>,
    pub overnight_tradable: Option<bool>,
    pub reason: Option<String>,
    pub source: &'static str,
    pub read_at: DateTime<Utc>,
}

impl InstrumentStatus {
    pub fn from_webull_json(
        v: &serde_json::Value,
        source: &'static str,
        read_at: DateTime<Utc>,
    ) -> Self {
        let bool_any = |keys: &[&str]| keys.iter().find_map(|k| v[k].as_bool());
        let liquidate_only = bool_any(&[
            "liquidate_only",
            "close_only",
            "position_closing_only",
            "closing_only",
        ]);
        let buy_blocked = bool_any(&["buy_blocked"])
            .or_else(|| bool_any(&["tradable", "can_buy"]).map(|ok| !ok))
            .or_else(|| liquidate_only.filter(|&x| x));
        let overnight_tradable = bool_any(&[
            "overnight_tradable",
            "overnight_trading",
            "is_overnight_tradable",
            "support_overnight",
        ]);
        let reason = ["reason", "restriction_reason"]
            .iter()
            .find_map(|k| v[k].as_str())
            .map(|s| sec::clean_field(s, 120))
            .filter(|s| !s.is_empty());
        Self {
            buy_blocked,
            liquidate_only,
            overnight_tradable,
            reason,
            source,
            read_at,
        }
    }
}

#[derive(Clone)]
pub struct Sources {
    pub market_wide: Vec<Arc<dyn Feed>>,
    pub sweep: Option<Arc<dyn Feed>>,
    pub prints: Arc<dyn Feed>,
    pub history: Arc<dyn Feed>,
    pub float: Arc<dyn Feed>,
    pub news: Arc<dyn Feed>,
    pub instrument: Option<Arc<dyn Feed>>,
    pub overnight: Option<Arc<dyn Feed>>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum FloatState {
    Manual {
        shares: f64,
        set_on: NaiveDate,
    },
    Known {
        shares: f64,
        as_of: NaiveDate,
        source: String,
    },
    Ceiling {
        shares: f64,
        as_of: NaiveDate,
        form: String,
        source: String,
    },
    MayBeStale {
        shares: f64,
        as_of: NaiveDate,
        why: String,
        source: String,
    },
    Unknown {
        why: String,
    },
}

pub fn float_state(manual: Option<(f64, NaiveDate)>, read: Option<&FloatRead>) -> FloatState {
    let stale_after = |d: NaiveDate| {
        read.and_then(|r| r.stale.as_ref())
            .filter(|(f, _)| f.filed > d)
            .map(|(f, why)| format!("{why} filed {}", f.filed))
    };
    if let Some((shares, set_on)) = manual {
        return match stale_after(set_on) {
            Some(why) => FloatState::MayBeStale {
                shares,
                as_of: set_on,
                why,
                source: "set by you".into(),
            },
            None => FloatState::Manual { shares, set_on },
        };
    }
    let Some(r) = read else {
        return FloatState::Unknown {
            why: "not read yet".into(),
        };
    };
    let as_of_today = r.read_at.date_naive();
    let bad_shares = |shares: f64, date: NaiveDate| -> Option<String> {
        if !shares.is_finite() || shares < sec::MIN_SANE_SHARES {
            return Some("share count under 100,000 looks wrong".into());
        }
        if (as_of_today - date).num_days() > sec::MAX_SHARE_AGE_DAYS {
            return Some(format!("share count from {date} is over 18 months old"));
        }
        None
    };
    if let Some((shares, as_of)) = r.float {
        if let Some(why) = bad_shares(shares, as_of) {
            return FloatState::Unknown { why };
        }
        return match stale_after(as_of) {
            Some(why) => FloatState::MayBeStale {
                shares,
                as_of,
                why,
                source: r.source.into(),
            },
            None => FloatState::Known {
                shares,
                as_of,
                source: r.source.into(),
            },
        };
    }
    if r.foreign && r.source == "SEC" {
        return FloatState::Unknown {
            why: "a foreign filer: its share count is on another basis".into(),
        };
    }
    let Some(c) = &r.ceiling else {
        return FloatState::Unknown {
            why: format!("no share count from {}", r.source),
        };
    };
    if let Some(why) = bad_shares(c.value, c.end) {
        return FloatState::Unknown { why };
    }
    match stale_after(c.filed) {
        Some(why) => FloatState::MayBeStale {
            shares: c.value,
            as_of: c.end,
            why,
            source: r.source.into(),
        },
        None => FloatState::Ceiling {
            shares: c.value,
            as_of: c.end,
            form: c.form.clone(),
            source: r.source.into(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    fn read(ceiling: Option<f64>, stale: Option<&str>, foreign: bool) -> FloatRead {
        FloatRead {
            float: None,
            profile: None,
            corporate_actions: None,
            ceiling: ceiling.map(|v| sec::Fact {
                value: v,
                end: d("2026-09-30"),
                filed: d("2026-11-10"),
                form: "10-Q".into(),
                accn: "A".into(),
            }),
            stale: stale.map(|f| {
                (
                    sec::Filing {
                        form: "424B5".into(),
                        filed: d(f),
                        items: String::new(),
                    },
                    "an offering or prospectus filing",
                )
            }),
            foreign,
            ipo: None,
            source: "SEC",
            short_interest: None,
            read_at: Utc::now(),
        }
    }

    #[test]
    fn the_float_state_table() {
        type Case<'a> = (Option<(f64, NaiveDate)>, Option<FloatRead>, &'a str);
        let cases: Vec<Case> = vec![
            (None, None, "unknown"),
            (None, Some(read(None, None, false)), "unknown"),
            (None, Some(read(Some(8e6), None, true)), "unknown"),
            (None, Some(read(Some(8e6), None, false)), "ceiling"),
            (
                None,
                Some(read(Some(8e6), Some("2026-11-20"), false)),
                "may_be_stale",
            ),
            (
                None,
                Some(read(Some(8e6), Some("2026-11-01"), false)),
                "ceiling",
            ),
            (
                Some((5e6, d("2026-12-01"))),
                Some(read(Some(8e6), Some("2026-11-20"), false)),
                "manual",
            ),
            (
                Some((5e6, d("2026-11-01"))),
                Some(read(Some(8e6), Some("2026-11-20"), false)),
                "may_be_stale",
            ),
            (Some((5e6, d("2026-11-01"))), None, "manual"),
        ];
        for (i, (m, r, want)) in cases.into_iter().enumerate() {
            let s = float_state(m, r.as_ref());
            let v = serde_json::to_value(&s).unwrap();
            assert_eq!(v["state"], want, "case {i}: {v}");
        }
    }

    #[test]
    fn bad_or_old_share_counts_become_unknown() {
        let tiny = read(Some(1.0), None, false);
        assert!(matches!(
            float_state(None, Some(&tiny)),
            FloatState::Unknown { .. }
        ));

        let mut old = read(Some(5_000_000.0), None, false);
        old.ceiling.as_mut().unwrap().end = d("2024-01-01");
        old.ceiling.as_mut().unwrap().filed = d("2024-02-01");
        assert!(matches!(
            float_state(None, Some(&old)),
            FloatState::Unknown { .. }
        ));
    }

    #[test]
    fn a_source_answers_not_offered_for_what_it_does_not_serve() {
        struct Bare;
        impl Feed for Bare {
            fn name(&self) -> &'static str {
                "bare"
            }
        }
        let now = Utc::now();
        assert_eq!(Bare.discover(now).unwrap_err(), NOT_OFFERED);
        assert_eq!(Bare.prints(&[], now).unwrap_err(), NOT_OFFERED);
        assert_eq!(Bare.minute_bars("ABCD", now).unwrap_err(), NOT_OFFERED);
        assert_eq!(Bare.float("ABCD", now).unwrap_err(), NOT_OFFERED);
        assert_eq!(Bare.news("ABCD", now, now).unwrap_err(), NOT_OFFERED);
        assert_eq!(
            Bare.instrument_status("ABCD", now).unwrap_err(),
            NOT_OFFERED
        );
        let parsed = InstrumentStatus::from_webull_json(
            &serde_json::json!({
                "liquidate_only": true,
                "overnight_tradable": false,
                "reason": "Closing transactions only",
            }),
            "Webull",
            now,
        );
        assert_eq!(parsed.liquidate_only, Some(true));
        assert_eq!(parsed.buy_blocked, Some(true));
        assert_eq!(parsed.overnight_tradable, Some(false));
        assert_eq!(parsed.reason.as_deref(), Some("Closing transactions only"));
        let n = serde_json::to_value(News::NotChecked { why: "x".into() }).unwrap();
        assert_eq!(n["state"], "not_checked");
    }
}
