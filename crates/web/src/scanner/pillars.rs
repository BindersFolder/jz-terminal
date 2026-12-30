use std::collections::BTreeMap;

use chrono::{DateTime, Duration, NaiveDate, Timelike, Utc};
use engine::calendar;
use serde::{Deserialize, Serialize};

use super::feed::{CandleBar, DailyBar, FloatState, MinuteBar, News, Print};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Pillar {
    Up,
    RelVol,
    News,
    Price,
    Float,
}

pub const PILLARS: [Pillar; 5] = [
    Pillar::Up,
    Pillar::RelVol,
    Pillar::News,
    Pillar::Price,
    Pillar::Float,
];

impl Pillar {
    pub fn words(self) -> &'static str {
        match self {
            Pillar::Up => "up on the day",
            Pillar::RelVol => "relative volume",
            Pillar::News => "news catalyst",
            Pillar::Price => "price",
            Pillar::Float => "float",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Check {
    Pass,
    Fail,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Thresholds {
    pub up_min_pct: f64,
    pub relvol_min: f64,
    pub price_min: f64,
    pub price_max: f64,
    pub float_max: f64,
    pub hours: Option<(u32, u32)>,
}

pub const RELVOL_DAYS: [usize; 2] = [30, 50];
pub const RELVOL_DAYS_DEFAULT: usize = 50;

pub const FIVE_PILLARS: Thresholds = Thresholds {
    up_min_pct: 10.0,
    relvol_min: 5.0,
    price_min: 2.0,
    price_max: 20.0,
    float_max: 20_000_000.0,
    hours: None,
};

pub const A_QUALITY: Thresholds = Thresholds {
    up_min_pct: 30.0,
    relvol_min: 5.0,
    price_min: 5.0,
    price_max: 10.0,
    float_max: 10_000_000.0,
    hours: Some((7, 10)),
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Preset {
    #[serde(rename = "5 PILLARS")]
    FivePillars,
    #[serde(rename = "A QUALITY")]
    AQuality,
}

impl Preset {
    pub fn words(self) -> &'static str {
        match self {
            Preset::FivePillars => "5 PILLARS",
            Preset::AQuality => "A QUALITY",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        let t = s.trim();
        if t.eq_ignore_ascii_case("5 PILLARS") || t.eq_ignore_ascii_case("MY OWN") {
            Some(Preset::FivePillars)
        } else if t.eq_ignore_ascii_case("A QUALITY") {
            Some(Preset::AQuality)
        } else {
            None
        }
    }

    pub fn thresholds(self, my_own: &Thresholds) -> Thresholds {
        match self {
            Preset::FivePillars => my_own.clone(),
            Preset::AQuality => A_QUALITY,
        }
    }
}

pub const PRICE_FLOOR: f64 = 1.0;

pub fn thresholds_ok(t: &Thresholds) -> Result<(), String> {
    let all = [
        t.up_min_pct,
        t.relvol_min,
        t.price_min,
        t.price_max,
        t.float_max,
    ];
    if all.iter().any(|x| !x.is_finite() || *x < 0.0) {
        return Err("every number: zero or more".into());
    }
    if t.price_min < PRICE_FLOOR {
        return Err(format!("the lowest price: ${PRICE_FLOOR:.2} or more"));
    }
    if t.price_min > t.price_max {
        return Err("the lowest price is above the highest".into());
    }
    if t.up_min_pct > 10_000.0 || t.relvol_min > 10_000.0 || t.price_max > 100_000.0 {
        return Err("a number too large to be meant".into());
    }
    if let Some((a, b)) = t.hours
        && (a >= b || b > 24)
    {
        return Err("hours: from before to, within the day".into());
    }
    Ok(())
}

pub struct Values<'a> {
    pub change_pct: Option<f64>,
    pub relvol: Option<f64>,
    pub news: &'a News,
    pub price: Option<f64>,
    pub float: &'a FloatState,
}

fn at_least(v: Option<f64>, min: f64) -> Check {
    match v {
        Some(x) if x >= min => Check::Pass,
        Some(_) => Check::Fail,
        None => Check::Unknown,
    }
}

pub fn check(p: Pillar, v: &Values, t: &Thresholds) -> Check {
    match p {
        Pillar::Up => at_least(v.change_pct, t.up_min_pct),
        Pillar::RelVol => at_least(v.relvol, t.relvol_min),
        Pillar::News => match v.news {
            News::Found { .. } => Check::Pass,
            News::NoneFound { .. } => Check::Fail,
            News::NotChecked { .. } => Check::Unknown,
        },
        Pillar::Price => match v.price {
            Some(x) if x >= t.price_min && x <= t.price_max => Check::Pass,
            Some(_) => Check::Fail,
            None => Check::Unknown,
        },
        Pillar::Float => match v.float {
            FloatState::Manual { shares, .. } | FloatState::Known { shares, .. } => {
                if *shares < t.float_max {
                    Check::Pass
                } else {
                    Check::Fail
                }
            }
            FloatState::Ceiling { shares, .. } => {
                if *shares < t.float_max {
                    Check::Pass
                } else {
                    Check::Unknown
                }
            }
            FloatState::MayBeStale { .. } | FloatState::Unknown { .. } => Check::Unknown,
        },
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Group {
    MeetsAll,
    OneShort,
    TwoOrMore,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Score {
    pub checks: Vec<(Pillar, Check)>,
    pub met: usize,
    pub unknown: usize,
    pub group: Group,
    pub missing: Vec<Pillar>,
    pub shown: String,
    pub in_hours: Option<bool>,
    pub counts: bool,
}

pub fn score(v: &Values, t: &Thresholds, now: DateTime<Utc>) -> Score {
    let checks: Vec<(Pillar, Check)> = PILLARS.iter().map(|p| (*p, check(*p, v, t))).collect();
    let met = checks.iter().filter(|c| c.1 == Check::Pass).count();
    let unknown = checks.iter().filter(|c| c.1 == Check::Unknown).count();
    let group = match met {
        5 => Group::MeetsAll,
        4 => Group::OneShort,
        _ => Group::TwoOrMore,
    };
    let missing = checks
        .iter()
        .filter(|c| c.1 != Check::Pass)
        .map(|c| c.0)
        .collect();
    let shown = format!("{met} / 5{}", if unknown > 0 { " ?" } else { "" });
    let in_hours = t.hours.map(|(a, b)| {
        let h = calendar::ny(now).1.hour();
        h >= a && h < b
    });
    Score {
        checks,
        met,
        unknown,
        group,
        missing,
        shown,
        in_hours,
        counts: in_hours.unwrap_or(true),
    }
}

pub fn order<T>(rows: &mut [T], change: impl Fn(&T) -> Option<f64>, symbol: impl Fn(&T) -> &str) {
    rows.sort_by(|a, b| match (change(a), change(b)) {
        (Some(x), Some(y)) => y.total_cmp(&x).then_with(|| symbol(a).cmp(symbol(b))),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => symbol(a).cmp(symbol(b)),
    });
}

pub fn nothing_meets(groups: &[Group]) -> Option<String> {
    if groups.contains(&Group::MeetsAll) {
        return None;
    }
    let short = groups.iter().filter(|g| **g == Group::OneShort).count();
    Some(format!("Nothing meets all 5; {short} one short"))
}

pub fn average_daily(days: &[(NaiveDate, f64)], before: NaiveDate, n: usize) -> Option<f64> {
    let past: Vec<f64> = days
        .iter()
        .filter(|(d, _)| *d < before)
        .map(|(_, v)| *v)
        .collect();
    if n == 0 || past.len() < n {
        return None;
    }
    let a = past[past.len() - n..].iter().sum::<f64>() / n as f64;
    (a > 0.0).then_some(a)
}

pub fn ratio(v: Option<f64>, normal: Option<f64>) -> Option<f64> {
    match (v, normal) {
        (Some(v), Some(n)) if n > 0.0 && v >= 0.0 => Some(v / n),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Profile {
    pub minutes: u32,
    pub days: usize,
    pub slots: BTreeMap<u32, f64>,
}

pub(super) fn minute_of(t: DateTime<Utc>) -> (NaiveDate, u32) {
    let (d, tm) = calendar::ny(t);
    (d, tm.hour() * 60 + tm.minute())
}

pub fn profile(bars: &[(DateTime<Utc>, f64)], minutes: u32, today: NaiveDate) -> Option<Profile> {
    let mut days = std::collections::BTreeSet::new();
    let mut sums: BTreeMap<u32, f64> = BTreeMap::new();
    for (t, v) in bars {
        let (d, m) = minute_of(*t);
        if d >= today {
            continue;
        }
        days.insert(d);
        *sums.entry(m - m % minutes.max(1)).or_default() += v;
    }
    let n = days.len();
    (n > 0).then(|| Profile {
        minutes,
        days: n,
        slots: sums.into_iter().map(|(k, v)| (k, v / n as f64)).collect(),
    })
}

pub fn normal_by(p: &Profile, minute: u32) -> f64 {
    p.slots
        .iter()
        .filter(|(start, _)| *start + p.minutes <= minute)
        .map(|(_, v)| v)
        .sum()
}

pub const MIN_NORMAL_SHARES: f64 = 10_000.0;

pub fn relvol_by_time(
    so_far: Option<f64>,
    p: Option<&Profile>,
    now: DateTime<Utc>,
    min_normal: f64,
) -> Option<f64> {
    let p = p?;
    let normal = normal_by(p, minute_of(now).1);
    if normal < min_normal {
        return None;
    }
    ratio(so_far, Some(normal))
}

pub fn volume_in_last(
    readings: &[(DateTime<Utc>, f64)],
    now: DateTime<Utc>,
    window: Duration,
    slack: Duration,
) -> Option<f64> {
    let (_, latest) = readings
        .iter()
        .filter(|(t, _)| *t <= now)
        .max_by_key(|(t, _)| *t)?;
    let start = now - window;
    let (t0, v0) = readings
        .iter()
        .filter(|(t, _)| *t <= start)
        .max_by_key(|(t, _)| *t)?;
    (*t0 >= start - slack && latest >= v0).then(|| latest - v0)
}

/// Volume traded in the last `mins` minutes summed from 1-minute bars.
/// Used as a fallback for 5m RVOL when live poll readings haven't accumulated 5m yet.
pub fn volume_in_last_minutes(
    bars: &[super::feed::MinuteBar],
    now: DateTime<Utc>,
    mins: i64,
) -> Option<f64> {
    if mins <= 0 || bars.is_empty() {
        return None;
    }
    let window_start = now - Duration::minutes(mins);
    let fresh_cutoff = now - Duration::minutes(mins + 5);
    let mut sum = 0.0;
    let mut has_recent = false;
    for b in bars {
        if b.at > now || !b.volume.is_finite() || b.volume < 0.0 {
            continue;
        }
        if b.at >= fresh_cutoff {
            has_recent = true;
        }
        if b.at >= window_start {
            sum += b.volume;
        }
    }
    has_recent.then_some(sum)
}

pub fn normal_last_five(p: &Profile, now: DateTime<Utc>) -> Option<f64> {
    let m = minute_of(now).1;
    let from = m.checked_sub(5)?;
    let n: f64 = p
        .slots
        .iter()
        .filter(|(s, _)| **s >= from - from % p.minutes && **s < m)
        .map(|(s, v)| {
            let (a, b) = (*s, *s + p.minutes);
            let overlap = b.min(m).saturating_sub(a.max(from));
            v * overlap as f64 / p.minutes as f64
        })
        .sum();
    (n > 0.0).then_some(n)
}

pub const MIN_NORMAL_FIVE: f64 = 100.0;

pub const PM_AVG_DAYS: usize = 20;
pub const PM_VOL_MIN_PCT_DEFAULT: f64 = 10.0;
pub const ATR_PERIOD: usize = 14;

pub fn atr(candles: &[super::feed::DailyBar], before: NaiveDate, n: usize) -> Option<f64> {
    if n == 0 {
        return None;
    }
    let mut by_day: BTreeMap<NaiveDate, &super::feed::DailyBar> = BTreeMap::new();
    for c in candles {
        if c.date < before
            && c.high.is_finite()
            && c.low.is_finite()
            && c.close.is_finite()
            && c.low > 0.0
            && c.high >= c.low
            && c.close > 0.0
        {
            by_day.insert(c.date, c);
        }
    }
    let bars: Vec<&super::feed::DailyBar> = by_day.into_values().collect();
    if bars.len() < n + 1 {
        return None;
    }
    let trs: Vec<f64> = bars
        .windows(2)
        .map(|w| {
            let (prev, cur) = (w[0], w[1]);
            (cur.high - cur.low)
                .max((cur.high - prev.close).abs())
                .max((cur.low - prev.close).abs())
        })
        .collect();
    let mut val = trs[..n].iter().sum::<f64>() / n as f64;
    for tr in &trs[n..] {
        val = (val * (n as f64 - 1.0) + tr) / n as f64;
    }
    (val.is_finite() && val > 0.0).then_some(val)
}

pub fn today_move(print: Option<&super::feed::Print>, prior_close: Option<f64>) -> Option<f64> {
    let p = print?;
    let prev = prior_close
        .filter(|x| x.is_finite() && *x > 0.0)
        .or_else(|| p.prev_close.filter(|x| x.is_finite() && *x > 0.0));
    let day_high = [p.high, p.last]
        .into_iter()
        .flatten()
        .filter(|x| x.is_finite() && *x > 0.0)
        .reduce(f64::max);
    let day_low = [p.low, p.last]
        .into_iter()
        .flatten()
        .filter(|x| x.is_finite() && *x > 0.0)
        .reduce(f64::min);
    let (hi, lo) = (day_high?, day_low?);
    if let Some(c) = prev {
        let tr = (hi - lo).max((hi - c).abs()).max((lo - c).abs());
        (tr.is_finite() && tr >= 0.0).then_some(tr)
    } else {
        (hi > lo).then_some(hi - lo)
    }
}

pub fn atr_multiple(move_usd: Option<f64>, atr_val: Option<f64>) -> Option<f64> {
    ratio(move_usd, atr_val)
}

pub fn is_premarket_ny(at: DateTime<Utc>) -> bool {
    let t = calendar::ny(at).1;
    let m = t.hour() * 60 + t.minute();
    (4 * 60..9 * 60 + 30).contains(&m)
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct PmStats {
    pub volume: Option<f64>,
    pub high: Option<f64>,
    pub low: Option<f64>,
}

pub fn pm_stats(candles: &[super::feed::CandleBar], day: NaiveDate) -> PmStats {
    let mut vol = 0.0;
    let mut saw = false;
    let mut high: Option<f64> = None;
    let mut low: Option<f64> = None;
    for c in candles {
        if calendar::ny(c.at).0 != day || !is_premarket_ny(c.at) {
            continue;
        }
        saw = true;
        if c.volume.is_finite() && c.volume >= 0.0 {
            vol += c.volume;
        }
        if c.high.is_finite() && c.high > 0.0 {
            high = Some(high.map_or(c.high, |h| h.max(c.high)));
        }
        if c.low.is_finite() && c.low > 0.0 {
            low = Some(low.map_or(c.low, |l| l.min(c.low)));
        }
    }
    PmStats {
        volume: saw.then_some(vol),
        high,
        low,
    }
}

pub fn pm_vol_pct(pm_vol: Option<f64>, avg_20d: Option<f64>) -> Option<f64> {
    let v = pm_vol.filter(|x| x.is_finite() && *x >= 0.0)?;
    let a = avg_20d.filter(|x| x.is_finite() && *x > 0.0)?;
    Some(v / a * 100.0)
}

pub fn five_min_relvol(last5: Option<f64>, normal: Option<f64>) -> Option<f64> {
    ratio(last5, normal.filter(|n| *n >= MIN_NORMAL_FIVE))
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Rotation {
    pub times: f64,
    pub at_least: bool,
    pub may_be_stale: bool,
    pub mark: u8,
}

pub fn rotation_mark(x: f64) -> u8 {
    match x {
        x if x >= 3.0 => 3,
        x if x >= 1.0 => 2,
        x if x >= 0.5 => 1,
        _ => 0,
    }
}

pub fn rotation(volume: Option<f64>, f: &FloatState) -> Option<Rotation> {
    let (shares, at_least, stale) = match f {
        FloatState::Manual { shares, .. } | FloatState::Known { shares, .. } => {
            (*shares, false, false)
        }
        FloatState::Ceiling { shares, .. } => (*shares, true, false),
        FloatState::MayBeStale { shares, .. } => (*shares, false, true),
        FloatState::Unknown { .. } => return None,
    };
    let times = ratio(volume, Some(shares))?;
    Some(Rotation {
        times,
        at_least,
        may_be_stale: stale,
        mark: rotation_mark(times),
    })
}

pub const MICRO_FLOAT_SHARES: f64 = 5_000_000.0;
pub const NANO_FLOAT_SHARES: f64 = 1_000_000.0;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MicroFloat {
    pub tier: &'static str,
    pub label: &'static str,
    pub shares: f64,
    pub at_least_ceiling: bool,
}

pub fn micro_float(f: &FloatState) -> Option<MicroFloat> {
    let (shares, at_least_ceiling) = match f {
        FloatState::Manual { shares, .. } | FloatState::Known { shares, .. } => (*shares, false),
        FloatState::Ceiling { shares, .. } => (*shares, true),
        FloatState::MayBeStale { .. } | FloatState::Unknown { .. } => return None,
    };
    if !shares.is_finite() || shares <= 0.0 {
        return None;
    }
    if shares < NANO_FLOAT_SHARES {
        Some(MicroFloat {
            tier: "sub_1m",
            label: "MICRO <1M",
            shares,
            at_least_ceiling,
        })
    } else if shares < MICRO_FLOAT_SHARES {
        Some(MicroFloat {
            tier: "sub_5m",
            label: "MICRO <5M",
            shares,
            at_least_ceiling,
        })
    } else {
        None
    }
}

pub fn float_rotation_view(volume: Option<f64>, f: &FloatState) -> serde_json::Value {
    if let FloatState::Unknown { why } = f {
        return serde_json::json!({
            "state": "unknown",
            "label": "unknown",
            "times": null,
            "why": why,
        });
    }
    if let Some(rot) = rotation(volume, f) {
        let label = format!("{}{:.1}x", if rot.at_least { "≥" } else { "" }, rot.times);
        serde_json::json!({
            "state": "known",
            "times": rot.times,
            "at_least": rot.at_least,
            "may_be_stale": rot.may_be_stale,
            "mark": rot.mark,
            "label": label,
        })
    } else {
        serde_json::json!({
            "state": "no_volume",
            "label": "—",
            "times": null,
            "why": "volume not read yet",
        })
    }
}

pub fn float_disagreement(
    manual: Option<(f64, NaiveDate)>,
    read: Option<&super::feed::FloatRead>,
) -> Option<String> {
    let ceiling = read.and_then(|r| r.ceiling.as_ref()).map(|c| c.value)?;
    if !ceiling.is_finite() || ceiling <= 0.0 {
        return None;
    }
    if let Some((shares, _)) = manual
        && shares.is_finite()
        && shares > ceiling * 1.1
    {
        return Some(format!(
            "manual float ({:.1}M) exceeds SEC shares outstanding ({:.1}M)",
            shares / 1e6,
            ceiling / 1e6
        ));
    }
    if let Some((shares, _)) = read.and_then(|r| r.float)
        && shares.is_finite()
        && shares > ceiling * 1.1
    {
        return Some(format!(
            "reported float ({:.1}M) exceeds SEC shares outstanding ({:.1}M)",
            shares / 1e6,
            ceiling / 1e6
        ));
    }
    None
}

pub const PRINT_STALE_AFTER: Duration = Duration::seconds(300);

pub fn print_stale(print_at: Option<DateTime<Utc>>, now: DateTime<Utc>) -> bool {
    print_at.is_none_or(|t| now - t > PRINT_STALE_AFTER)
}

pub fn runaway_gap(
    candles: &[DailyBar],
    print: Option<&Print>,
    atr_14: Option<f64>,
    avg_vol_20d: Option<f64>,
    relvol: Option<f64>,
    today: NaiveDate,
) -> serde_json::Value {
    let mut prior: Vec<&DailyBar> = candles
        .iter()
        .filter(|c| {
            c.date < today
                && c.open.is_finite()
                && c.high.is_finite()
                && c.low.is_finite()
                && c.close.is_finite()
                && c.high > 0.0
                && c.close > 0.0
        })
        .collect();
    prior.sort_by_key(|c| c.date);
    prior.dedup_by_key(|c| c.date);

    let Some(p) = print else {
        return serde_json::json!({"flagged": false, "state": "unknown", "why": "print not read yet"});
    };
    if prior.len() < 5 {
        return serde_json::json!({"flagged": false, "state": "unknown", "why": "need 5 prior daily bars"});
    }
    let today_low =
        p.low
            .filter(|x| x.is_finite() && *x > 0.0)
            .or_else(|| match (p.open, p.last) {
                (Some(o), Some(l)) if o.is_finite() && o > 0.0 && l.is_finite() && l > 0.0 => {
                    Some(o.min(l))
                }
                _ => None,
            });
    let Some(today_low) = today_low else {
        return serde_json::json!({"flagged": false, "state": "unknown", "why": "today low unknown"});
    };

    let n = prior.len();
    let prior_last = prior[n - 1];
    let sma5 = prior[n - 5..n].iter().map(|c| c.close).sum::<f64>() / 5.0;
    let uptrend = prior_last.close > prior[n - 5].close && prior_last.close > sma5;

    let prior_high = prior_last.high;
    let gap_usd = today_low - prior_high;
    let gap_pct = gap_usd / prior_high * 100.0;
    let gap_atr = atr_14
        .filter(|a| a.is_finite() && *a > 0.0)
        .map(|a| gap_usd / a);
    let size_ok = gap_usd > 0.0 && (gap_pct >= 5.0 || gap_atr.is_some_and(|x| x >= 0.25));

    let relvol_clean = relvol.filter(|r| r.is_finite() && *r >= 0.0);
    let vol_ratio = match (
        p.whole_volume(),
        avg_vol_20d.filter(|a| a.is_finite() && *a > 0.0),
    ) {
        (Some(v), Some(a)) => Some(v / a),
        _ => None,
    };
    let volume_known = relvol_clean.is_some() || vol_ratio.is_some();
    let volume_ok = relvol_clean.is_some_and(|r| r >= 1.5) || vol_ratio.is_some_and(|r| r >= 1.5);
    let price_candidate = uptrend && gap_usd > 0.0 && size_ok;
    if price_candidate && !volume_known {
        return serde_json::json!({
            "flagged": false,
            "state": "unknown",
            "why": "volume not read yet",
            "gap_pct": gap_pct,
            "gap_atr": gap_atr,
            "prior_high": prior_high,
            "today_low": today_low,
            "uptrend": uptrend,
            "size_ok": size_ok,
            "volume_ok": false,
            "vol_ratio": vol_ratio,
        });
    }
    let flagged = price_candidate && volume_ok;

    serde_json::json!({
        "flagged": flagged,
        "state": if flagged { "flagged" } else { "clear" },
        "gap_pct": gap_pct,
        "gap_atr": gap_atr,
        "prior_high": prior_high,
        "today_low": today_low,
        "uptrend": uptrend,
        "size_ok": size_ok,
        "volume_ok": volume_ok,
        "vol_ratio": vol_ratio,
    })
}

fn tf_body_expansion(
    raw_bars: &[CandleBar],
    bar_mins: i64,
    live_price: Option<f64>,
    now: DateTime<Utc>,
) -> serde_json::Value {
    let day_start = calendar::scanner_day_start(now);
    let mut bars: Vec<CandleBar> = raw_bars
        .iter()
        .filter(|b| {
            b.at >= day_start
                && b.open.is_finite()
                && b.high.is_finite()
                && b.low.is_finite()
                && b.close.is_finite()
                && b.volume.is_finite()
                && b.open > 0.0
                && b.close > 0.0
                && b.volume >= 0.0
        })
        .cloned()
        .collect();
    bars.sort_by_key(|b| b.at);
    bars.dedup_by_key(|b| b.at);

    let dur = Duration::minutes(bar_mins);
    let completed: Vec<CandleBar> = bars.iter().filter(|b| b.at + dur <= now).cloned().collect();
    let live_bar = bars
        .iter()
        .rfind(|b| b.at <= now && b.at + dur > now)
        .cloned();

    let (cur_open, cur_close, cur_vol, close_confirmed, prior_bars) = if let Some(cur) = live_bar
        && completed.len() >= 3
    {
        let px = live_price
            .filter(|x| x.is_finite() && *x > 0.0)
            .unwrap_or(cur.close);
        (cur.open, px, cur.volume, false, &completed[..])
    } else if completed.len() >= 4 {
        let n = completed.len();
        let cur = &completed[n - 1];
        (cur.open, cur.close, cur.volume, true, &completed[..n - 1])
    } else {
        return serde_json::json!({
            "state": "unknown",
            "ratio": null,
            "volume_ok": false,
            "expanded": false,
        });
    };

    let prior3 = &prior_bars[prior_bars.len() - 3..];
    let max_prev_body = prior3
        .iter()
        .map(|b| (b.close - b.open).abs())
        .fold(0.0_f64, f64::max);
    if max_prev_body < 1e-6 {
        return serde_json::json!({
            "state": "unknown",
            "ratio": null,
            "volume_ok": false,
            "expanded": false,
            "close_confirmed": close_confirmed,
        });
    }
    let cur_body = (cur_close - cur_open).abs();
    let ratio = cur_body / max_prev_body;

    let vol_win = &prior_bars[prior_bars.len().saturating_sub(10)..];
    let avg_prior_vol = vol_win.iter().map(|b| b.volume).sum::<f64>() / vol_win.len() as f64;
    let vol_ratio = (avg_prior_vol > 0.0).then(|| cur_vol / avg_prior_vol);
    let volume_ok = vol_ratio.is_some_and(|r| r > 1.0);
    let direction = if cur_close >= cur_open {
        "bull"
    } else {
        "bear"
    };
    let expanded = volume_ok && ratio >= 1.5;

    serde_json::json!({
        "state": if expanded { "expanded" } else if volume_ok { "normal" } else { "low_volume" },
        "ratio": ratio,
        "cur_body": cur_body,
        "max_prev_body": max_prev_body,
        "volume_ok": volume_ok,
        "vol_ratio": vol_ratio,
        "close_confirmed": close_confirmed,
        "direction": direction,
        "expanded": expanded,
    })
}

pub fn body_expansion(
    minute_bars: &[MinuteBar],
    five_min_bars: &[CandleBar],
    live_price: Option<f64>,
    now: DateTime<Utc>,
) -> serde_json::Value {
    let raw1: Vec<CandleBar> = minute_bars
        .iter()
        .map(|b| CandleBar {
            at: b.at,
            open: b.open,
            high: b.high,
            low: b.low,
            close: b.close,
            volume: b.volume,
        })
        .collect();
    let m1 = tf_body_expansion(&raw1, 1, live_price, now);
    let m5 = tf_body_expansion(five_min_bars, 5, live_price, now);

    let mut best: Option<(&'static str, f64, &serde_json::Value)> = None;
    for (tf, v) in [("1m", &m1), ("5m", &m5)] {
        if v["volume_ok"] == true
            && let Some(r) = v["ratio"].as_f64()
            && best.is_none_or(|(_, br, _)| r > br)
        {
            best = Some((tf, r, v));
        }
    }
    let raw_expanded_without_vol = best.is_none()
        && (m1["ratio"].as_f64().is_some_and(|r| r >= 1.5)
            || m5["ratio"].as_f64().is_some_and(|r| r >= 1.5));

    serde_json::json!({
        "best_ratio": best.map(|(_, r, _)| r),
        "best_tf": best.map(|(tf, _, _)| tf),
        "close_confirmed": best.and_then(|(_, _, v)| v["close_confirmed"].as_bool()),
        "direction": best.and_then(|(_, _, v)| v["direction"].as_str()),
        "volume_ok": best.is_some(),
        "raw_expanded_without_vol": raw_expanded_without_vol,
        "m1": m1,
        "m5": m5,
    })
}

pub const COLLAPSED_52W_RATIO: f64 = 0.20;
pub const COLLAPSED_5D_RATIO: f64 = 0.50;
pub const COLLAPSED_LOOKBACK_DAYS: usize = 5;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CollapsedStatus {
    pub flagged: bool,
    pub state: &'static str,
    pub label: Option<&'static str>,
    pub pct_of_52w_high: Option<f64>,
    pub change_5d_pct: Option<f64>,
    pub close_5d_ago: Option<f64>,
    pub prior_days: usize,
    pub why: Option<String>,
}

pub fn collapsed_status(
    price: Option<f64>,
    week52_high: Option<f64>,
    candles: &[DailyBar],
    today: NaiveDate,
) -> CollapsedStatus {
    let mut by_day: BTreeMap<NaiveDate, f64> = BTreeMap::new();
    for c in candles {
        if c.date < today && c.close.is_finite() && c.close > 0.0 {
            by_day.insert(c.date, c.close);
        }
    }
    let closes: Vec<f64> = by_day.into_values().collect();
    let prior_days = closes.len();
    let close_5d_ago = (prior_days >= COLLAPSED_LOOKBACK_DAYS)
        .then(|| closes[prior_days - COLLAPSED_LOOKBACK_DAYS]);
    let Some(px) = price.filter(|x| x.is_finite() && *x > 0.0) else {
        return CollapsedStatus {
            flagged: false,
            state: "unknown",
            label: Some("history unknown"),
            pct_of_52w_high: None,
            change_5d_pct: None,
            close_5d_ago,
            prior_days,
            why: Some("history unknown".into()),
        };
    };
    let w52 = week52_high.filter(|h| h.is_finite() && *h > 0.0);
    let pct_of_52w_high = w52.map(|h| px / h * 100.0);
    let below_52w = w52.is_some_and(|h| px < h * COLLAPSED_52W_RATIO);
    let change_5d_pct = close_5d_ago.map(|c5| (px / c5 - 1.0) * 100.0);
    let down_5d = close_5d_ago.is_some_and(|c5| px < c5 * COLLAPSED_5D_RATIO);
    if below_52w || down_5d {
        let why = match (below_52w, down_5d) {
            (true, true) => format!(
                "{:.1}% of 52-week high and {:.1}% over 5 trading days",
                pct_of_52w_high.unwrap_or(0.0),
                change_5d_pct.unwrap_or(0.0),
            ),
            (true, false) => format!(
                "{:.1}% of 52-week high (< 20%)",
                pct_of_52w_high.unwrap_or(0.0),
            ),
            (false, true) => format!(
                "{:.1}% over 5 trading days (down > 50%)",
                change_5d_pct.unwrap_or(0.0),
            ),
            (false, false) => String::new(),
        };
        CollapsedStatus {
            flagged: true,
            state: "collapsed",
            label: Some("COLLAPSED"),
            pct_of_52w_high,
            change_5d_pct,
            close_5d_ago,
            prior_days,
            why: Some(why),
        }
    } else if w52.is_some() && close_5d_ago.is_some() {
        CollapsedStatus {
            flagged: false,
            state: "clear",
            label: None,
            pct_of_52w_high,
            change_5d_pct,
            close_5d_ago,
            prior_days,
            why: None,
        }
    } else {
        CollapsedStatus {
            flagged: false,
            state: "unknown",
            label: Some("history unknown"),
            pct_of_52w_high,
            change_5d_pct,
            close_5d_ago,
            prior_days,
            why: Some("history unknown".into()),
        }
    }
}

pub const REV_SPLIT_RECENT_DAYS: usize = 5;

pub fn trading_days_since(from: NaiveDate, today: NaiveDate) -> usize {
    if from >= today {
        return 0;
    }
    let mut count = 0usize;
    let mut cur = from;
    while let Some(next) = cur.succ_opt() {
        if next > today {
            break;
        }
        if calendar::is_trading_day(next) {
            count += 1;
        }
        cur = next;
    }
    count
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ReverseSplitStatus {
    pub recent_5d: bool,
    pub trading_days_ago: Option<usize>,
    pub date: Option<NaiveDate>,
    pub confirmed: bool,
    pub adjusted: bool,
    /// The day's % may be measured across a split.
    pub check: bool,
    pub label: Option<&'static str>,
    pub source: Option<&'static str>,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SplitAdjustedMetrics {
    pub prev_close: Option<f64>,
    pub change_pct: Option<f64>,
    pub gap_pct: Option<f64>,
    pub atr_14: Option<f64>,
    pub today_move: Option<f64>,
    pub atr_multiple: Option<f64>,
    /// `prev_close` is the daily candle's, not the quote's.
    pub close_of_candle: bool,
    /// The older daily candles are on the same scale as today's price.
    pub history_ok: bool,
    pub reverse_split: ReverseSplitStatus,
}

/// Two closes this many times apart are of a split, or of two different days.
const SPLIT_SIZED: f64 = 1.45;
/// Two readings of one close differ less than this: a quote's may be a thin stock's last trade.
const ONE_CLOSE: f64 = 1.1;
pub const SPLIT_CHECK: &str = "split, check";
const CLOSES_DIFFER: &str = "yesterday's close differs between the quote and the daily candle";

fn is_price(x: &f64) -> bool {
    x.is_finite() && *x > 0.0
}

fn apart(a: f64, b: f64) -> f64 {
    (a / b).max(b / a)
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PrevClose {
    pub close: Option<f64>,
    /// It is the daily candle's, not the quote's.
    pub of_candle: bool,
    /// The candle's is a split's size away, and it is not known why.
    pub check: bool,
}

/// The close the day's % is measured from: that of the last session before `today`, by a daily
/// candle of the whole market, or else by the quote.
pub fn previous_close(
    print: Option<&Print>,
    day: Option<&super::feed::DayVolumes>,
    today: NaiveDate,
) -> PrevClose {
    let session_before = |d: NaiveDate| {
        (1..=10)
            .map(|n| d - Duration::days(n))
            .find(|d| calendar::is_trading_day(*d))
    };
    let day = day.filter(|d| d.tape == super::feed::Tape::Whole && d.split_adjusted != Some(false));
    let candle = |of: Option<NaiveDate>| {
        let of = of?;
        let c = day?.candles.iter().find(|c| c.date == of)?;
        Some(c.close).filter(is_price)
    };
    let last = session_before(today);
    let quote = print.and_then(|p| p.prev_close).filter(is_price);
    let Some(close) = candle(last) else {
        return PrevClose {
            close: quote,
            ..Default::default()
        };
    };
    let by_candle = PrevClose {
        close: Some(close),
        of_candle: true,
        check: false,
    };
    let Some(quote) = quote.filter(|q| apart(close, *q) >= SPLIT_SIZED) else {
        return by_candle;
    };
    let adjusted = day.and_then(|d| d.split_adjusted) == Some(true);
    // At night a quote's close can already be that of the day just ended.
    let night = print.is_some_and(|p| p.read_at >= calendar::ny_time(today, 20, 0));
    let of_the_day_before =
        candle(last.and_then(session_before)).is_some_and(|c| apart(c, quote) < ONE_CLOSE);
    if adjusted || night || of_the_day_before {
        return by_candle;
    }
    PrevClose {
        close: Some(quote),
        of_candle: false,
        check: true,
    }
}

pub fn split_adjusted_metrics(
    print: Option<&Print>,
    day: Option<&super::feed::DayVolumes>,
    float_read: Option<&super::feed::FloatRead>,
    news_snap: Option<&super::feed::NewsSnapshot>,
    today: NaiveDate,
) -> SplitAdjustedMetrics {
    let sec_cand = float_read
        .and_then(|f| f.corporate_actions.as_ref())
        .and_then(|c| c.reverse_split.as_ref())
        .and_then(|rs| {
            let ago = trading_days_since(rs.date, today);
            (ago <= REV_SPLIT_RECENT_DAYS)
                .then(|| (rs.date, ago, rs.confirmed, rs.source, rs.detail.clone()))
        });
    let news_cand = news_snap
        .and_then(|n| n.reverse_split_headline.as_ref())
        .and_then(|h| {
            let d = calendar::ny(h.at).0;
            let ago = trading_days_since(d, today);
            (ago <= REV_SPLIT_RECENT_DAYS).then(|| {
                (
                    d,
                    ago,
                    true,
                    "stored news",
                    format!("{} ({}, {})", h.headline, h.source, d),
                )
            })
        });
    let recent = match (sec_cand, news_cand) {
        (Some(a), Some(b)) => Some(if (b.0, b.2) > (a.0, a.2) { b } else { a }),
        (a, b) => a.or(b),
    };

    let prev = previous_close(print, day, today);
    let last = print.and_then(|p| p.last).filter(is_price);
    let by_close = last
        .zip(prev.close)
        .map(|(l, close)| (l / close - 1.0) * 100.0);
    let quoted = print.and_then(|p| p.change_pct).filter(|_| !prev.of_candle);
    let adjusted = prev.of_candle && day.and_then(|d| d.split_adjusted) == Some(true);
    let jumped = last
        .zip(prev.close)
        .is_some_and(|(l, close)| apart(l, close) >= SPLIT_SIZED);
    let told = recent.is_some();
    let check = !adjusted && (prev.check || (told && (!prev.of_candle || jumped)));
    let history_ok = !check && (!told || adjusted);
    let atr_14 = day
        .filter(|d| history_ok && d.split_adjusted != Some(false))
        .and_then(|d| atr(&d.candles, today, ATR_PERIOD));
    let mv = today_move(print, prev.close);
    let (date, ago, confirmed, source, detail) = match recent {
        Some((d, ago, confirmed, src, detail)) => {
            (Some(d), Some(ago), confirmed, Some(src), Some(detail))
        }
        None => (
            None,
            None,
            false,
            None,
            prev.check.then(|| CLOSES_DIFFER.into()),
        ),
    };
    SplitAdjustedMetrics {
        prev_close: prev.close,
        change_pct: quoted.or(by_close),
        gap_pct: super::view::gap_pct(print.and_then(|p| p.open), prev.close),
        atr_14,
        today_move: mv,
        atr_multiple: atr_multiple(mv, atr_14),
        close_of_candle: prev.of_candle,
        history_ok,
        reverse_split: ReverseSplitStatus {
            recent_5d: told,
            trading_days_ago: ago,
            date,
            confirmed,
            adjusted: prev.of_candle,
            check,
            label: check.then_some(SPLIT_CHECK),
            source,
            detail,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    fn ny(h: u32, m: u32) -> DateTime<Utc> {
        calendar::ny_time(d("2026-12-07"), h, m)
    }

    fn found() -> News {
        News::Found {
            headline: "h".into(),
            source: "s".into(),
            at: ny(7, 0),
            id: "1".into(),
            screen_only: false,
        }
    }

    fn not_checked() -> News {
        News::NotChecked { why: "w".into() }
    }

    fn known(shares: f64) -> FloatState {
        FloatState::Manual {
            shares,
            set_on: d("2026-12-01"),
        }
    }

    fn ceiling(shares: f64) -> FloatState {
        FloatState::Ceiling {
            shares,
            as_of: d("2026-09-30"),
            form: "10-Q".into(),
            source: "SEC".into(),
        }
    }

    fn unknown() -> FloatState {
        FloatState::Unknown { why: "w".into() }
    }

    #[test]
    fn each_pillar_against_its_threshold() {
        use Check::*;
        let t = FIVE_PILLARS;
        type Case = (
            Option<f64>,
            Option<f64>,
            News,
            Option<f64>,
            FloatState,
            [Check; 5],
        );
        let cases: Vec<Case> = vec![
            (
                Some(38.4),
                Some(12.6),
                found(),
                Some(6.42),
                known(8.1e6),
                [Pass, Pass, Pass, Pass, Pass],
            ),
            (
                Some(10.0),
                Some(5.0),
                found(),
                Some(2.0),
                known(19.9e6),
                [Pass, Pass, Pass, Pass, Pass],
            ),
            (
                Some(9.99),
                Some(4.99),
                not_checked(),
                Some(20.01),
                known(20e6),
                [Fail, Fail, Unknown, Fail, Fail],
            ),
            (
                None,
                None,
                News::NoneFound {
                    source: "s".into(),
                    asked_at: ny(7, 0),
                    screen_only: false,
                },
                None,
                unknown(),
                [Unknown, Unknown, Fail, Unknown, Unknown],
            ),
            (
                Some(44.0),
                Some(9.8),
                found(),
                Some(1.99),
                ceiling(15e6),
                [Pass, Pass, Pass, Fail, Pass],
            ),
            (
                Some(44.0),
                Some(9.8),
                found(),
                Some(11.05),
                ceiling(34.2e6),
                [Pass, Pass, Pass, Pass, Unknown],
            ),
        ];
        for (i, (up, rv, news, px, fl, want)) in cases.iter().enumerate() {
            let v = Values {
                change_pct: *up,
                relvol: *rv,
                news,
                price: *px,
                float: fl,
            };
            let got: Vec<Check> = PILLARS.iter().map(|p| check(*p, &v, &t)).collect();
            assert_eq!(got, want.to_vec(), "case {i}");
        }
    }

    #[test]
    fn rows_group_by_pillars_met_and_name_what_is_short() {
        let n = found();
        let f = ceiling(34.2e6);
        let v = Values {
            change_pct: Some(44.0),
            relvol: Some(9.8),
            news: &n,
            price: Some(11.05),
            float: &f,
        };
        let s = score(&v, &FIVE_PILLARS, ny(7, 30));
        assert_eq!(s.group, Group::OneShort);
        assert_eq!(s.missing, vec![Pillar::Float]);
        assert_eq!(s.shown, "4 / 5 ?");
        assert_eq!(s.in_hours, None);
        let a = score(&v, &A_QUALITY, ny(7, 30));
        assert_eq!(a.group, Group::TwoOrMore);
        assert_eq!(a.in_hours, Some(true));
        assert_eq!(score(&v, &A_QUALITY, ny(10, 0)).in_hours, Some(false));
        assert!(s.counts);
        let all = known(8e6);
        let v = Values {
            change_pct: Some(38.4),
            relvol: Some(12.6),
            news: &n,
            price: Some(6.42),
            float: &all,
        };
        let s = score(&v, &A_QUALITY, ny(7, 42));
        assert_eq!((s.group, s.shown.as_str()), (Group::MeetsAll, "5 / 5"));
        assert_eq!(
            nothing_meets(&[Group::OneShort, Group::OneShort, Group::TwoOrMore]).unwrap(),
            "Nothing meets all 5; 2 one short"
        );
        assert!(nothing_meets(&[Group::MeetsAll]).is_none());
    }

    #[test]
    fn a_quality_counts_only_from_7_to_10_and_the_row_stays_either_way() {
        let n = found();
        let all = known(8e6);
        let v = Values {
            change_pct: Some(38.4),
            relvol: Some(12.6),
            news: &n,
            price: Some(6.42),
            float: &all,
        };
        for (h, m, counts) in [(6, 59, false), (7, 0, true), (9, 59, true), (10, 0, false)] {
            let s = score(&v, &A_QUALITY, ny(h, m));
            assert_eq!(s.counts, counts, "{h}:{m}");
            assert_eq!(s.shown, "5 / 5", "the row stays visible at {h}:{m}");
        }
        assert!(score(&v, &FIVE_PILLARS, ny(3, 0)).counts);
    }

    #[test]
    fn the_presets_and_my_own() {
        assert_eq!(Preset::parse("a quality"), Some(Preset::AQuality));
        assert_eq!(Preset::parse("5 PILLARS"), Some(Preset::FivePillars));
        assert_eq!(Preset::parse("my own"), Some(Preset::FivePillars));
        assert_eq!(Preset::parse("nope"), None);
        let mine = Thresholds {
            up_min_pct: 15.0,
            ..FIVE_PILLARS
        };
        assert_eq!(Preset::FivePillars.thresholds(&FIVE_PILLARS), FIVE_PILLARS);
        assert_eq!(Preset::FivePillars.thresholds(&mine).up_min_pct, 15.0);
        assert_eq!(Preset::AQuality.thresholds(&mine), A_QUALITY);
        assert!(thresholds_ok(&mine).is_ok());
        for bad in [
            Thresholds {
                price_min: 30.0,
                ..FIVE_PILLARS
            },
            Thresholds {
                up_min_pct: f64::NAN,
                ..FIVE_PILLARS
            },
            Thresholds {
                relvol_min: -1.0,
                ..FIVE_PILLARS
            },
            Thresholds {
                hours: Some((10, 7)),
                ..FIVE_PILLARS
            },
        ] {
            assert!(thresholds_ok(&bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_biggest_gainer_comes_first_and_an_unknown_change_last() {
        let mut rows = vec![
            ("B", Some(21.7)),
            ("Z", None),
            ("A", Some(44.0)),
            ("C", Some(21.7)),
        ];
        order(&mut rows, |r| r.1, |r| r.0);
        let syms: Vec<&str> = rows.iter().map(|r| r.0).collect();
        assert_eq!(syms, vec!["A", "B", "C", "Z"]);
    }

    #[test]
    fn relative_volume_over_30_or_50_sessions() {
        let days: Vec<(NaiveDate, f64)> = (0..55)
            .map(|i| {
                (
                    d("2026-09-01") + Duration::days(i),
                    if i < 25 { 200.0 } else { 100.0 },
                )
            })
            .collect();
        let today = d("2026-09-01") + Duration::days(55);
        assert_eq!(average_daily(&days, today, 30), Some(100.0));
        assert_eq!(average_daily(&days, today, 50), Some(140.0));
        assert_eq!(average_daily(&days, today, 60), None);
        assert_eq!(average_daily(&days[..10], d("2026-09-05"), 30), None);
        assert_eq!(ratio(Some(500.0), Some(100.0)), Some(5.0));
        assert_eq!(ratio(Some(500.0), Some(0.0)), None);
        assert_eq!(ratio(None, Some(100.0)), None);
    }

    #[test]
    fn relative_volume_by_time_of_day_waits_for_enough_normal_volume() {
        let mut bars = vec![];
        for day in ["2026-12-03", "2026-12-04"] {
            for k in 0..24 {
                bars.push((
                    calendar::ny_time(d(day), 7, 0) + Duration::minutes(5 * k),
                    6_000.0,
                ));
            }
        }
        bars.push((ny(7, 0), 1e9));
        let p = profile(&bars, 5, d("2026-12-07")).unwrap();
        assert_eq!(p.days, 2);
        assert_eq!(p.slots[&(7 * 60)], 6_000.0);
        assert_eq!(normal_by(&p, 7 * 60 + 4), 0.0);
        assert_eq!(normal_by(&p, 7 * 60 + 10), 12_000.0);
        assert_eq!(
            relvol_by_time(Some(60_000.0), Some(&p), ny(7, 5), MIN_NORMAL_SHARES),
            None
        );
        assert_eq!(
            relvol_by_time(Some(60_000.0), Some(&p), ny(7, 10), MIN_NORMAL_SHARES),
            Some(5.0)
        );
        assert_eq!(
            relvol_by_time(Some(60_000.0), None, ny(7, 10), MIN_NORMAL_SHARES),
            None
        );
        assert_eq!(normal_last_five(&p, ny(7, 30)), Some(6_000.0));
        assert_eq!(normal_last_five(&p, ny(7, 32)), Some(6_000.0));
    }

    #[test]
    fn five_minute_volume_needs_a_reading_from_five_minutes_ago() {
        let r = vec![
            (ny(7, 0), 1_000.0),
            (ny(7, 4), 3_000.0),
            (ny(7, 9), 9_000.0),
        ];
        let w = Duration::minutes(5);
        let s = Duration::minutes(2);
        assert_eq!(volume_in_last(&r, ny(7, 9), w, s), Some(6_000.0));
        assert_eq!(volume_in_last(&r, ny(7, 3), w, s), None);
        assert_eq!(volume_in_last(&r[..1], ny(7, 9), w, s), None);
        assert_eq!(five_min_relvol(Some(6_000.0), Some(2_000.0)), Some(3.0));
        assert_eq!(five_min_relvol(Some(6_000.0), Some(500.0)), Some(12.0));
        assert_eq!(five_min_relvol(Some(6_000.0), Some(50.0)), None);
    }

    #[test]
    fn float_rotation_shows_only_with_a_float_and_says_its_basis() {
        assert_eq!(rotation(Some(8e6), &known(10e6)).unwrap().mark, 1);
        let c = rotation(Some(32e6), &ceiling(10e6)).unwrap();
        assert!(c.at_least && c.mark == 3 && (c.times - 3.2).abs() < 1e-9);
        assert!(rotation(Some(1e6), &unknown()).is_none());
        let s = FloatState::MayBeStale {
            shares: 1e6,
            as_of: d("2026-09-30"),
            why: "w".into(),
            source: "SEC".into(),
        };
        assert!(rotation(Some(1e6), &s).unwrap().may_be_stale);
        assert_eq!(
            [0.4, 0.5, 1.0, 2.9, 3.0].map(rotation_mark),
            [0, 1, 2, 2, 3]
        );
        assert!(print_stale(None, ny(7, 0)));
        assert!(!print_stale(Some(ny(7, 0)), ny(7, 5)));
        assert!(print_stale(Some(ny(7, 0)), ny(7, 6)));
    }

    #[test]
    fn premarket_volume_pct_and_pm_stats_work() {
        let day = d("2026-12-07");
        let prev = d("2026-12-04");
        let candles = vec![
            super::super::feed::CandleBar {
                at: calendar::ny_time(prev, 8, 0),
                open: 2.0,
                high: 9.0,
                low: 1.0,
                close: 3.0,
                volume: 500_000.0,
            },
            super::super::feed::CandleBar {
                at: calendar::ny_time(day, 8, 0),
                open: 4.0,
                high: 5.2,
                low: 3.9,
                close: 5.0,
                volume: 80_000.0,
            },
            super::super::feed::CandleBar {
                at: calendar::ny_time(day, 9, 25),
                open: 5.0,
                high: 6.4,
                low: 4.8,
                close: 6.1,
                volume: 70_000.0,
            },
            super::super::feed::CandleBar {
                at: calendar::ny_time(day, 9, 30),
                open: 6.1,
                high: 8.5,
                low: 6.0,
                close: 8.0,
                volume: 900_000.0,
            },
        ];
        let pm = pm_stats(&candles, day);
        assert_eq!(pm.volume, Some(150_000.0));
        assert_eq!(pm.high, Some(6.4));
        assert_eq!(pm.low, Some(3.9));
        assert_eq!(pm_vol_pct(pm.volume, Some(1_000_000.0)), Some(15.0));
        assert_eq!(pm_vol_pct(pm.volume, Some(0.0)), None);
        assert_eq!(pm_vol_pct(None, Some(1_000_000.0)), None);
    }

    #[test]
    fn atr_14_today_move_and_atr_multiple_work() {
        let today = d("2026-12-07");
        let bar = |offset: i64, open: f64, high: f64, low: f64, close: f64| {
            super::super::feed::DailyBar {
                date: today - Duration::days(offset),
                open,
                high,
                low,
                close,
                volume: 100_000.0,
            }
        };
        let short: Vec<_> = (1..=14)
            .rev()
            .map(|i| bar(i, 10.0, 11.0, 9.0, 10.0))
            .collect();
        assert_eq!(atr(&short, today, ATR_PERIOD), None);

        let mut bars: Vec<_> = (2..=16)
            .rev()
            .map(|i| bar(i, 10.0, 11.0, 9.0, 10.0))
            .collect();
        bars.push(bar(1, 10.0, 12.0, 8.0, 10.0));
        bars.push(bar(0, 10.0, 30.0, 5.0, 20.0));
        let got_atr = atr(&bars, today, ATR_PERIOD).unwrap();
        let want_atr = (2.0 * 13.0 + 4.0) / 14.0;
        assert!((got_atr - want_atr).abs() < 1e-9, "{got_atr} vs {want_atr}");

        let p = super::super::feed::Print {
            symbol: "ABCD".into(),
            last: Some(14.5),
            bid: None,
            ask: None,
            prev_close: Some(10.0),
            change_pct: Some(45.0),
            volume: Some(1_000_000.0),
            high: Some(15.0),
            low: Some(12.0),
            open: Some(12.5),
            week52_high: None,
            week52_low: None,
            regular_last: None,
            print_at: Some(ny(9, 45)),
            realtime: Some(true),
            exchange: None,
            asset_sub_type: None,
            source: "t",
            tape: super::super::feed::Tape::Whole,
            read_at: ny(9, 45),
        };
        let mv = today_move(Some(&p), None).unwrap();
        assert!(
            (mv - 5.0).abs() < 1e-9,
            "gap to 15.0 from 10.0 = 5.0, got {mv}"
        );
        let mult = atr_multiple(Some(mv), Some(2.0)).unwrap();
        assert!((mult - 2.5).abs() < 1e-9);

        let mut pm_p = p.clone();
        pm_p.high = None;
        pm_p.low = None;
        pm_p.last = Some(13.0);
        assert!((today_move(Some(&pm_p), None).unwrap() - 3.0).abs() < 1e-9);
    }

    #[test]
    fn micro_float_badges_and_rotation_unknown_state_work() {
        let nano = micro_float(&known(850_000.0)).unwrap();
        assert_eq!(nano.tier, "sub_1m");
        assert_eq!(nano.label, "MICRO <1M");
        assert!(!nano.at_least_ceiling);

        let micro = micro_float(&ceiling(3_200_000.0)).unwrap();
        assert_eq!(micro.tier, "sub_5m");
        assert_eq!(micro.label, "MICRO <5M");
        assert!(micro.at_least_ceiling);

        assert_eq!(micro_float(&known(5_000_000.0)), None);
        assert_eq!(micro_float(&unknown()), None);
        let stale = FloatState::MayBeStale {
            shares: 900_000.0,
            as_of: d("2026-10-01"),
            why: "offering".into(),
            source: "SEC".into(),
        };
        assert_eq!(micro_float(&stale), None);

        let rot_unk = float_rotation_view(Some(2_000_000.0), &unknown());
        assert_eq!(rot_unk["state"], "unknown");
        assert_eq!(rot_unk["label"], "unknown");
        assert!(rot_unk["times"].is_null());

        let rot_ok = float_rotation_view(Some(5_000_000.0), &known(2_500_000.0));
        assert_eq!(rot_ok["state"], "known");
        assert_eq!(rot_ok["times"], 2.0);
        assert_eq!(rot_ok["label"], "2.0x");

        let rot_novol = float_rotation_view(None, &known(2_500_000.0));
        assert_eq!(rot_novol["state"], "no_volume");

        let fl_read = super::super::feed::FloatRead {
            float: Some((15_000_000.0, d("2026-11-01"))),
            ceiling: Some(super::super::sec::Fact {
                value: 10_000_000.0,
                end: d("2026-09-30"),
                filed: d("2026-11-10"),
                form: "10-Q".into(),
                accn: "A".into(),
            }),
            stale: None,
            foreign: false,
            profile: None,
            corporate_actions: None,
            ipo: None,
            source: "SEC",
            short_interest: None,
            read_at: ny(9, 0),
        };
        assert!(
            float_disagreement(None, Some(&fl_read))
                .unwrap()
                .contains("exceeds SEC shares outstanding")
        );
    }

    #[test]
    fn runaway_gap_and_body_expansion_require_above_average_volume() {
        let today = d("2026-12-07");
        let now = ny(10, 15);
        let candles: Vec<DailyBar> = (1..=6)
            .map(|i| DailyBar {
                date: today - Duration::days(7 - i),
                open: 7.0 + i as f64 * 0.4,
                high: 7.6 + i as f64 * 0.4,
                low: 7.0 + i as f64 * 0.4,
                close: 7.5 + i as f64 * 0.4,
                volume: 200_000.0,
            })
            .collect();
        let make_print = |low: f64, vol: f64| Print {
            symbol: "RGAP".into(),
            last: Some(11.2),
            bid: Some(11.19),
            ask: Some(11.21),
            prev_close: Some(9.9),
            change_pct: Some(13.1),
            volume: Some(vol),
            high: Some(11.5),
            low: Some(low),
            open: Some(10.8),
            week52_high: None,
            week52_low: None,
            regular_last: None,
            print_at: Some(now),
            realtime: Some(true),
            exchange: None,
            asset_sub_type: None,
            source: "t",
            tape: crate::scanner::feed::Tape::Whole,
            read_at: now,
        };
        let p_hi = make_print(10.6, 500_000.0);
        let rg_ok = runaway_gap(
            &candles,
            Some(&p_hi),
            Some(1.0),
            Some(200_000.0),
            Some(2.5),
            today,
        );
        assert_eq!(rg_ok["flagged"], true);
        assert_eq!(rg_ok["uptrend"], true);
        assert_eq!(rg_ok["volume_ok"], true);

        let p_lo = make_print(10.6, 100_000.0);
        let rg_lovol = runaway_gap(
            &candles,
            Some(&p_lo),
            Some(1.0),
            Some(200_000.0),
            Some(0.5),
            today,
        );
        assert_eq!(rg_lovol["flagged"], false);
        assert_eq!(rg_lovol["state"], "clear");
        assert_eq!(rg_lovol["volume_ok"], false);

        let mut p_novol = make_print(10.6, 0.0);
        p_novol.volume = None;
        let rg_unread = runaway_gap(
            &candles,
            Some(&p_novol),
            Some(1.0),
            Some(200_000.0),
            None,
            today,
        );
        assert_eq!(rg_unread["flagged"], false);
        assert_eq!(rg_unread["state"], "unknown");
        assert_eq!(rg_unread["why"], "volume not read yet");

        let rg_no_avg = runaway_gap(&candles, Some(&p_hi), Some(1.0), None, None, today);
        assert_eq!(rg_no_avg["flagged"], false);
        assert_eq!(rg_no_avg["state"], "unknown");

        let mut p_nogap = make_print(9.8, 0.0);
        p_nogap.volume = None;
        let rg_nogap = runaway_gap(
            &candles,
            Some(&p_nogap),
            Some(1.0),
            Some(200_000.0),
            None,
            today,
        );
        assert_eq!(rg_nogap["flagged"], false);
        assert_eq!(rg_nogap["state"], "clear");

        let m1_base = vec![
            MinuteBar {
                at: now - Duration::minutes(3),
                open: 10.0,
                high: 10.2,
                low: 9.9,
                close: 10.1,
                volume: 10_000.0,
            },
            MinuteBar {
                at: now - Duration::minutes(2),
                open: 10.1,
                high: 10.25,
                low: 10.05,
                close: 10.2,
                volume: 12_000.0,
            },
            MinuteBar {
                at: now - Duration::minutes(1),
                open: 10.2,
                high: 10.35,
                low: 10.15,
                close: 10.3,
                volume: 11_000.0,
            },
        ];
        let mut m1_hi = m1_base.clone();
        m1_hi.push(MinuteBar {
            at: now,
            open: 10.3,
            high: 10.9,
            low: 10.3,
            close: 10.7,
            volume: 30_000.0,
        });
        let be_hi = body_expansion(&m1_hi, &[], Some(10.9), now);
        assert_eq!(be_hi["volume_ok"], true);
        assert_eq!(be_hi["best_tf"], "1m");
        assert_eq!(be_hi["close_confirmed"], false);
        assert!((be_hi["best_ratio"].as_f64().unwrap() - 6.0).abs() < 1e-6);

        let mut m1_lo = m1_base;
        m1_lo.push(MinuteBar {
            at: now,
            open: 10.3,
            high: 10.9,
            low: 10.3,
            close: 10.9,
            volume: 5_000.0,
        });
        let be_lo = body_expansion(&m1_lo, &[], Some(10.9), now);
        assert_eq!(be_lo["volume_ok"], false);
        assert!(be_lo["best_ratio"].is_null());
        assert_eq!(be_lo["raw_expanded_without_vol"], true);
    }

    #[test]
    fn collapsed_flags_under_twenty_pct_of_52w_high_or_over_fifty_pct_5d_drop_and_marks_unknown_history()
     {
        let today = d("2026-12-07");
        let bars_from = |closes: &[f64]| -> Vec<DailyBar> {
            closes
                .iter()
                .enumerate()
                .map(|(idx, &c)| DailyBar {
                    date: today - Duration::days((closes.len() - idx) as i64),
                    open: c,
                    high: c * 1.05,
                    low: c * 0.95,
                    close: c,
                    volume: 200_000.0,
                })
                .collect()
        };

        let low_52w = collapsed_status(Some(1.99), Some(10.0), &[], today);
        assert!(low_52w.flagged);
        assert_eq!(low_52w.state, "collapsed");
        assert_eq!(low_52w.label, Some("COLLAPSED"));

        let on_edge = collapsed_status(
            Some(2.00),
            Some(10.0),
            &bars_from(&[4.0, 3.6, 3.0, 2.5, 2.2]),
            today,
        );
        assert!(!on_edge.flagged);
        assert_eq!(on_edge.state, "clear");
        assert_eq!(on_edge.label, None);

        let drop_5d = collapsed_status(
            Some(3.90),
            Some(10.0),
            &bars_from(&[8.0, 7.2, 6.0, 5.1, 4.2]),
            today,
        );
        assert!(drop_5d.flagged);
        assert_eq!(drop_5d.state, "collapsed");
        assert_eq!(drop_5d.label, Some("COLLAPSED"));
        assert_eq!(drop_5d.close_5d_ago, Some(8.0));

        let short_bars =
            collapsed_status(Some(6.0), Some(10.0), &bars_from(&[6.5, 6.2, 6.1]), today);
        assert!(!short_bars.flagged);
        assert_eq!(short_bars.state, "unknown");
        assert_eq!(short_bars.label, Some("history unknown"));
        assert_eq!(short_bars.why.as_deref(), Some("history unknown"));

        let no_52w = collapsed_status(
            Some(6.0),
            None,
            &bars_from(&[5.5, 5.6, 5.8, 5.9, 6.0]),
            today,
        );
        assert!(!no_52w.flagged);
        assert_eq!(no_52w.state, "unknown");
        assert_eq!(no_52w.label, Some("history unknown"));
    }

    /// A quote read on a Tuesday, and whole-market candles of the sessions before it, newest first.
    fn close_case(
        quote: f64,
        last: f64,
        closes: &[f64],
    ) -> (Print, super::super::feed::DayVolumes, NaiveDate) {
        let today = d("2026-12-15");
        let now = calendar::ny_time(today, 10, 0);
        let print = Print {
            symbol: "ABCD".into(),
            last: Some(last),
            bid: None,
            ask: None,
            prev_close: Some(quote),
            change_pct: Some((last / quote - 1.0) * 100.0),
            volume: Some(1_000_000.0),
            high: None,
            low: None,
            open: Some(last),
            week52_high: None,
            week52_low: None,
            regular_last: None,
            print_at: Some(now),
            realtime: Some(true),
            exchange: None,
            asset_sub_type: None,
            source: "t",
            tape: crate::scanner::feed::Tape::Whole,
            read_at: now,
        };
        let sessions = ["2026-12-14", "2026-12-11", "2026-12-10", "2026-12-09"];
        let candles: Vec<DailyBar> = sessions
            .iter()
            .zip(closes)
            .map(|(day, c)| DailyBar {
                date: d(day),
                open: *c,
                high: *c,
                low: *c,
                close: *c,
                volume: 1e5,
            })
            .collect();
        let day = super::super::feed::DayVolumes {
            days: vec![],
            candles,
            split_adjusted: None,
            source: "t",
            tape: crate::scanner::feed::Tape::Whole,
            read_at: now,
        };
        (print, day, today)
    }

    #[test]
    fn the_close_behind_the_change_is_the_last_sessions_whole_market_one() {
        let of = |p: &Print, day, today| {
            let m = split_adjusted_metrics(Some(p), day, None, None, today);
            (m.prev_close.unwrap(), m.reverse_split.check)
        };
        // A thin stock: the quote has its last trade, the candle the official close.
        let (p, day, today) = close_case(2.97, 3.30, &[3.30, 3.25]);
        assert_eq!(of(&p, Some(&day), today), (3.30, false));
        let m = split_adjusted_metrics(Some(&p), Some(&day), None, None, today);
        assert!(m.change_pct.unwrap().abs() < 1e-9);
        assert_eq!(
            of(&p, None, today),
            (2.97, false),
            "until the candles are in"
        );

        // One small exchange's candle, 13% off the close.
        let (p, mut day, today) = close_case(1.10, 1.50, &[1.24, 1.20]);
        day.tape = crate::scanner::feed::Tape::OneExchange;
        assert_eq!(of(&p, Some(&day), today), (1.10, false));

        // It ran 140% yesterday and the quote's close is still the day before's.
        let (p, day, today) = close_case(1.10, 2.80, &[2.66, 1.11]);
        assert_eq!(of(&p, Some(&day), today), (2.66, false));

        // The newest candle is from before a 1-for-50 split, four sessions back.
        let (p, mut day, today) = close_case(19.0, 20.9, &[0.385, 0.40, 0.41, 0.385]);
        day.candles.drain(..3);
        assert_eq!(of(&p, Some(&day), today), (19.0, false));

        // The morning of a split: the quote is on the new scale, the candles are not.
        let (p, day, today) = close_case(19.0, 20.9, &[0.385, 0.40]);
        let m = split_adjusted_metrics(Some(&p), Some(&day), None, None, today);
        assert_eq!(m.prev_close, Some(19.0));
        assert!((m.change_pct.unwrap() - 10.0).abs() < 1e-9);
        assert_eq!(m.reverse_split.label, Some("split, check"));
        assert!(!m.history_ok && m.atr_14.is_none());

        // At night the quote's close is already the day's own, and no split.
        let (mut p, day, today) = close_case(9.0, 9.1, &[4.7, 4.5]);
        p.read_at = calendar::ny_time(today + Duration::days(1), 3, 40);
        assert_eq!(of(&p, Some(&day), today), (4.7, false));
    }

    #[test]
    fn a_split_in_the_news_or_a_filing_never_takes_the_change_away() {
        use super::super::feed::{FloatRead, LatestHeadline, NewsSnapshot};
        use super::super::sec::{CorporateActions, ReverseSplitFact};

        assert_eq!(trading_days_since(d("2026-12-07"), d("2026-12-07")), 0);
        assert_eq!(trading_days_since(d("2026-12-04"), d("2026-12-07")), 1);
        assert_eq!(trading_days_since(d("2026-11-30"), d("2026-12-07")), 5);
        assert_eq!(trading_days_since(d("2026-11-27"), d("2026-12-07")), 6);
        let headline = NewsSnapshot {
            latest: None,
            reverse_split_headline: Some(LatestHeadline {
                link: None,
                headline: "Company announces 1-for-20 reverse stock split".into(),
                source: "PR".into(),
                at: calendar::ny_time(d("2026-12-10"), 8, 30),
                id: "n1".into(),
                screen_only: false,
            }),
        };
        let filing = FloatRead {
            float: None,
            ceiling: None,
            stale: None,
            foreign: false,
            profile: None,
            corporate_actions: Some(CorporateActions {
                reverse_split: Some(ReverseSplitFact {
                    date: d("2026-12-14"),
                    confirmed: true,
                    form: "8-K".into(),
                    detail: "1-for-16 reverse split".into(),
                    source: "SEC submissions",
                }),
                ..Default::default()
            }),
            ipo: None,
            short_interest: None,
            source: "SEC",
            read_at: ny(10, 0),
        };
        // Nothing jumped: the closes agree and the change stands without a mark.
        let (p, day, today) = close_case(6.0, 8.5, &[6.02, 5.9]);
        for (f, n) in [(Some(&filing), None), (None, Some(&headline))] {
            let m = split_adjusted_metrics(Some(&p), Some(&day), f, n, today);
            assert!((m.change_pct.unwrap() - (8.5 / 6.02 - 1.0) * 100.0).abs() < 1e-9);
            assert!(m.gap_pct.is_some() && m.today_move.is_some());
            assert!(m.reverse_split.recent_5d && !m.reverse_split.check);
            assert!(m.atr_14.is_none(), "older candles may be on the old scale");
        }
        // Up 163% some days after its split: the change stands, with the mark.
        let (p, day, today) = close_case(1.10, 2.89, &[1.10, 1.05]);
        let m = split_adjusted_metrics(Some(&p), Some(&day), Some(&filing), None, today);
        assert!((m.change_pct.unwrap() - (2.89 / 1.10 - 1.0) * 100.0).abs() < 1e-9);
        assert!(m.reverse_split.check);
        // No candle to compare with.
        let m = split_adjusted_metrics(Some(&p), None, None, Some(&headline), today);
        assert!(m.change_pct.is_some() && m.reverse_split.check);
        assert_eq!(m.reverse_split.source, Some("stored news"));
        // Candles said to be on today's scale are taken whole.
        let (p, mut day, today) = close_case(0.25, 5.0, &[4.0, 4.0]);
        day.split_adjusted = Some(true);
        let m = split_adjusted_metrics(Some(&p), Some(&day), Some(&filing), None, today);
        assert!((m.change_pct.unwrap() - 25.0).abs() < 1e-9);
        assert!(m.reverse_split.adjusted && !m.reverse_split.check && m.history_ok);
    }
}
