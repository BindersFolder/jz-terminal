use std::collections::{BTreeMap, BTreeSet};

use ::engine::calendar;
use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use serde_json::{Value, json};
use strategies::candles::{self, Candle};

use super::engine::{Settings, State, Sym, movers_past, short_list_for};
use super::feed::{MinuteBar, News};
use super::pillars;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    NewHigh,
    Up10In10,
    Up5In5,
    FirstPullback,
    VwapReclaim,
    ExitHighVolRed,
    ExitToppingTail,
    ExitVwapLoss,
    Offering,
    OvernightBand,
    News,
    Halt,
    RanBefore,
    Reached,
    AllFive,
}

pub const KINDS: [Kind; 15] = [
    Kind::NewHigh,
    Kind::Up10In10,
    Kind::Up5In5,
    Kind::FirstPullback,
    Kind::VwapReclaim,
    Kind::ExitHighVolRed,
    Kind::ExitToppingTail,
    Kind::ExitVwapLoss,
    Kind::Offering,
    Kind::OvernightBand,
    Kind::News,
    Kind::Halt,
    Kind::RanBefore,
    Kind::Reached,
    Kind::AllFive,
];

impl Kind {
    pub fn key(self) -> &'static str {
        match self {
            Kind::NewHigh => "new_high",
            Kind::Up10In10 => "up_10_in_10",
            Kind::Up5In5 => "up_5_in_5",
            Kind::FirstPullback => "first_pullback",
            Kind::VwapReclaim => "vwap_reclaim",
            Kind::ExitHighVolRed => "exit_high_vol_red",
            Kind::ExitToppingTail => "exit_topping_tail",
            Kind::ExitVwapLoss => "exit_vwap_loss",
            Kind::Offering => "offering",
            Kind::OvernightBand => "overnight_band",
            Kind::News => "news",
            Kind::Halt => "halt",
            Kind::RanBefore => "ran_before",
            Kind::Reached => "reached",
            Kind::AllFive => "all_five",
        }
    }

    pub fn words(self) -> &'static str {
        match self {
            Kind::NewHigh => "NEW HIGH",
            Kind::Up10In10 => "UP 10% IN 10 MIN",
            Kind::Up5In5 => "UP 5% IN 5 MIN",
            Kind::FirstPullback => "FIRST PULLBACK",
            Kind::VwapReclaim => "VWAP RECLAIM",
            Kind::ExitHighVolRed => "EXIT CUE · HIGH-VOL RED",
            Kind::ExitToppingTail => "EXIT CUE · TOPPING TAIL",
            Kind::ExitVwapLoss => "EXIT CUE · LOSS OF VWAP",
            Kind::Offering => "OFFERING",
            Kind::OvernightBand => "OVERNIGHT BAND (UNVERIFIED)",
            Kind::News => "NEWS",
            Kind::Halt => "HALT",
            Kind::RanBefore => "RAN BEFORE",
            Kind::Reached => "REACHED",
            Kind::AllFive => "ALL 5 PILLARS",
        }
    }

    pub fn is_exit_cue(self) -> bool {
        matches!(
            self,
            Kind::ExitHighVolRed | Kind::ExitToppingTail | Kind::ExitVwapLoss
        )
    }

    pub fn is_filtered(self) -> bool {
        matches!(
            self,
            Kind::NewHigh
                | Kind::Up10In10
                | Kind::Up5In5
                | Kind::FirstPullback
                | Kind::VwapReclaim
                | Kind::News
                | Kind::Halt
                | Kind::RanBefore
        )
    }

    pub fn parse(s: &str) -> Option<Kind> {
        KINDS.into_iter().find(|k| k.key() == s)
    }
}

pub const HIGH_EVERY: Duration = Duration::seconds(60);
pub const RISE_SHORT: (Duration, f64) = (Duration::minutes(5), 5.0);
pub const RISE_LONG: (Duration, f64) = (Duration::minutes(10), 10.0);
pub const RAN_BEFORE_PCT: f64 = 50.0;
pub const FORMER_MOMO_PCT: f64 = 30.0;
pub const FORMER_MOMO_DAYS: i64 = 14;
pub const HIT_EVERY: Duration = Duration::minutes(2);
pub const SNAPSHOT_EVERY: Duration = Duration::minutes(5);
pub const HALTS_EVERY: Duration = Duration::seconds(30);
pub const SURGE_MIN_PCT: f64 = 10.0;
pub const PULLBACK_HOLD_RATIO: f64 = 0.5;
pub const PULLBACK_MAX_BARS: usize = 3;
pub const PATTERN_STALE: Duration = Duration::minutes(5);
pub const RECLAIM_COOL: Duration = Duration::minutes(5);

#[derive(Debug, Clone, Default)]
pub struct Mem {
    pub high_seen: Option<f64>,
    pub last: BTreeMap<Kind, DateTime<Utc>>,
    pub pullbacks: BTreeSet<i64>,
    pub reclaims: BTreeSet<i64>,
    pub news_at: Option<DateTime<Utc>>,
    pub news_id: Option<String>,
    pub halts: BTreeSet<i64>,
    pub halts_at: Option<DateTime<Utc>>,
    pub ran_checked: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub symbol: String,
    pub kind: Kind,
    pub price: Option<f64>,
    pub detail: String,
    pub dedupe: String,
    pub at: DateTime<Utc>,
    pub screen_only: bool,
}

pub type HaltRow = (i64, String, DateTime<Utc>);

pub struct Inputs<'a> {
    pub halts: &'a dyn Fn(&str) -> Vec<HaltRow>,
    pub ran_before: &'a dyn Fn(&str) -> Option<(String, f64)>,
}

fn cooled(m: &Mem, k: Kind, now: DateTime<Utc>, every: Duration) -> bool {
    m.last.get(&k).is_none_or(|t| now - *t >= every)
}

pub fn rise_in(
    prices: &[(DateTime<Utc>, f64)],
    now: DateTime<Utc>,
    window: Duration,
) -> Option<f64> {
    let inside: Vec<f64> = prices
        .iter()
        .filter(|(t, _)| now - *t <= window && *t <= now)
        .map(|(_, p)| *p)
        .collect();
    if inside.len() < 2 {
        return None;
    }
    let last = *inside.last()?;
    let low = inside.iter().cloned().fold(f64::INFINITY, f64::min);
    (low > 0.0).then(|| (last - low) / low * 100.0)
}

fn bucket(now: DateTime<Utc>, every: Duration) -> i64 {
    now.timestamp() / every.num_seconds().max(1)
}

type Keep<'a> = dyn FnMut(&Event) -> bool + 'a;

fn prior_bar_day_high(s: &Sym, now: DateTime<Utc>) -> Option<f64> {
    let day_start = calendar::scanner_day_start(now);
    let m_hi = s
        .minute_bars
        .as_ref()
        .into_iter()
        .flat_map(|b| b.bars.iter())
        .filter(|b| {
            b.at >= day_start
                && b.at + Duration::minutes(1) <= now
                && b.high.is_finite()
                && b.high > 0.0
        })
        .map(|b| b.high);
    let b_hi = s
        .bars
        .as_ref()
        .into_iter()
        .flat_map(|b| b.candles.iter())
        .filter(|b| {
            b.at >= day_start
                && b.at + Duration::minutes(5) <= now
                && b.high.is_finite()
                && b.high > 0.0
        })
        .map(|b| b.high);
    m_hi.chain(b_hi).reduce(f64::max)
}

fn feed_day_high(p: &super::feed::Print, now: DateTime<Utc>) -> Option<f64> {
    let at = p.print_at?;
    let today = calendar::scanner_day(now);
    let ours = calendar::scanner_day(at) == today && !pillars::is_premarket_ny(at);
    p.high.filter(|h| ours && h.is_finite() && *h > 0.0)
}

fn price_events(sym: &str, s: &mut Sym, now: DateTime<Utc>, keep: &mut Keep, out: &mut Vec<Event>) {
    let Some(p) = s.print.clone() else { return };
    let Some(last) = p.last else { return };
    let fresh = !pillars::print_stale(p.print_at, now);
    if !fresh {
        return;
    }
    let bar_hi = prior_bar_day_high(s, now);
    let feed_hi = feed_day_high(&p, now);
    match s.mem.high_seen {
        None => {
            let seeded = [Some(last), bar_hi, feed_hi]
                .into_iter()
                .flatten()
                .reduce(f64::max)
                .unwrap_or(last);
            s.mem.high_seen = Some(seeded);
        }
        Some(seen) => {
            let floor_high = bar_hi.map_or(seen, |h| seen.max(h));
            let already_higher_today = feed_hi.is_some_and(|h| h > last + 1e-9);
            let next_high = [Some(floor_high), Some(last), feed_hi]
                .into_iter()
                .flatten()
                .reduce(f64::max)
                .unwrap_or(last);
            s.mem.high_seen = Some(next_high);
            if last > floor_high
                && !already_higher_today
                && cooled(&s.mem, Kind::NewHigh, now, HIGH_EVERY)
            {
                let e = Event {
                    symbol: sym.into(),
                    kind: Kind::NewHigh,
                    price: Some(last),
                    detail: "new high of the day".into(),
                    dedupe: format!("m{}", bucket(now, Duration::minutes(1))),
                    at: now,
                    screen_only: false,
                };
                if keep(&e) {
                    s.mem.last.insert(Kind::NewHigh, now);
                    out.push(e);
                }
            }
        }
    }
    for (kind, (window, line)) in [(Kind::Up10In10, RISE_LONG), (Kind::Up5In5, RISE_SHORT)] {
        if let Some(r) = rise_in(&s.prices, now, window)
            && r >= line
            && cooled(&s.mem, kind, now, window)
        {
            let e = Event {
                symbol: sym.into(),
                kind,
                price: Some(last),
                detail: format!(
                    "+{r:.1}% from the low of the last {} minutes",
                    window.num_minutes()
                ),
                dedupe: format!("b{}", bucket(now, window)),
                at: now,
                screen_only: false,
            };
            if keep(&e) {
                s.mem.last.insert(kind, now);
                out.push(e);
            }
        }
    }
}

pub fn passes_strict_filter(v: &Value, f: &super::engine::AlertFilter) -> bool {
    if f.require_floors && v["below_floor"].as_bool() == Some(true) {
        return false;
    }
    let momo = f.former_momo_loose && v["is_former_momo"].as_bool() == Some(true);
    let eff_up = if momo {
        f.up_min_pct * 0.5
    } else {
        f.up_min_pct
    };
    let eff_rv = if momo {
        f.relvol_min * 0.5
    } else {
        f.relvol_min
    };
    let up_ok = v["change_pct"].as_f64().is_some_and(|chg| chg >= eff_up);
    let px_ok = v["price"]
        .as_f64()
        .is_some_and(|px| px >= f.price_min && px <= f.price_max);
    let rv_ok = v["relvol"].as_f64().is_some_and(|rv| rv >= eff_rv);
    let float_ok = match v["float"]["state"].as_str() {
        Some("manual") | Some("known") | Some("ceiling") | Some("may_be_stale") => {
            v["float"]["shares"]
                .as_f64()
                .is_some_and(|sh| sh <= f.float_max)
        }
        _ => momo,
    };
    let news_ok = v["news"]["state"].as_str() == Some("found");
    if !up_ok {
        return false;
    }
    if f.require_news && !momo && !news_ok {
        return false;
    }
    if momo {
        return px_ok && rv_ok && float_ok;
    }
    let met = [up_ok, px_ok, rv_ok, float_ok, news_ok]
        .into_iter()
        .filter(|&ok| ok)
        .count() as u8;
    met >= f.min_pillars.clamp(1, 5)
}

pub fn snapshot_passes_strict_filter(
    kind: &str,
    snap: &Value,
    f: &super::engine::AlertFilter,
) -> bool {
    if Kind::parse(kind).is_some_and(|k| !k.is_filtered()) {
        return true;
    }
    if snap
        .as_object()
        .is_none_or(|m| m.is_empty() || m.keys().all(|k| k == "screen_only"))
    {
        return true;
    }
    passes_strict_filter(snap, f)
}

impl From<&MinuteBar> for Candle {
    fn from(b: &MinuteBar) -> Self {
        Candle {
            open: b.open,
            high: b.high,
            low: b.low,
            close: b.close,
            volume: b.volume,
        }
    }
}

fn bar_sane(b: &MinuteBar) -> bool {
    b.open.is_finite()
        && b.high.is_finite()
        && b.low.is_finite()
        && b.close.is_finite()
        && b.volume.is_finite()
        && b.low > 0.0
        && b.high >= b.low
        && b.open >= b.low
        && b.open <= b.high
        && b.close >= b.low
        && b.close <= b.high
}

pub fn completed_minute_bars(bars: &[MinuteBar], now: DateTime<Utc>) -> Vec<&MinuteBar> {
    let day_start = calendar::scanner_day_start(now);
    let mut out: Vec<&MinuteBar> = bars
        .iter()
        .filter(|b| b.at >= day_start && b.at + Duration::minutes(1) <= now && bar_sane(b))
        .collect();
    out.sort_by_key(|b| b.at);
    out.dedup_by_key(|b| b.at);
    out
}

pub fn detect_first_pullback(bars: &[MinuteBar], now: DateTime<Utc>) -> Option<(i64, f64, String)> {
    let done = completed_minute_bars(bars, now);
    let last = *done.last()?;
    if now - last.at > PATTERN_STALE {
        return None;
    }
    let run = candles::run(&done, PULLBACK_MAX_BARS)?;
    let peak = done[run.peak];
    let (leg_low, leg_high) = (run.low, peak.high);
    let pb = &done[run.peak + 1..];
    let pb_low = pb.iter().map(|b| b.low).fold(f64::INFINITY, f64::min);
    let dipped = last.close < leg_high
        && pb_low < leg_high
        && (last.close < last.open || last.close < peak.close);
    if !dipped {
        return None;
    }
    if leg_low <= 0.0 || leg_high <= leg_low {
        return None;
    }
    let gain = (leg_high - leg_low) / leg_low * 100.0;
    if gain + 1e-9 < SURGE_MIN_PCT {
        return None;
    }
    let mid = leg_low + PULLBACK_HOLD_RATIO * (leg_high - leg_low);
    if peak.close + 1e-9 < mid || pb.iter().any(|b| b.low + 1e-9 < mid) || last.close + 1e-9 < mid {
        return None;
    }
    let detail = format!(
        "Rule: first 1m pullback after a 10%+ surge holding >=50% of the leg (${leg_low:.2} -> ${leg_high:.2}, +{gain:.1}%; pullback low ${pb_low:.2} >= 50% mark ${mid:.2})"
    );
    Some((peak.at.timestamp(), last.close, detail))
}

pub fn detect_vwap_reclaim(bars: &[MinuteBar], now: DateTime<Utc>) -> Option<(i64, f64, String)> {
    let done = completed_minute_bars(bars, now);
    let n = done.len();
    if n < 3 {
        return None;
    }
    let last = done[n - 1];
    if now - last.at > PATTERN_STALE || last.close <= last.open || last.volume <= 0.0 {
        return None;
    }
    let vwaps = candles::vwaps(&done);
    let last_vwap = vwaps[n - 1]?;
    if last.close <= last_vwap {
        return None;
    }
    let from = candles::under_since(&done, &vwaps)?;
    let mut dip: Option<(f64, f64)> = None;
    for i in (from..n - 1).rev() {
        let (close, vw) = (done[i].close, vwaps[i]?);
        if close < vw && dip.is_none_or(|(c, _)| close < c) {
            dip = Some((close, vw));
        }
    }
    let (dip_close, dip_vwap) = dip?;
    let detail = format!(
        "Rule: 1m close reclaimed above session VWAP after a break below (below close ${dip_close:.2} < VWAP ${dip_vwap:.2}; reclaim ${:.2} > VWAP ${last_vwap:.2})",
        last.close
    );
    Some((last.at.timestamp(), last.close, detail))
}

fn pattern_events(
    sym: &str,
    s: &mut Sym,
    now: DateTime<Utc>,
    keep: &mut Keep,
    out: &mut Vec<Event>,
) {
    let Some(p) = &s.print else { return };
    if p.last.is_none() || pillars::print_stale(p.print_at, now) {
        return;
    }
    let Some(mb) = &s.minute_bars else { return };
    let bars = mb.whole(now);
    let pullback = detect_first_pullback(&bars, now);
    let reclaim = detect_vwap_reclaim(&bars, now);
    if let Some((peak_ts, close, detail)) = pullback
        && !s.mem.pullbacks.contains(&peak_ts)
    {
        let e = Event {
            symbol: sym.into(),
            kind: Kind::FirstPullback,
            price: Some(close),
            detail,
            dedupe: format!("fp:{peak_ts}"),
            at: now,
            screen_only: false,
        };
        if keep(&e) {
            s.mem.pullbacks.insert(peak_ts);
            s.mem.last.insert(Kind::FirstPullback, now);
            out.push(e);
        }
    }
    if let Some((bar_ts, close, detail)) = reclaim
        && cooled(&s.mem, Kind::VwapReclaim, now, RECLAIM_COOL)
        && !s.mem.reclaims.contains(&bar_ts)
    {
        let e = Event {
            symbol: sym.into(),
            kind: Kind::VwapReclaim,
            price: Some(close),
            detail,
            dedupe: format!("vr:{bar_ts}"),
            at: now,
            screen_only: false,
        };
        if keep(&e) {
            s.mem.reclaims.insert(bar_ts);
            s.mem.last.insert(Kind::VwapReclaim, now);
            out.push(e);
        }
    }
}

pub fn evaluate(
    st: &mut State,
    now: DateTime<Utc>,
    excluded: &dyn Fn(&str) -> Option<String>,
    inp: &Inputs,
) -> Vec<Event> {
    evaluate_kept(st, now, &Settings::default(), excluded, inp, &mut |_| true)
}

/// A cooldown or a pattern's mark starts only for an event `keep` takes.
pub fn evaluate_kept(
    st: &mut State,
    now: DateTime<Utc>,
    set: &Settings,
    excluded: &dyn Fn(&str) -> Option<String>,
    inp: &Inputs,
    keep: &mut Keep,
) -> Vec<Event> {
    let mut out = vec![];
    let day = st.day.map(|d| d.to_string()).unwrap_or_default();
    let listed = short_list_for(st, set, None, excluded);
    let past = movers_past(st, set, excluded, &listed);
    let on_list = listed.len();
    for (i, sym) in listed.into_iter().chain(past).enumerate() {
        let Some(s) = st.syms.get_mut(&sym) else {
            continue;
        };
        price_events(&sym, s, now, keep, &mut out);
        pattern_events(&sym, s, now, keep, &mut out);
        if let Some(News::Found {
            headline,
            source,
            at,
            id,
            screen_only,
        }) = &s.news
            && s.mem.news_at.is_none_or(|t| {
                *at > t || (*at == t && s.mem.news_id.as_deref() != Some(id.as_str()))
            })
        {
            let screen_only = *screen_only || store::is_screen_only_source(source);
            let (news_at, news_id) = (*at, id.clone());
            let e = Event {
                symbol: sym.clone(),
                kind: Kind::News,
                price: s.print.as_ref().and_then(|p| p.last),
                detail: format!("{headline} ({source})"),
                dedupe: format!("n{}", id),
                at: now,
                screen_only,
            };
            if keep(&e) {
                s.mem.news_at = Some(news_at);
                s.mem.news_id = Some(news_id);
                out.push(e);
            }
        }
        // A halt look reads the store: past the list, only for a stock with a story.
        let look = (i < on_list || matches!(s.news, Some(News::Found { .. })))
            && s.mem.halts_at.is_none_or(|t| now - t >= HALTS_EVERY);
        if look {
            s.mem.halts_at = Some(now);
        }
        for (id, words, at) in look.then(|| (inp.halts)(&sym)).into_iter().flatten() {
            if !s.mem.halts.contains(&id) {
                let e = Event {
                    symbol: sym.clone(),
                    kind: Kind::Halt,
                    price: s.print.as_ref().and_then(|p| p.last),
                    detail: words,
                    dedupe: format!("h{id}"),
                    at: at.min(now),
                    screen_only: false,
                };
                if keep(&e) {
                    s.mem.halts.insert(id);
                    out.push(e);
                }
            }
        }
        if i < on_list && !s.mem.ran_checked {
            let ran = (inp.ran_before)(&sym);
            s.mem.ran_checked = ran.is_none();
            if let Some((d, pct)) = ran {
                let e = Event {
                    symbol: sym.clone(),
                    kind: Kind::RanBefore,
                    price: s.print.as_ref().and_then(|p| p.last),
                    detail: format!("Ran +{pct:.0}% in one day ({d})"),
                    dedupe: format!("r{day}"),
                    at: now,
                    screen_only: false,
                };
                if keep(&e) {
                    s.mem.ran_checked = true;
                    out.push(e);
                }
            }
        }
    }
    out
}

pub fn hits_of(
    table: &Value,
    st: &mut State,
    now: DateTime<Utc>,
    hidden: &dyn Fn(&Value) -> Option<&'static str>,
) -> Vec<store::Hit> {
    let day = st.day.map(|d| d.to_string()).unwrap_or_default();
    let up_line = table["thresholds"]["up_min_pct"].as_f64();
    let mut out = vec![];
    for r in table["rows"].as_array().into_iter().flatten() {
        let Some(sym) = r["symbol"].as_str() else {
            continue;
        };
        if r["print_stale"] != false || r["price"].as_f64().is_none() {
            continue;
        }
        let met = r["score"]["met"].as_u64().unwrap_or(0) as u8;
        let change = r["change_pct"].as_f64();
        let up = matches!((change, up_line), (Some(c), Some(l)) if c >= l);
        let counts = r["score"]["counts"] != false;
        let is_hit = counts && (met >= 4 || up);
        let every = if is_hit { HIT_EVERY } else { SNAPSHOT_EVERY };
        if st.last_hit.get(sym).is_some_and(|t| now - *t < every) {
            continue;
        }
        st.last_hit.insert(sym.to_string(), now);
        let meets_all = counts
            && r["score"]["group"].as_str() == Some("meets_all")
            && r["score"]["unknown"].as_u64() == Some(0);
        out.push(store::Hit {
            day: day.clone(),
            symbol: sym.into(),
            at: now,
            rank: r["rank"].as_u64().map(|n| n as u32),
            change_pct: change,
            met,
            is_hit,
            shown: r["score"]["shown"].as_str().unwrap_or_default().into(),
            price: r["price"].as_f64(),
            snapshot: json!({
                "at": now,
                "preset": table["preset"],
                "symbol": sym,
                "rank": r["rank"],
                "shown": r["score"]["shown"],
                "met": met,
                "meets_all": meets_all,
                "change_pct": change,
                "price": r["price"],
                "relvol": r["relvol"],
                "relvol_read": r["relvol_read"],
                "five_min_relvol": r["five_min_relvol"],
                "float": r["float"],
                "news": r["news"],
                "missing": r["missing"],
                "price_source": r["price_source"],
                "print_at": r["print_at"],
                "hidden": hidden(r),
            }),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scanner::feed::{Print, Tape};
    use chrono::NaiveDate;
    use engine::calendar;

    fn at(h: u32, m: u32, s: i64) -> DateTime<Utc> {
        calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 7).unwrap(), h, m)
            + Duration::seconds(s)
    }

    fn no_halts(_: &str) -> Vec<(i64, String, DateTime<Utc>)> {
        vec![]
    }
    fn no_ran(_: &str) -> Option<(String, f64)> {
        None
    }
    const NONE: Inputs = Inputs {
        halts: &no_halts,
        ran_before: &no_ran,
    };
    fn nobody(_: &str) -> Option<String> {
        None
    }

    fn put(st: &mut State, now: DateTime<Utc>, price: f64) {
        st.day = Some(NaiveDate::from_ymd_opt(2026, 12, 7).unwrap());
        let s = st.syms.entry("ABCD".into()).or_default();
        s.prices.push((now, price));
        s.print = Some(Print {
            symbol: "ABCD".into(),
            last: Some(price),
            bid: None,
            ask: None,
            prev_close: Some(4.0),
            change_pct: Some(20.0),
            volume: Some(1e6),
            high: None,
            low: None,
            open: None,
            week52_high: None,
            week52_low: None,
            regular_last: None,
            print_at: Some(now),
            realtime: Some(true),
            exchange: None,
            asset_sub_type: None,
            source: "t",
            tape: Tape::Whole,
            read_at: now,
        });
    }

    fn kinds(e: &[Event]) -> Vec<Kind> {
        e.iter().map(|e| e.kind).collect()
    }

    #[test]
    fn the_first_print_and_a_flat_price_say_nothing_and_a_new_high_says_once_a_minute() {
        let mut st = State::default();
        put(&mut st, at(7, 0, 0), 5.0);
        assert!(evaluate(&mut st, at(7, 0, 0), &nobody, &NONE).is_empty());
        put(&mut st, at(7, 0, 10), 5.0);
        assert!(evaluate(&mut st, at(7, 0, 10), &nobody, &NONE).is_empty());
        put(&mut st, at(7, 0, 20), 5.1);
        let e = evaluate(&mut st, at(7, 0, 20), &nobody, &NONE);
        assert_eq!(kinds(&e), vec![Kind::NewHigh]);
        put(&mut st, at(7, 0, 30), 5.2);
        assert!(
            evaluate(&mut st, at(7, 0, 30), &nobody, &NONE).is_empty(),
            "told once a minute"
        );
        put(&mut st, at(7, 1, 30), 5.24);
        assert_eq!(
            kinds(&evaluate(&mut st, at(7, 1, 30), &nobody, &NONE)),
            vec![Kind::NewHigh]
        );
    }

    #[test]
    fn a_rise_of_5_in_5_and_10_in_10_is_told_from_the_low_of_the_window() {
        let mut st = State::default();
        put(&mut st, at(7, 0, 0), 5.00);
        evaluate(&mut st, at(7, 0, 0), &nobody, &NONE);
        put(&mut st, at(7, 3, 0), 5.30);
        let e = evaluate(&mut st, at(7, 3, 0), &nobody, &NONE);
        assert!(kinds(&e).contains(&Kind::Up5In5), "{e:?}");
        assert!(!kinds(&e).contains(&Kind::Up10In10));
        put(&mut st, at(7, 6, 0), 5.60);
        let e = evaluate(&mut st, at(7, 6, 0), &nobody, &NONE);
        assert!(kinds(&e).contains(&Kind::Up10In10), "{e:?}");
        assert!(
            !kinds(&e).contains(&Kind::Up5In5),
            "the 5-minute alert waits its own five minutes: told {e:?}"
        );
    }

    #[test]
    fn a_dropped_crossing_does_not_start_the_cooldown() {
        let mut st = State::default();
        put(&mut st, at(7, 0, 0), 5.00);
        evaluate(&mut st, at(7, 0, 0), &nobody, &NONE);
        put(&mut st, at(7, 3, 0), 5.30);
        let e = evaluate_kept(
            &mut st,
            at(7, 3, 0),
            &Settings::default(),
            &nobody,
            &NONE,
            &mut |_| false,
        );
        assert!(e.is_empty(), "{e:?}");
        let m = &st.syms["ABCD"].mem;
        assert!(!m.last.contains_key(&Kind::Up5In5), "{:?}", m.last);
        assert!(!m.last.contains_key(&Kind::NewHigh), "{:?}", m.last);
    }

    #[test]
    fn the_next_crossing_after_a_dropped_one_alerts_at_once() {
        let mut st = State::default();
        put(&mut st, at(7, 0, 0), 5.00);
        evaluate(&mut st, at(7, 0, 0), &nobody, &NONE);
        put(&mut st, at(7, 3, 0), 5.30);
        assert!(
            evaluate_kept(
                &mut st,
                at(7, 3, 0),
                &Settings::default(),
                &nobody,
                &NONE,
                &mut |_| false
            )
            .is_empty()
        );
        put(&mut st, at(7, 3, 10), 5.35);
        let e = evaluate(&mut st, at(7, 3, 10), &nobody, &NONE);
        assert!(kinds(&e).contains(&Kind::Up5In5), "{e:?}");
        assert!(kinds(&e).contains(&Kind::NewHigh), "{e:?}");
        put(&mut st, at(7, 3, 20), 5.40);
        let e = evaluate(&mut st, at(7, 3, 20), &nobody, &NONE);
        assert!(
            !kinds(&e).contains(&Kind::Up5In5),
            "a kept alert starts its five minutes: {e:?}"
        );
    }

    #[test]
    fn a_dropped_first_pullback_is_told_when_it_is_kept_later() {
        let bars = vec![
            bar(0, 5.00, 5.25, 5.00, 5.22, 40_000.0),
            bar(1, 5.22, 5.55, 5.20, 5.50, 55_000.0),
            bar(2, 5.50, 5.80, 5.48, 5.75, 70_000.0),
            bar(3, 5.75, 5.76, 5.50, 5.56, 25_000.0),
        ];
        let mut st = State::default();
        put(&mut st, at(9, 34, 5), 5.56);
        st.syms.get_mut("ABCD").unwrap().minute_bars = Some(crate::scanner::feed::MinuteBars {
            bars,
            source: "stand-in",
            tape: crate::scanner::feed::Tape::Whole,
            read_at: at(9, 34, 5),
        });
        let mut no_pullback = |e: &Event| e.kind != Kind::FirstPullback;
        let e = evaluate_kept(
            &mut st,
            at(9, 34, 5),
            &Settings::default(),
            &nobody,
            &NONE,
            &mut no_pullback,
        );
        assert!(!kinds(&e).contains(&Kind::FirstPullback), "{e:?}");
        put(&mut st, at(9, 34, 15), 5.56);
        let e = evaluate(&mut st, at(9, 34, 15), &nobody, &NONE);
        assert!(kinds(&e).contains(&Kind::FirstPullback), "{e:?}");
        put(&mut st, at(9, 34, 25), 5.56);
        let e = evaluate(&mut st, at(9, 34, 25), &nobody, &NONE);
        assert!(
            !kinds(&e).contains(&Kind::FirstPullback),
            "told once: {e:?}"
        );
    }

    #[test]
    fn a_candle_read_before_its_minute_ended_is_no_finished_candle() {
        let bars = vec![
            bar(0, 5.00, 5.25, 5.00, 5.22, 40_000.0),
            bar(1, 5.22, 5.55, 5.20, 5.50, 55_000.0),
            bar(2, 5.50, 5.80, 5.48, 5.75, 70_000.0),
            bar(3, 5.75, 5.76, 5.50, 5.56, 25_000.0),
        ];
        let mut st = State::default();
        let mut told = |read_at: DateTime<Utc>, now: DateTime<Utc>| {
            put(&mut st, now, 5.56);
            let s = st.syms.get_mut("ABCD").unwrap();
            s.minute_bars = Some(crate::scanner::feed::MinuteBars {
                bars: bars.clone(),
                source: "stand-in",
                tape: crate::scanner::feed::Tape::Whole,
                read_at,
            });
            kinds(&evaluate(&mut st, now, &nobody, &NONE)).contains(&Kind::FirstPullback)
        };
        assert!(
            !told(at(9, 33, 20), at(9, 34, 5)),
            "20 seconds of the minute"
        );
        assert!(told(at(9, 34, 15), at(9, 34, 15)), "the whole minute");
    }

    #[test]
    fn a_rise_needs_two_prints_in_the_window() {
        let t = at(7, 0, 0);
        assert_eq!(rise_in(&[(t, 5.0)], t, Duration::minutes(5)), None);
        let old = [(t - Duration::minutes(20), 4.0), (t, 5.0)];
        assert_eq!(rise_in(&old, t, Duration::minutes(10)), None);
        let r = rise_in(
            &[(t - Duration::minutes(2), 4.0), (t, 5.0)],
            t,
            Duration::minutes(10),
        );
        assert!((r.unwrap() - 25.0).abs() < 1e-9);
    }

    #[test]
    fn a_stale_print_never_raises_an_alert() {
        let mut st = State::default();
        put(&mut st, at(7, 0, 0), 5.0);
        evaluate(&mut st, at(7, 0, 0), &nobody, &NONE);
        put(&mut st, at(7, 0, 10), 6.0);
        let e = evaluate(&mut st, at(8, 0, 0), &nobody, &NONE);
        assert!(e.is_empty(), "{e:?}");
    }

    #[test]
    fn a_stale_high_does_not_raise_the_bar_for_the_next_fresh_one() {
        let mut st = State::default();
        put(&mut st, at(7, 0, 0), 5.0);
        evaluate(&mut st, at(7, 0, 0), &nobody, &NONE);
        put(&mut st, at(7, 0, 10), 6.0);
        assert!(evaluate(&mut st, at(8, 0, 0), &nobody, &NONE).is_empty());
        put(&mut st, at(8, 0, 30), 5.5);
        let e = evaluate(&mut st, at(8, 0, 30), &nobody, &NONE);
        assert!(kinds(&e).contains(&Kind::NewHigh), "{e:?}");
    }

    #[test]
    fn a_mover_past_the_short_lists_last_place_is_told_its_news_and_its_halt() {
        let mut st = State::default();
        let now = at(7, 0, 0);
        put(&mut st, now, 5.0);
        let print = st.syms["ABCD"].print.clone().unwrap();
        for i in 0..60 {
            let sym = format!("UP{i:02}");
            let s = st.syms.entry(sym.clone()).or_default();
            s.print = Some(Print {
                symbol: sym,
                change_pct: Some(50.0),
                last: Some(6.0),
                ..print.clone()
            });
        }
        let story = |id: &str| {
            Some(News::Found {
                headline: "Sample headline".into(),
                source: "SEC".into(),
                at: at(6, 30, 0),
                id: id.into(),
                screen_only: false,
            })
        };
        st.syms.get_mut("ABCD").unwrap().news = story("10");
        // Not a mover, and a mover under the dollar floor: neither is looked at.
        for (sym, up, volume) in [("CALM", 8.0, 1e6), ("THIN", 20.0, 100.0)] {
            let s = st.syms.entry(sym.into()).or_default();
            s.print = Some(Print {
                symbol: sym.into(),
                change_pct: Some(up),
                last: Some(4.0 * (1.0 + up / 100.0)),
                volume: Some(volume),
                ..print.clone()
            });
            s.news = story(sym);
        }
        let halts = |s: &str| match s {
            "ABCD" | "CALM" | "THIN" => vec![(7_i64, format!("HALT {s}"), at(6, 59, 0))],
            _ => vec![],
        };
        let inp = Inputs {
            halts: &halts,
            ran_before: &no_ran,
        };
        assert!(!short_list_for(&st, &Settings::default(), None, &nobody).contains(&"ABCD".into()));
        let got = evaluate(&mut st, now, &nobody, &inp);
        assert!(got.iter().all(|e| e.symbol == "ABCD"), "{got:?}");
        assert_eq!(kinds(&got), vec![Kind::News, Kind::Halt]);
        assert!(evaluate(&mut st, now + Duration::seconds(40), &nobody, &inp).is_empty());
        let out = |s: &str| (s == "ABCD").then(|| "kept out".to_string());
        st.syms.get_mut("ABCD").unwrap().news = story("11");
        assert!(evaluate(&mut st, now + Duration::seconds(80), &out, &inp).is_empty());
    }

    #[test]
    fn news_halt_and_ran_before_are_each_told_once() {
        let mut st = State::default();
        put(&mut st, at(7, 0, 0), 5.0);
        let at0 = at(6, 30, 0);
        st.syms.get_mut("ABCD").unwrap().news = Some(News::Found {
            headline: "Sample headline".into(),
            source: "SEC".into(),
            at: at0,
            id: "10".into(),
            screen_only: false,
        });
        let halts = |s: &str| {
            if s == "ABCD" {
                vec![(
                    7_i64,
                    "HALT ABCD · reason code T1".to_string(),
                    at(6, 55, 0),
                )]
            } else {
                vec![]
            }
        };
        let ran = |s: &str| (s == "ABCD").then(|| ("2026-08-10".to_string(), 112.0));
        let inp = Inputs {
            halts: &halts,
            ran_before: &ran,
        };
        let e = evaluate(&mut st, at(7, 0, 0), &nobody, &inp);
        let k = kinds(&e);
        assert!(k.contains(&Kind::News) && k.contains(&Kind::Halt) && k.contains(&Kind::RanBefore));
        assert!(e.iter().any(|e| e.detail.contains("+112%")));
        assert!(e.iter().any(|e| e.detail.contains("reason code T1")));
        put(&mut st, at(7, 0, 5), 5.0);
        assert!(evaluate(&mut st, at(7, 0, 5), &nobody, &inp).is_empty());
        st.syms.get_mut("ABCD").unwrap().news = Some(News::Found {
            headline: "Newer".into(),
            source: "SEC".into(),
            at: at(7, 1, 0),
            id: "11".into(),
            screen_only: false,
        });
        let e = evaluate(&mut st, at(7, 1, 0), &nobody, &inp);
        assert_eq!(kinds(&e), vec![Kind::News]);
        assert_ne!(e[0].dedupe, "n10", "a new headline is a new event");
    }

    #[test]
    fn news_halt_and_ran_before_dropped_by_the_filter_are_told_when_next_kept() {
        let mut st = State::default();
        put(&mut st, at(7, 0, 0), 5.0);
        st.syms.get_mut("ABCD").unwrap().news = Some(News::Found {
            headline: "Sample headline".into(),
            source: "SEC".into(),
            at: at(6, 30, 0),
            id: "10".into(),
            screen_only: false,
        });
        let halts = |s: &str| {
            if s == "ABCD" {
                vec![(
                    7_i64,
                    "HALT ABCD · reason code T1".to_string(),
                    at(6, 55, 0),
                )]
            } else {
                vec![]
            }
        };
        let ran = |s: &str| (s == "ABCD").then(|| ("2026-08-10".to_string(), 112.0));
        let inp = Inputs {
            halts: &halts,
            ran_before: &ran,
        };
        assert!(
            evaluate_kept(
                &mut st,
                at(7, 0, 0),
                &Settings::default(),
                &nobody,
                &inp,
                &mut |_| false
            )
            .is_empty()
        );
        let m = &st.syms["ABCD"].mem;
        assert!(m.news_at.is_none() && m.halts.is_empty() && !m.ran_checked);
        let later = at(7, 0, 0) + HALTS_EVERY;
        put(&mut st, later, 5.0);
        let k = kinds(&evaluate(&mut st, later, &nobody, &inp));
        assert!(
            k.contains(&Kind::News) && k.contains(&Kind::Halt) && k.contains(&Kind::RanBefore),
            "{k:?}"
        );
        let none = |_: &str| -> Option<(String, f64)> { None };
        let quiet = Inputs {
            halts: &halts,
            ran_before: &none,
        };
        let mut fresh = State::default();
        put(&mut fresh, at(7, 0, 0), 5.0);
        evaluate_kept(
            &mut fresh,
            at(7, 0, 0),
            &Settings::default(),
            &nobody,
            &quiet,
            &mut |_| false,
        );
        assert!(
            fresh.syms["ABCD"].mem.ran_checked,
            "nothing to tell is looked up once"
        );
    }

    #[test]
    fn two_headlines_in_the_same_second_both_alert() {
        let mut st = State::default();
        put(&mut st, at(7, 0, 0), 5.0);
        let same = at(6, 30, 0);
        let story = |id: &str, headline: &str| {
            Some(News::Found {
                headline: headline.into(),
                source: "SEC".into(),
                at: same,
                id: id.into(),
                screen_only: false,
            })
        };
        st.syms.get_mut("ABCD").unwrap().news = story("1", "First");
        let a = evaluate(&mut st, at(7, 0, 0), &nobody, &NONE);
        assert_eq!(kinds(&a), vec![Kind::News]);
        st.syms.get_mut("ABCD").unwrap().news = story("2", "Second");
        let b = evaluate(&mut st, at(7, 0, 5), &nobody, &NONE);
        assert_eq!(kinds(&b), vec![Kind::News]);
        assert_ne!(a[0].dedupe, b[0].dedupe);
        assert!(evaluate(&mut st, at(7, 0, 10), &nobody, &NONE).is_empty());
    }

    #[test]
    fn a_name_the_checklist_keeps_out_raises_nothing() {
        let mut st = State::default();
        put(&mut st, at(7, 0, 0), 5.0);
        evaluate(&mut st, at(7, 0, 0), &nobody, &NONE);
        put(&mut st, at(7, 0, 30), 6.0);
        let caught = |_: &str| Some("Chinese ADRs".to_string());
        assert!(evaluate(&mut st, at(7, 0, 30), &caught, &NONE).is_empty());
    }

    #[test]
    fn kinds_have_keys_words_and_parse_back() {
        for k in KINDS {
            assert_eq!(Kind::parse(k.key()), Some(k));
            assert!(!k.words().is_empty());
        }
        assert_eq!(Kind::parse("sound"), None);
    }

    #[test]
    fn a_row_outside_the_presets_hours_is_kept_but_never_as_a_hit() {
        let table = |counts: bool| {
            json!({"preset": "A QUALITY", "thresholds": {"up_min_pct": 10.0}, "rows": [
                {"symbol": "AAAA", "rank": 1, "change_pct": 38.0, "price": 6.4, "print_stale": false,
                 "score": {"met": 5, "unknown": 0, "group": "meets_all", "shown": "5 / 5", "counts": counts},
                 "float": {}, "news": {}, "missing": []}]})
        };
        for (h, m, counts) in [(6, 59, false), (7, 0, true), (9, 59, true), (10, 0, false)] {
            let mut st = State {
                day: Some(NaiveDate::from_ymd_opt(2026, 12, 7).unwrap()),
                ..Default::default()
            };
            let got = hits_of(&table(counts), &mut st, at(h, m, 0), &|_| None);
            assert_eq!(got.len(), 1, "{h}:{m}");
            assert_eq!(got[0].is_hit, counts, "{h}:{m}");
            assert_eq!(got[0].snapshot["meets_all"], counts, "{h}:{m}");
        }
    }

    #[test]
    fn rows_with_a_fresh_print_are_kept_hits_every_two_minutes_and_the_rest_every_five() {
        let mut st = State {
            day: Some(NaiveDate::from_ymd_opt(2026, 12, 7).unwrap()),
            ..Default::default()
        };
        let row = |sym: &str, met: u64, chg: f64, group: &str, stale: bool| {
            json!({"symbol": sym, "rank": 1, "change_pct": chg, "price": 6.4, "print_stale": stale,
                   "score": {"met": met, "unknown": 0, "group": group, "shown": format!("{met} / 5")},
                   "float": {"state": "known"}, "news": {"state": "none_found"}, "missing": []})
        };
        let table = json!({"preset": "5 PILLARS", "thresholds": {"up_min_pct": 10.0}, "rows": [
            row("AAAA", 5, 38.0, "meets_all", false),
            row("BBBB", 4, 8.0, "one_short", false),
            row("CCCC", 2, 12.0, "two_or_more", false),
            row("DDDD", 2, 3.0, "two_or_more", false),
            row("EEEE", 5, 40.0, "meets_all", true),
        ]});
        let now = at(7, 0, 0);
        let h = hits_of(&table, &mut st, now, &|_| Some("crash bounce"));
        assert_eq!(h[0].snapshot["hidden"], "crash bounce");
        let got: Vec<(&str, bool)> = h.iter().map(|h| (h.symbol.as_str(), h.is_hit)).collect();
        assert_eq!(
            got,
            vec![
                ("AAAA", true),
                ("BBBB", true),
                ("CCCC", true),
                ("DDDD", false)
            ],
            "a stale print is not kept"
        );
        assert_eq!(h[0].snapshot["meets_all"], true);
        assert_eq!(h[1].snapshot["meets_all"], false);
        assert!(hits_of(&table, &mut st, now + Duration::seconds(60), &|_| None).is_empty());
        let two = hits_of(&table, &mut st, now + Duration::seconds(130), &|_| None);
        assert_eq!(two.len(), 3, "the row that is no hit waits five minutes");
        assert_eq!(
            hits_of(&table, &mut st, now + Duration::seconds(310), &|_| None).len(),
            4
        );
    }

    #[test]
    fn strict_alert_filter_defaults_to_four_of_five_and_respects_require_news() {
        let mut f = crate::scanner::engine::AlertFilter::default();
        assert_eq!(f.min_pillars, 4);
        let good = json!({
            "change_pct": 18.0, "price": 5.0, "relvol": 6.0, "below_floor": false,
            "float": {"state": "known", "shares": 8.0e6},
            "news": {"state": "found"}, "is_former_momo": false,
        });
        assert!(passes_strict_filter(&good, &f));

        // Missing news alone is 4 of 5: passes default, blocked when require_news or min_pillars=5
        let mut no_news = good.clone();
        no_news["news"] = json!({"state": "none_found"});
        assert!(
            passes_strict_filter(&no_news, &f),
            "4 of 5 passes by default"
        );
        let strict_news = crate::scanner::engine::AlertFilter {
            require_news: true,
            ..f.clone()
        };
        assert!(
            !passes_strict_filter(&no_news, &strict_news),
            "require_news blocks"
        );
        let strict_five = crate::scanner::engine::AlertFilter {
            min_pillars: 5,
            ..f.clone()
        };
        assert!(
            !passes_strict_filter(&no_news, &strict_five),
            "5 of 5 blocks"
        );

        // A red loser (-20%) never passes bullish momentum alerts even with the other 4 pillars
        let mut loser = good.clone();
        loser["change_pct"] = json!(-20.0);
        assert!(!passes_strict_filter(&loser, &f));

        // Missing two pillars (no news + high float = 3 of 5): blocked by default
        let only_three = json!({
            "change_pct": 18.0, "price": 5.0, "relvol": 6.0, "below_floor": false,
            "float": {"state": "known", "shares": 40.0e6}, "news": {"state": "none_found"},
        });
        assert!(!passes_strict_filter(&only_three, &f));

        let thin = json!({
            "change_pct": 18.0, "price": 5.0, "relvol": 6.0, "below_floor": true,
            "float": {"state": "known", "shares": 8.0e6}, "news": {"state": "found"},
        });
        assert!(!passes_strict_filter(&thin, &f));

        let momo = json!({
            "change_pct": 6.0, "price": 5.0, "relvol": 3.0, "below_floor": false,
            "float": {"state": "unknown"}, "news": {"state": "none_found"}, "is_former_momo": true,
        });
        assert!(!passes_strict_filter(&momo, &f));
        f.former_momo_loose = true;
        assert!(passes_strict_filter(&momo, &f));

        f.require_news = true;
        assert!(snapshot_passes_strict_filter("new_high", &json!({}), &f));
    }

    #[test]
    fn new_high_never_rings_below_an_earlier_high_of_the_day() {
        let mut s = Sym::default();
        let t0 = chrono::DateTime::parse_from_rfc3339("2026-12-28T15:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let mk_print = |last: f64, high: f64, at: DateTime<Utc>| super::super::feed::Print {
            symbol: "ABCD".into(),
            last: Some(last),
            bid: Some(last - 0.01),
            ask: Some(last + 0.01),
            prev_close: Some(4.0),
            change_pct: Some((last - 4.0) / 4.0 * 100.0),
            volume: Some(500_000.0),
            high: Some(high),
            low: Some(4.1),
            open: Some(4.2),
            week52_high: None,
            week52_low: None,
            regular_last: None,
            realtime: Some(true),
            exchange: None,
            asset_sub_type: None,
            tape: super::super::feed::Tape::Whole,
            print_at: Some(at),
            read_at: at,
            source: "Schwab",
        };
        let mut keep = |_: &Event| true;
        let mut out = vec![];

        // First seen mid-day at 4.80 when earlier day high was already 5.20 -> seeds 5.20, no alert.
        s.print = Some(mk_print(4.80, 5.20, t0));
        price_events("ABCD", &mut s, t0, &mut keep, &mut out);
        assert!(out.is_empty());

        // Bounces to 5.00 (still below 5.20 day high) -> must NOT alert.
        s.print = Some(mk_print(5.00, 5.20, t0 + Duration::seconds(90)));
        price_events(
            "ABCD",
            &mut s,
            t0 + Duration::seconds(90),
            &mut keep,
            &mut out,
        );
        assert!(out.is_empty(), "must not alert below earlier day high");

        // Spiked to 5.40 between polls and pulled back to 5.30 -> already higher today, no alert.
        s.print = Some(mk_print(5.30, 5.40, t0 + Duration::seconds(180)));
        price_events(
            "ABCD",
            &mut s,
            t0 + Duration::seconds(180),
            &mut keep,
            &mut out,
        );
        assert!(
            out.is_empty(),
            "must not alert when feed high is already above last"
        );

        // Real new day high at 5.50 (last == high) -> fires!
        s.print = Some(mk_print(5.50, 5.50, t0 + Duration::seconds(270)));
        price_events(
            "ABCD",
            &mut s,
            t0 + Duration::seconds(270),
            &mut keep,
            &mut out,
        );
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].kind, Kind::NewHigh);
        assert_eq!(out[0].detail, "new high of the day");
    }

    #[test]
    fn strict_filter_hides_momentum_kinds_but_never_position_or_watch_kinds() {
        let f = super::super::engine::AlertFilter::default();
        let bare = json!({"strategy": "me", "held_shares": 10, "notify_only": true});
        for k in KINDS {
            let shown = snapshot_passes_strict_filter(k.key(), &bare, &f);
            let position_or_watch = matches!(
                k.key(),
                "exit_high_vol_red"
                    | "exit_topping_tail"
                    | "exit_vwap_loss"
                    | "offering"
                    | "overnight_band"
                    | "reached"
                    | "all_five"
            );
            assert_eq!(shown, position_or_watch, "{}", k.key());
            assert_eq!(k.is_filtered(), !position_or_watch, "{}", k.key());
        }
    }

    fn bar(m: i64, o: f64, h: f64, l: f64, c: f64, v: f64) -> MinuteBar {
        MinuteBar {
            at: at(9, 30, 0) + Duration::minutes(m),
            open: o,
            high: h,
            low: l,
            close: c,
            volume: v,
        }
    }

    #[test]
    fn first_pullback_fires_on_10pct_surge_holding_half_and_skips_bad_pullbacks() {
        let surge_and_pb = vec![
            bar(0, 5.00, 5.25, 5.00, 5.22, 40_000.0),
            bar(1, 5.22, 5.55, 5.20, 5.50, 55_000.0),
            bar(2, 5.50, 5.80, 5.48, 5.75, 70_000.0),
            bar(3, 5.75, 5.76, 5.50, 5.56, 25_000.0),
        ];
        assert!(detect_first_pullback(&surge_and_pb, at(9, 33, 30)).is_none());
        let (_, px, rule) = detect_first_pullback(&surge_and_pb, at(9, 34, 5)).unwrap();
        assert!((px - 5.56).abs() < 1e-9);
        assert!(
            rule.contains("Rule: first 1m pullback after a 10%+ surge holding >=50% of the leg")
        );
        assert!(rule.contains("$5.00 -> $5.80, +16.0%"));
        assert!(rule.contains("50% mark $5.40"));

        let mut broke_half = surge_and_pb.clone();
        broke_half[3] = bar(3, 5.75, 5.76, 5.35, 5.45, 25_000.0);
        assert!(detect_first_pullback(&broke_half, at(9, 34, 5)).is_none());

        let small_leg = vec![
            bar(0, 5.00, 5.20, 5.00, 5.18, 30_000.0),
            bar(1, 5.18, 5.40, 5.16, 5.38, 35_000.0),
            bar(2, 5.38, 5.38, 5.25, 5.28, 15_000.0),
        ];
        assert!(detect_first_pullback(&small_leg, at(9, 33, 5)).is_none());

        let mut second_pb = surge_and_pb.clone();
        second_pb.push(bar(4, 5.56, 5.90, 5.55, 5.88, 60_000.0));
        second_pb.push(bar(5, 5.88, 5.88, 5.75, 5.78, 20_000.0));
        assert!(detect_first_pullback(&second_pb, at(9, 36, 5)).is_none());

        let mut st = State::default();
        put(&mut st, at(9, 34, 5), 5.56);
        st.syms.get_mut("ABCD").unwrap().minute_bars = Some(crate::scanner::feed::MinuteBars {
            bars: surge_and_pb.clone(),
            source: "stand-in",
            tape: crate::scanner::feed::Tape::Whole,
            read_at: at(9, 34, 5),
        });
        let e1 = evaluate(&mut st, at(9, 34, 5), &nobody, &NONE);
        assert!(kinds(&e1).contains(&Kind::FirstPullback), "{e1:?}");
        let mut two_bar_pb = surge_and_pb;
        two_bar_pb.push(bar(4, 5.56, 5.62, 5.48, 5.52, 18_000.0));
        put(&mut st, at(9, 35, 5), 5.52);
        let mb = st.syms.get_mut("ABCD").unwrap().minute_bars.as_mut();
        let mb = mb.unwrap();
        (mb.bars, mb.read_at) = (two_bar_pb.clone(), at(9, 35, 5));
        let e2 = evaluate(&mut st, at(9, 35, 5), &nobody, &NONE);
        assert!(!kinds(&e2).contains(&Kind::FirstPullback), "{e2:?}");
        let mut next_leg = two_bar_pb;
        next_leg.push(bar(5, 5.52, 6.20, 5.50, 6.15, 90_000.0));
        next_leg.push(bar(6, 6.15, 6.16, 5.95, 6.00, 30_000.0));
        put(&mut st, at(9, 37, 5), 6.00);
        let mb = st.syms.get_mut("ABCD").unwrap().minute_bars.as_mut();
        let mb = mb.unwrap();
        (mb.bars, mb.read_at) = (next_leg, at(9, 37, 5));
        let e3 = evaluate(&mut st, at(9, 37, 5), &nobody, &NONE);
        assert!(kinds(&e3).contains(&Kind::FirstPullback), "{e3:?}");
    }

    #[test]
    fn vwap_reclaim_fires_after_break_below_session_vwap_and_says_the_rule() {
        let bars = vec![
            bar(0, 5.00, 5.35, 5.00, 5.30, 50_000.0),
            bar(1, 5.30, 5.30, 5.00, 5.05, 40_000.0),
            bar(2, 5.05, 5.14, 5.02, 5.10, 30_000.0),
            bar(3, 5.10, 5.36, 5.09, 5.32, 65_000.0),
        ];
        assert!(detect_vwap_reclaim(&bars[..3], at(9, 33, 5)).is_none());
        let (_, px, rule) = detect_vwap_reclaim(&bars, at(9, 34, 5)).unwrap();
        assert!((px - 5.32).abs() < 1e-9);
        assert!(rule.contains("Rule: 1m close reclaimed above session VWAP after a break below"));
        assert!(rule.contains("reclaim $5.32 > VWAP $"));

        let mut red_above = bars.clone();
        red_above[3] = bar(3, 5.40, 5.42, 5.20, 5.25, 65_000.0);
        assert!(detect_vwap_reclaim(&red_above, at(9, 34, 5)).is_none());

        let never_above = vec![
            bar(0, 5.40, 5.40, 5.00, 5.05, 50_000.0),
            bar(1, 5.05, 5.12, 5.00, 5.08, 40_000.0),
            bar(2, 5.08, 5.35, 5.08, 5.32, 60_000.0),
        ];
        assert!(detect_vwap_reclaim(&never_above, at(9, 33, 5)).is_none());

        let mut st = State::default();
        put(&mut st, at(9, 34, 5), 5.32);
        st.syms.get_mut("ABCD").unwrap().minute_bars = Some(crate::scanner::feed::MinuteBars {
            bars: bars.clone(),
            source: "stand-in",
            tape: crate::scanner::feed::Tape::Whole,
            read_at: at(9, 34, 5),
        });
        let e1 = evaluate(&mut st, at(9, 34, 5), &nobody, &NONE);
        let vr = e1.iter().find(|e| e.kind == Kind::VwapReclaim).unwrap();
        assert!(
            vr.detail
                .contains("Rule: 1m close reclaimed above session VWAP")
        );
        let mut cont = bars;
        cont.push(bar(4, 5.32, 5.50, 5.30, 5.46, 50_000.0));
        put(&mut st, at(9, 35, 5), 5.46);
        st.syms
            .get_mut("ABCD")
            .unwrap()
            .minute_bars
            .as_mut()
            .unwrap()
            .bars = cont;
        let e2 = evaluate(&mut st, at(9, 35, 5), &nobody, &NONE);
        assert!(!kinds(&e2).contains(&Kind::VwapReclaim), "{e2:?}");
    }
}
