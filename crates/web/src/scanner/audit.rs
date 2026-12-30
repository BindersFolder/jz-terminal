use std::collections::BTreeMap;

use alerts::Messenger;
use axum::Json;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use chrono::{DateTime, Duration, NaiveDate, Timelike, Utc};
use engine::{OrderPort, calendar};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Answer, ApiError, App, Inner};

pub const DEFAULT_DAYS: i64 = 90;
pub const MAX_DAYS: i64 = 400;
pub const MIN_SAMPLE_TOTAL: usize = 30;
pub const MIN_FORM_DECILES: usize = 10;
pub const MIN_PER_DECILE: usize = 5;
pub const BAR_MINUTES: i64 = 5;
const EARLY_5M: i64 = 1;
const LATE_5M: i64 = 2;
const EARLY_30M: i64 = 5;
const LATE_30M: i64 = 5;

fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

struct Obs {
    day: String,
    symbol: String,
    relvol: Option<f64>,
    change_pct: Option<f64>,
    ret_5m: Option<f64>,
    ret_30m: Option<f64>,
    ret_close: Option<f64>,
}

type DayOf = (String, String);

/// One stored bar: when it starts, and its close.
type Close = (DateTime<Utc>, f64);

/// The audit's part of the stored rows: each symbol's first priced hit of a day, and that day's bars.
#[derive(Default)]
struct Reads {
    first: BTreeMap<DayOf, store::AuditHitRow>,
    bars: BTreeMap<DayOf, Vec<Close>>,
    bars_rows: usize,
}

impl Reads {
    fn hit(&mut self, h: store::AuditHitRow) {
        if !h.is_hit || !h.price.is_some_and(|p| p.is_finite() && p > 0.0) {
            return;
        }
        let key = (h.day.clone(), h.symbol.clone());
        if self.first.get(&key).is_none_or(|cur| cur.at > h.at) {
            self.first.insert(key, h);
        }
    }

    fn bar(&mut self, b: store::ScannerBar) {
        let list = self.bars.entry((b.day, b.symbol)).or_default();
        list.push((b.at, b.close));
    }
}

fn bar_return_near(
    bars: &[Close],
    entry_price: f64,
    hit_at: DateTime<Utc>,
    horizon_min: i64,
    early_min: i64,
    late_min: i64,
) -> Option<f64> {
    let bar_len = Duration::minutes(BAR_MINUTES);
    let target = hit_at + Duration::minutes(horizon_min);
    let min_end = target - Duration::minutes(early_min);
    let max_end = target + Duration::minutes(late_min);
    bars.iter()
        .filter_map(|&(at, close)| {
            let end = at + bar_len;
            if end > hit_at && end >= min_end && end <= max_end && close.is_finite() && close > 0.0
            {
                let dist = (end - target).num_seconds().abs();
                Some((dist, end, close))
            } else {
                None
            }
        })
        .min_by_key(|(dist, end, _)| (*dist, *end))
        .map(|(_, _, close)| (close - entry_price) / entry_price * 100.0)
}

fn close_return(
    bars: &[Close],
    daily_close: Option<f64>,
    day: &str,
    at: DateTime<Utc>,
    now: DateTime<Utc>,
    entry_price: f64,
) -> Option<f64> {
    let d = NaiveDate::parse_from_str(day, "%Y-%m-%d").ok()?;
    let ct = calendar::close_time(d);
    let close_utc = calendar::ny_time(d, ct.hour(), ct.minute());
    if at >= close_utc || now < close_utc {
        return None;
    }
    let last_start = close_utc - Duration::minutes(BAR_MINUTES);
    let bar_close = bars
        .iter()
        .find(|(at, close)| *at == last_start && close.is_finite() && *close > 0.0)
        .map(|(_, close)| *close);
    let px = bar_close.or_else(|| daily_close.filter(|p| p.is_finite() && *p > 0.0))?;
    Some((px - entry_price) / entry_price * 100.0)
}

fn horizon_stats(vals: &[f64]) -> Value {
    if vals.is_empty() {
        return json!({
            "n": 0,
            "mean_pct": Value::Null,
            "median_pct": Value::Null,
            "win_pct": Value::Null,
            "small": true,
        });
    }
    let mean = vals.iter().sum::<f64>() / vals.len() as f64;
    let mut sorted = vals.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let n = sorted.len();
    let median = if n % 2 == 1 {
        sorted[n / 2]
    } else {
        (sorted[n / 2 - 1] + sorted[n / 2]) / 2.0
    };
    let wins = vals.iter().filter(|x| **x > 0.0).count();
    let win_pct = wins as f64 / n as f64 * 100.0;
    json!({
        "n": n,
        "mean_pct": round2(mean),
        "median_pct": round2(median),
        "win_pct": round1(win_pct),
        "small": n < MIN_PER_DECILE,
    })
}

fn collect_obs(
    mut reads: Reads,
    daily_closes: &BTreeMap<(String, String), f64>,
    now: DateTime<Utc>,
) -> Vec<Obs> {
    for list in reads.bars.values_mut() {
        list.sort_by_key(|(at, _)| *at);
    }

    reads
        .first
        .into_iter()
        .filter_map(|(day_of, h)| {
            let entry_price = h.price.filter(|p| p.is_finite() && *p > 0.0)?;
            let key = (h.symbol.clone(), h.day.clone());
            let bl = reads.bars.get(&day_of).map_or(&[][..], Vec::as_slice);
            let relvol = h.snapshot["relvol"]
                .as_f64()
                .filter(|x| x.is_finite() && *x >= 0.0);
            let change_pct = h
                .change_pct
                .or_else(|| h.snapshot["change_pct"].as_f64())
                .filter(|x| x.is_finite());
            let ret_5m = bar_return_near(bl, entry_price, h.at, 5, EARLY_5M, LATE_5M);
            let ret_30m = bar_return_near(bl, entry_price, h.at, 30, EARLY_30M, LATE_30M);
            let ret_close = close_return(
                bl,
                daily_closes.get(&key).copied(),
                &h.day,
                h.at,
                now,
                entry_price,
            );
            Some(Obs {
                day: h.day.clone(),
                symbol: h.symbol.clone(),
                relvol,
                change_pct,
                ret_5m,
                ret_30m,
                ret_close,
            })
        })
        .collect()
}

fn summarize_bucket(items: &[(f64, &Obs)]) -> (Value, Value, Value) {
    let r5: Vec<f64> = items.iter().filter_map(|(_, o)| o.ret_5m).collect();
    let r30: Vec<f64> = items.iter().filter_map(|(_, o)| o.ret_30m).collect();
    let rc: Vec<f64> = items.iter().filter_map(|(_, o)| o.ret_close).collect();
    (horizon_stats(&r5), horizon_stats(&r30), horizon_stats(&rc))
}

fn metric_report(
    obs: &[Obs],
    key: &'static str,
    label: &'static str,
    extract: fn(&Obs) -> Option<f64>,
) -> Value {
    let mut ranked: Vec<(f64, &Obs)> = obs
        .iter()
        .filter_map(|o| extract(o).filter(|v| v.is_finite()).map(|v| (v, o)))
        .collect();
    ranked.sort_by(|a, b| {
        a.0.total_cmp(&b.0)
            .then_with(|| a.1.day.cmp(&b.1.day))
            .then_with(|| a.1.symbol.cmp(&b.1.symbol))
    });
    let n_total = ranked.len();
    let n_5m = ranked.iter().filter(|(_, o)| o.ret_5m.is_some()).count();
    let n_30m = ranked.iter().filter(|(_, o)| o.ret_30m.is_some()).count();
    let n_close = ranked.iter().filter(|(_, o)| o.ret_close.is_some()).count();
    let n_any_return = ranked
        .iter()
        .filter(|(_, o)| o.ret_5m.is_some() || o.ret_30m.is_some() || o.ret_close.is_some())
        .count();

    let (o5, o30, oc) = summarize_bucket(&ranked);
    let overall = json!({
        "hits": n_total,
        "with_bars": n_any_return,
        "ret_5m": o5,
        "ret_30m": o30,
        "ret_close": oc,
    });

    let mut deciles = vec![];
    let mut thin_deciles = false;
    if n_total >= MIN_FORM_DECILES {
        let mut buckets: Vec<Vec<(f64, &Obs)>> = vec![Vec::new(); 10];
        for (i, item) in ranked.iter().enumerate() {
            let b = (i * 10) / n_total;
            buckets[b.min(9)].push(*item);
        }
        for (idx, b) in buckets.iter().enumerate() {
            let min_val = b.first().map(|x| round2(x.0));
            let max_val = b.last().map(|x| round2(x.0));
            let (s5, s30, sc) = summarize_bucket(b);
            let any_ret = b
                .iter()
                .filter(|(_, o)| o.ret_5m.is_some() || o.ret_30m.is_some() || o.ret_close.is_some())
                .count();
            if any_ret < MIN_PER_DECILE {
                thin_deciles = true;
            }
            deciles.push(json!({
                "decile": idx + 1,
                "label": format!("D{}", idx + 1),
                "min_val": min_val,
                "max_val": max_val,
                "hits": b.len(),
                "with_bars": any_ret,
                "ret_5m": s5,
                "ret_30m": s30,
                "ret_close": sc,
            }));
        }
    }

    let sample_too_small = n_any_return < MIN_SAMPLE_TOTAL || n_total < MIN_FORM_DECILES;
    let sample_warning = if n_total == 0 {
        json!(
            "No past scan hits with this number stored yet. Leave the scanner on to collect history; at least 30 hits with stored bars are needed for a decile read."
        )
    } else if n_any_return == 0 {
        json!(format!(
            "Sample too small: {n_total} past scan hits found, but 0 have stored later bars yet (need at least {MIN_SAMPLE_TOTAL} with stored bars)."
        ))
    } else if sample_too_small {
        json!(format!(
            "Sample too small: {n_any_return} of {n_total} hits have stored later bars (need at least {MIN_SAMPLE_TOTAL} across 10 deciles before trusting the spread)."
        ))
    } else if thin_deciles {
        json!(format!(
            "Some deciles have fewer than {MIN_PER_DECILE} hits with stored bars; read thin cells with caution."
        ))
    } else {
        Value::Null
    };

    let top_vs_bottom = if !sample_too_small && deciles.len() == 10 {
        let diff = |field: &str| -> Value {
            match (
                deciles[9][field]["mean_pct"].as_f64(),
                deciles[0][field]["mean_pct"].as_f64(),
            ) {
                (Some(top), Some(bot)) => json!(round2(top - bot)),
                _ => Value::Null,
            }
        };
        json!({
            "ret_5m_pct": diff("ret_5m"),
            "ret_30m_pct": diff("ret_30m"),
            "ret_close_pct": diff("ret_close"),
        })
    } else {
        Value::Null
    };

    json!({
        "metric": key,
        "label": label,
        "n_total": n_total,
        "n_with_bars": n_any_return,
        "n_5m": n_5m,
        "n_30m": n_30m,
        "n_close": n_close,
        "min_sample": MIN_SAMPLE_TOTAL,
        "min_per_decile": MIN_PER_DECILE,
        "sample_too_small": sample_too_small,
        "sample_warning": sample_warning,
        "overall": overall,
        "top_vs_bottom": top_vs_bottom,
        "deciles": deciles,
    })
}

fn compute(
    reads: Reads,
    daily_closes: &BTreeMap<(String, String), f64>,
    as_of_day: NaiveDate,
    now: DateTime<Utc>,
    days: i64,
) -> Value {
    let bars_rows = reads.bars_rows;
    let obs = collect_obs(reads, daily_closes, now);
    let relvol = metric_report(&obs, "relvol", "Relative volume", |o| o.relvol);
    let change_pct = metric_report(&obs, "change_pct", "% up", |o| o.change_pct);
    json!({
        "as_of_day": as_of_day.to_string(),
        "days": days,
        "unique_hits": obs.len(),
        "bars_rows": bars_rows,
        "min_sample": MIN_SAMPLE_TOTAL,
        "min_per_decile": MIN_PER_DECILE,
        "metrics": {
            "relvol": relvol,
            "change_pct": change_pct,
        },
        "note": "Each symbol is taken once per day at its first hit with a live price; later returns come only from stored 5-minute bars that end after the hit (+5 min within 1 early / 2 late, +30 min within 5 either way) and from a finished session's close.",
        "src": "tables scanner_hits, scanner_bars, bars (read only)",
    })
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    pub(crate) fn scanner_audit_json(&self, days: i64) -> Result<Value, String> {
        let days = days.clamp(1, MAX_DAYS);
        let today = calendar::scanner_day(self.host.now());
        let since = (today - Duration::days(days - 1)).to_string();
        let mut reads = Reads::default();
        self.store()
            .scanner_hits_since(&since, |h| reads.hit(h))
            .map_err(|e| e.to_string())?;
        let tomorrow = (today + Duration::days(1)).to_string();
        self.store()
            .scanner_bars_for_prior_hit_days(&since, &tomorrow, |b| reads.bar(b))
            .map_err(|e| e.to_string())?;
        reads.bars_rows = self
            .store()
            .scanner_bars_count(&since)
            .map_err(|e| e.to_string())?;
        let closes = self
            .store()
            .daily_closes_since(&since)
            .map_err(|e| e.to_string())?;
        Ok(compute(reads, &closes, today, self.host.now(), days))
    }
}

#[derive(Deserialize)]
pub struct AuditQ {
    #[serde(default)]
    days: Option<i64>,
}

pub async fn report<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<AuditQ>,
) -> Answer {
    app.require(&headers)?;
    let days = q.days.unwrap_or(DEFAULT_DAYS);
    if !(1..=MAX_DAYS).contains(&days) {
        return Err(ApiError::bad(format!("days: 1 to {MAX_DAYS}")));
    }
    let out = app.scanner_audit_json(days).map_err(ApiError::bad)?;
    Ok(Json(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compute(
        hits: &[store::AuditHitRow],
        bars: &[store::ScannerBar],
        daily_closes: &BTreeMap<(String, String), f64>,
        as_of_day: NaiveDate,
        now: DateTime<Utc>,
        days: i64,
    ) -> Value {
        let mut reads = Reads {
            bars_rows: bars.len(),
            ..Default::default()
        };
        hits.iter().cloned().for_each(|h| reads.hit(h));
        bars.iter().cloned().for_each(|b| reads.bar(b));
        super::compute(reads, daily_closes, as_of_day, now, days)
    }

    fn ny(day: &str, h: u32, m: u32) -> DateTime<Utc> {
        let d = NaiveDate::parse_from_str(day, "%Y-%m-%d").unwrap();
        calendar::ny_time(d, h, m)
    }

    fn after_close() -> DateTime<Utc> {
        ny("2026-12-07", 20, 0)
    }

    fn mk_bar(sym: &str, day: &str, h: u32, m: u32, close: f64) -> store::ScannerBar {
        store::ScannerBar {
            symbol: sym.into(),
            day: day.into(),
            at: ny(day, h, m),
            open: close,
            high: close,
            low: close,
            close,
            volume: 10_000.0,
        }
    }

    #[test]
    fn empty_and_small_samples_warn_plainly() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
        let empty = compute(&[], &[], &BTreeMap::new(), today, after_close(), 90);
        let rv = &empty["metrics"]["relvol"];
        assert_eq!(rv["sample_too_small"], true);
        assert_eq!(rv["n_total"], 0);
        assert!(rv["deciles"].as_array().unwrap().is_empty());
        assert!(
            rv["sample_warning"]
                .as_str()
                .unwrap()
                .contains("No past scan hits")
        );

        let hits: Vec<_> = (0..6)
            .map(|i| store::AuditHitRow {
                day: "2026-12-04".into(),
                symbol: format!("S{i}"),
                at: ny("2026-12-04", 9, 30),
                change_pct: Some(15.0 + i as f64),
                price: Some(5.0),
                is_hit: true,
                snapshot: json!({"relvol": 4.0 + i as f64}),
            })
            .collect();
        let small = compute(&hits, &[], &BTreeMap::new(), today, after_close(), 90);
        let rv = &small["metrics"]["relvol"];
        assert_eq!(rv["sample_too_small"], true);
        assert_eq!(rv["n_total"], 6);
        assert_eq!(rv["n_with_bars"], 0);
        assert!(rv["top_vs_bottom"].is_null());
        assert!(
            rv["sample_warning"]
                .as_str()
                .unwrap()
                .contains("Sample too small")
        );
    }

    #[test]
    fn near_miss_snapshots_are_not_counted_or_chosen_as_earliest() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
        let day = "2026-12-04";
        let row = |sym: &str, h: u32, m: u32, price: f64, is_hit: bool| store::AuditHitRow {
            day: day.into(),
            symbol: sym.into(),
            at: ny(day, h, m),
            change_pct: Some(20.0),
            price: Some(price),
            is_hit,
            snapshot: json!({"relvol": 5.0}),
        };
        let hits = vec![
            row("MIX", 9, 30, 10.0, false),
            row("MIX", 10, 0, 20.0, true),
            row("ONLYNEAR", 9, 45, 10.0, false),
        ];
        let bars = vec![mk_bar("MIX", day, 10, 0, 22.0)];
        let out = compute(&hits, &bars, &BTreeMap::new(), today, after_close(), 90);
        assert_eq!(out["unique_hits"], 1);
        let rv = &out["metrics"]["relvol"];
        assert_eq!(rv["n_total"], 1);
        assert_eq!(rv["overall"]["ret_5m"]["mean_pct"], 10.0);
    }

    fn one_hit(at: DateTime<Utc>) -> Vec<store::AuditHitRow> {
        vec![store::AuditHitRow {
            day: "2026-12-04".into(),
            symbol: "X".into(),
            at,
            change_pct: Some(20.0),
            price: Some(10.0),
            is_hit: true,
            snapshot: json!({"relvol": 5.0}),
        }]
    }

    fn rets(out: &Value) -> (Value, Value, Value) {
        let o = &out["metrics"]["relvol"]["overall"];
        (
            o["ret_5m"]["mean_pct"].clone(),
            o["ret_30m"]["mean_pct"].clone(),
            o["ret_close"]["mean_pct"].clone(),
        )
    }

    #[test]
    fn bars_that_end_before_the_hit_are_never_used() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
        let day = "2026-12-04";
        let bars = vec![mk_bar("X", day, 15, 50, 12.0)];
        let out = compute(
            &one_hit(ny(day, 15, 56)),
            &bars,
            &BTreeMap::new(),
            today,
            after_close(),
            90,
        );
        let (r5, r30, rc) = rets(&out);
        assert!(r5.is_null() && r30.is_null() && rc.is_null());
    }

    #[test]
    fn late_bars_beyond_tolerance_are_left_out() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
        let day = "2026-12-04";
        let bars = vec![
            mk_bar("X", day, 10, 5, 11.0),
            mk_bar("X", day, 10, 35, 12.0),
        ];
        let out = compute(
            &one_hit(ny(day, 10, 0)),
            &bars,
            &BTreeMap::new(),
            today,
            after_close(),
            90,
        );
        let (r5, r30, _) = rets(&out);
        assert!(r5.is_null() && r30.is_null());
        let bars = vec![
            mk_bar("X", day, 10, 2, 11.0),
            mk_bar("X", day, 10, 30, 12.0),
        ];
        let out = compute(
            &one_hit(ny(day, 10, 0)),
            &bars,
            &BTreeMap::new(),
            today,
            after_close(),
            90,
        );
        let (r5, r30, _) = rets(&out);
        assert_eq!(r5, 10.0);
        assert_eq!(r30, 20.0);
    }

    #[test]
    fn close_return_needs_a_finished_session_and_its_last_bar() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
        let day = "2026-12-04";
        let hit = one_hit(ny(day, 10, 0));
        let mut daily = BTreeMap::new();
        daily.insert(("X".to_string(), day.to_string()), 13.0);
        let bars = vec![mk_bar("X", day, 15, 50, 12.0)];
        let out = compute(&hit, &bars, &daily, today, after_close(), 90);
        assert_eq!(rets(&out).2, 30.0);
        let out = compute(&hit, &bars, &daily, today, ny(day, 15, 0), 90);
        assert!(rets(&out).2.is_null());
        let bars = vec![mk_bar("X", day, 15, 55, 12.0)];
        let out = compute(&hit, &bars, &daily, today, after_close(), 90);
        assert_eq!(rets(&out).2, 20.0);
    }

    #[test]
    fn full_sample_computes_decile_forward_returns_dedups_and_blocks_after_hours_close() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
        let mut hits = vec![];
        let mut bars = vec![];
        let mut daily = BTreeMap::new();
        for i in 0..40 {
            let sym = format!("T{i:02}");
            let day = "2026-12-04";
            let rv = (i + 1) as f64;
            let chg = 10.0 + (i as f64) * 2.0;
            hits.push(store::AuditHitRow {
                day: day.into(),
                symbol: sym.clone(),
                at: ny(day, 10, 0),
                change_pct: Some(999.0),
                price: Some(99.0),
                is_hit: true,
                snapshot: json!({"relvol": 999.0}),
            });
            hits.push(store::AuditHitRow {
                day: day.into(),
                symbol: sym.clone(),
                at: ny(day, 9, 30),
                change_pct: Some(chg),
                price: Some(10.0),
                is_hit: true,
                snapshot: json!({"relvol": rv}),
            });
            let d_idx = i / 4;
            let r5 = -2.0 + (d_idx as f64) * 0.6;
            let r30 = -4.0 + (d_idx as f64) * 1.2;
            let rc = -5.0 + (d_idx as f64) * 2.0;
            bars.push(mk_bar(&sym, day, 9, 30, 10.0 * (1.0 + r5 / 100.0)));
            bars.push(mk_bar(&sym, day, 9, 55, 10.0 * (1.0 + r30 / 100.0)));
            if i % 2 == 0 {
                bars.push(mk_bar(&sym, day, 15, 55, 10.0 * (1.0 + rc / 100.0)));
            } else {
                daily.insert((sym, day.into()), 10.0 * (1.0 + rc / 100.0));
            }
        }
        hits.push(store::AuditHitRow {
            day: "2026-12-04".into(),
            symbol: "AH01".into(),
            at: ny("2026-12-04", 16, 15),
            change_pct: Some(50.0),
            price: Some(10.0),
            is_hit: true,
            snapshot: json!({"relvol": 5.0}),
        });
        daily.insert(("AH01".into(), "2026-12-04".into()), 15.0);

        let out = compute(&hits, &bars, &daily, today, after_close(), 90);
        assert_eq!(out["unique_hits"], 41);
        let rv = &out["metrics"]["relvol"];
        assert_eq!(rv["sample_too_small"], false);
        assert_eq!(rv["n_total"], 41);
        assert_eq!(rv["n_close"], 40, "AH01 excluded from close return");
        let deciles = rv["deciles"].as_array().unwrap();
        assert_eq!(deciles.len(), 10);
        assert_eq!(deciles[0]["ret_5m"]["mean_pct"], -2.0);
        assert_eq!(deciles[9]["ret_close"]["mean_pct"], 13.0);
        assert!(rv["top_vs_bottom"]["ret_close_pct"].as_f64().unwrap() > 10.0);
    }
}
