use chrono::{DateTime, Utc};
use serde_json::{Value, json};

use super::alerts::Event;
use super::feed::{LatestHeadline, News, NewsSnapshot};
use super::pillars::Pillar;

pub fn is_screen_only_source(source: &str) -> bool {
    store::is_screen_only_source(source)
}

pub trait ScreenOnly {
    fn is_screen_only(&self) -> bool;
}

impl ScreenOnly for store::NewsRow {
    fn is_screen_only(&self) -> bool {
        is_screen_only_source(&self.source)
    }
}

impl ScreenOnly for LatestHeadline {
    fn is_screen_only(&self) -> bool {
        LatestHeadline::is_screen_only(self)
    }
}

impl ScreenOnly for News {
    fn is_screen_only(&self) -> bool {
        News::is_screen_only(self)
    }
}

impl ScreenOnly for Event {
    fn is_screen_only(&self) -> bool {
        self.screen_only
    }
}

impl ScreenOnly for store::NewAlert {
    fn is_screen_only(&self) -> bool {
        self.screen_only
            || self.snapshot["screen_only"].as_bool() == Some(true)
            || self.snapshot["source"]
                .as_str()
                .is_some_and(is_screen_only_source)
            || (self.kind == "news"
                && (self.snapshot["news"]["screen_only"].as_bool() == Some(true)
                    || self.snapshot["news"]["source"]
                        .as_str()
                        .is_some_and(is_screen_only_source)))
    }
}

impl ScreenOnly for store::AlertRow {
    fn is_screen_only(&self) -> bool {
        self.screen_only
            || self.snapshot["screen_only"].as_bool() == Some(true)
            || self.snapshot["source"]
                .as_str()
                .is_some_and(is_screen_only_source)
            || (self.kind == "news"
                && (self.snapshot["news"]["screen_only"].as_bool() == Some(true)
                    || self.snapshot["news"]["source"]
                        .as_str()
                        .is_some_and(is_screen_only_source)))
    }
}

pub fn json_news_is_screen_only(v: &Value) -> bool {
    v["screen_only"].as_bool() == Some(true)
        || v["source"].as_str().is_some_and(is_screen_only_source)
}

pub fn sanitize_alert_snapshot_for_non_screen(
    snap: &Value,
    non_screen_news: impl FnOnce() -> News,
) -> Value {
    if !json_news_is_screen_only(&snap["news"]) {
        return snap.clone();
    }
    let mut clean = snap.clone();
    clean["news"] = json!(non_screen_news());
    clean
}

fn recompute_news_pillar_fields(out: &mut Value, old_state: Option<&str>, new_news: &News) {
    let was_pass = old_state == Some("found");
    let now_pass = matches!(new_news, News::Found { .. });
    if was_pass == now_pass
        && (old_state == Some("not_checked")) == matches!(new_news, News::NotChecked { .. })
    {
        return;
    }
    let catalyst = Pillar::News.words();
    let mut missing: Vec<String> = out["missing"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .filter(|m| m != catalyst)
                .collect()
        })
        .unwrap_or_default();
    if !now_pass {
        missing.push(catalyst.to_string());
    }
    out["missing"] = json!(missing);

    if let Some(score) = out.get_mut("score").and_then(Value::as_object_mut) {
        let old_met = score.get("met").and_then(Value::as_u64).unwrap_or(0) as i64;
        let delta = i64::from(now_pass) - i64::from(was_pass);
        let met = (old_met + delta).clamp(0, 5) as u64;
        let old_unk = score.get("unknown").and_then(Value::as_u64).unwrap_or(0) as i64;
        let unk_delta = i64::from(matches!(new_news, News::NotChecked { .. }))
            - i64::from(old_state == Some("not_checked"));
        let unknown = (old_unk + unk_delta).max(0) as u64;
        let group = match met {
            5 => "meets_all",
            4 => "one_short",
            _ => "two_or_more",
        };
        let shown = format!("{met} / 5{}", if unknown > 0 { " ?" } else { "" });
        score.insert("met".into(), json!(met));
        score.insert("unknown".into(), json!(unknown));
        score.insert("group".into(), json!(group));
        score.insert("shown".into(), json!(shown));
    }
}

pub fn sanitize_scanner_row_for_non_screen(
    r: &Value,
    now: DateTime<Utc>,
    non_screen_news_for: &dyn Fn(&str) -> (News, NewsSnapshot),
) -> Value {
    if !json_news_is_screen_only(&r["news"]) && !json_news_is_screen_only(&r["news_lane"]) {
        return r.clone();
    }
    let sym = r["symbol"].as_str().unwrap_or("");
    let (n, snap) = non_screen_news_for(sym);
    let lane = super::view::news_lane(&n, snap.latest.as_ref(), now);
    let old_state = r["news"]["state"].as_str();
    let mut out = r.clone();
    out["news"] = json!(n);
    out["news_lane"] = lane;
    out["catalyst"] = super::view::catalyst(&out["news"], snap.latest.as_ref());
    recompute_news_pillar_fields(&mut out, old_state, &n);
    if out["down_move"].is_object() {
        let no_fresh_news = out["news_lane"]["lane"].as_str() != Some("fresh")
            && out["news"]["state"].as_str() != Some("found");
        out["down_move"]["no_fresh_news"] = json!(no_fresh_news);
        out["note"] = json!(super::view::reversal_lane_note(&out));
    }
    out
}

pub fn sanitize_trade_log_row_for_non_screen(
    mut row: Value,
    non_screen_stored: &[store::NewsRow],
    news_hours: u32,
) -> Value {
    if !row["scan_at_entry"].is_object() || !json_news_is_screen_only(&row["scan_at_entry"]["news"])
    {
        return row;
    }
    let ref_at = row["scan_at_entry"]["at"]
        .as_str()
        .or_else(|| row["entry_at"].as_str())
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|t| t.with_timezone(&Utc))
        .unwrap_or_else(Utc::now);
    let since = super::sources::news_since(ref_at, news_hours);
    let clean_news = super::sources::news_of(non_screen_stored, since);
    let was_pass = row["scan_at_entry"]["news"]["state"].as_str() == Some("found");
    let now_pass = matches!(clean_news, News::Found { .. });
    let scan = &mut row["scan_at_entry"];
    scan["news"] = json!(clean_news);
    if was_pass && !now_pass {
        let old_met = scan["met"].as_u64().unwrap_or(0);
        let met = old_met.saturating_sub(1);
        let had_q = scan["shown"]
            .as_str()
            .is_some_and(|s| s.trim_end().ends_with('?'));
        let now_q = had_q || matches!(clean_news, News::NotChecked { .. });
        scan["met"] = json!(met);
        scan["meets_all"] = json!(false);
        scan["shown"] = json!(format!("{met} / 5{}", if now_q { " ?" } else { "" }));
        let catalyst = Pillar::News.words();
        let mut missing: Vec<String> = scan["missing"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        if !missing.iter().any(|m| m == catalyst) {
            missing.push(catalyst.to_string());
        }
        scan["missing"] = json!(missing);
    }
    row
}

/// A HOD alert as JSON with each event's screen-only headline, and the freshness read from it,
/// put aside.
pub fn hod_alert_for_non_screen(a: &Value) -> Value {
    let clean = |ev: &mut Value| {
        if json_news_is_screen_only(&ev["news"]) {
            ev["news"] = Value::Null;
            ev["news_freshness"] = Value::Null;
        }
    };
    let mut out = a.clone();
    clean(&mut out["latest"]);
    for ev in out["children"].as_array_mut().into_iter().flatten() {
        clean(ev);
    }
    out
}

pub fn filter_non_screen_only<T: ScreenOnly>(items: Vec<T>) -> Vec<T> {
    items.into_iter().filter(|x| !x.is_screen_only()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scanner::alerts::snapshot_passes_strict_filter;
    use crate::scanner::engine::AlertFilter;
    use chrono::Duration;
    use chrono::Utc;
    use serde_json::json;

    #[test]
    fn shared_classifier_and_filter_strip_screen_only_news_and_alerts_case_insensitively() {
        assert!(is_screen_only_source("ALPACA"));
        assert!(is_screen_only_source("Alpaca"));
        assert!(is_screen_only_source(" alpaca "));
        assert!(!is_screen_only_source("SEC"));
        assert!(!is_screen_only_source("FINNHUB"));
        assert!(!is_screen_only_source("IBKR:BRFG"));

        let now = Utc::now();
        let news_items = vec![
            News::Found {
                headline: "Alpaca story".into(),
                source: "Alpaca".into(),
                at: now,
                id: "1".into(),
                screen_only: true,
            },
            News::Found {
                headline: "SEC filing".into(),
                source: "SEC".into(),
                at: now,
                id: "2".into(),
                screen_only: false,
            },
            News::NoneFound {
                source: "alpaca".into(),
                asked_at: now,
                screen_only: true,
            },
        ];
        let kept_news = filter_non_screen_only(news_items);
        assert_eq!(kept_news.len(), 1);
        assert!(matches!(&kept_news[0], News::Found { source, .. } if source == "SEC"));

        let alerts = vec![
            store::AlertRow {
                id: 1,
                at: now.to_rfc3339(),
                symbol: "ALPA".into(),
                kind: "news".into(),
                price: Some(5.0),
                detail: "Alpaca story".into(),
                snapshot: json!({"screen_only": true}),
                screen_only: true,
            },
            store::AlertRow {
                id: 2,
                at: now.to_rfc3339(),
                symbol: "SECO".into(),
                kind: "offering".into(),
                price: None,
                detail: "SEC S-3".into(),
                snapshot: json!({}),
                screen_only: false,
            },
        ];
        let kept_alerts = filter_non_screen_only(alerts);
        assert_eq!(kept_alerts.len(), 1);
        assert_eq!(kept_alerts[0].symbol, "SECO");
    }

    #[test]
    fn alert_filtering_uses_typed_screen_only_from_source_never_display_text() {
        let now = Utc::now();
        let mixed_case_alpaca = store::AlertRow {
            id: 10,
            at: now.to_rfc3339(),
            symbol: "MIXA".into(),
            kind: "news".into(),
            price: Some(7.5),
            detail: "MIXA contract win — custom presentation text".into(),
            snapshot: json!({"news": {"state": "found", "source": "Alpaca"}}),
            screen_only: false,
        };
        let sec_mentioning_alpaca = store::AlertRow {
            id: 11,
            at: now.to_rfc3339(),
            symbol: "SECB".into(),
            kind: "news".into(),
            price: Some(8.0),
            detail: "8-K: Partnership with Alpaca Holdings (ALPACA) (SEC)".replace(" (SEC)", ""),
            snapshot: json!({"news": {"state": "found", "source": "SEC", "screen_only": false}}),
            screen_only: false,
        };
        assert!(sec_mentioning_alpaca.detail.ends_with("(ALPACA)"));

        let kept = filter_non_screen_only(vec![mixed_case_alpaca, sec_mentioning_alpaca]);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].symbol, "SECB");

        let strict = AlertFilter {
            require_news: true,
            ..Default::default()
        };
        let snap_alpaca_only = json!({
            "price": 6.0,
            "change_pct": 25.0,
            "relvol": 8.0,
            "below_floor": false,
            "float": {"state": "known", "shares": 4.0e6},
            "news": {"state": "found", "source": "Alpaca", "screen_only": true},
        });
        let cleaned_no_news =
            sanitize_alert_snapshot_for_non_screen(&snap_alpaca_only, || News::NotChecked {
                why: "no non-screen headline".into(),
            });
        assert!(!snapshot_passes_strict_filter(
            "new_high",
            &cleaned_no_news,
            &strict
        ));
        let cleaned_with_sec =
            sanitize_alert_snapshot_for_non_screen(&snap_alpaca_only, || News::Found {
                headline: "SEC 8-K".into(),
                source: "SEC".into(),
                at: now,
                id: "2".into(),
                screen_only: false,
            });
        assert!(snapshot_passes_strict_filter(
            "new_high",
            &cleaned_with_sec,
            &strict
        ));
    }

    #[test]
    fn a_hod_alert_loses_only_its_screen_only_headlines() {
        let ev = |source: &str| {
            json!({"symbol": "ABCD", "price": 5.0, "news_freshness": "breaking",
                   "news": {"headline": format!("{source} story"), "source": source}})
        };
        let a = json!({"group_id": 3, "latest": ev("Alpaca"),
                       "children": [ev("ALPACA"), ev("SEC"), {"news": null, "news_freshness": "none"}]});
        let c = hod_alert_for_non_screen(&a);
        assert!(
            !c.to_string().to_ascii_lowercase().contains("alpaca"),
            "{c}"
        );
        assert!(c["latest"]["news"].is_null() && c["latest"]["news_freshness"].is_null());
        assert_eq!(c["latest"]["price"], 5.0);
        assert_eq!(c["children"][1], ev("SEC"));
        assert_eq!(c["children"][2], a["children"][2]);
    }

    #[test]
    fn a_catalyst_from_a_screen_only_headline_is_rebuilt_from_the_clean_news() {
        let now = Utc::now();
        let mut row = json!({
            "symbol": "CRSH",
            "news": {"state": "found", "headline": "CRSH prices public offering", "source": "ALPACA",
                     "screen_only": true, "at": now, "id": "a1"},
            "news_lane": {"lane": "fresh", "screen_only": true},
            "score": {"shown": "5 / 5", "met": 5, "unknown": 0, "group": "meets_all"},
            "missing": [],
        });
        row["catalyst"] = super::super::view::catalyst(&row["news"], None);
        assert_eq!(row["catalyst"]["kind"], "OFFERING");
        let clean = sanitize_scanner_row_for_non_screen(&row, now, &|_| {
            (
                News::Found {
                    headline: "CRSH wins Navy contract".into(),
                    source: "SEC".into(),
                    at: now,
                    id: "s9".into(),
                    screen_only: false,
                },
                NewsSnapshot::default(),
            )
        });
        assert_eq!(clean["catalyst"]["kind"], "CONTRACT");
        assert!(!clean.to_string().to_ascii_lowercase().contains("alpaca"));
        assert!(!clean.to_string().contains("public offering"));
    }

    #[test]
    fn normal_reversal_and_trade_log_rows_rebuild_all_derived_fields_from_non_screen_news() {
        let now = Utc::now();
        let rev_alpaca_only = json!({
            "symbol": "CRSH",
            "change_pct": -18.5,
            "relvol": 5.2,
            "news": {
                "state": "found",
                "headline": "CRSH Alpaca secret story",
                "source": "ALPACA",
                "screen_only": true,
                "at": now,
                "id": "a1",
            },
            "news_lane": {
                "lane": "fresh",
                "label": "Fresh news",
                "hours": 0.1,
                "checked": true,
                "headline": "CRSH Alpaca secret story",
                "source": "ALPACA",
                "screen_only": true,
                "at": now,
            },
            "score": {"shown": "5 / 5", "met": 5, "unknown": 0, "group": "meets_all"},
            "missing": [],
            "down_move": {
                "view_only": true,
                "trigger": "drop_pct",
                "climax_basis": "relvol",
                "turn": "flushing",
                "no_fresh_news": false,
            },
            "note": "-18.5% · climax relvol 5.2x · flushing · view only",
        });
        let clean_rev = sanitize_scanner_row_for_non_screen(&rev_alpaca_only, now, &|_| {
            (
                News::NotChecked {
                    why: "no non-screen headline".into(),
                },
                NewsSnapshot::default(),
            )
        });
        assert_eq!(clean_rev["news"]["state"], "not_checked");
        assert_eq!(clean_rev["news_lane"]["lane"], "none");
        assert!(clean_rev["news_lane"]["headline"].is_null());
        assert_eq!(clean_rev["score"]["shown"], "4 / 5 ?");
        assert_eq!(clean_rev["missing"], json!(["news catalyst"]));
        assert_eq!(clean_rev["down_move"]["no_fresh_news"], true);
        assert!(
            clean_rev["note"]
                .as_str()
                .unwrap()
                .contains("no fresh news")
        );
        assert!(
            !clean_rev
                .to_string()
                .to_ascii_lowercase()
                .contains("alpaca")
        );

        let clean_mixed = sanitize_scanner_row_for_non_screen(&rev_alpaca_only, now, &|_| {
            (
                News::NotChecked {
                    why: "no non-screen headline since close".into(),
                },
                NewsSnapshot {
                    latest: Some(LatestHeadline {
                        link: None,
                        headline: "CRSH prior SEC 8-K".into(),
                        source: "SEC".into(),
                        at: now - Duration::hours(30),
                        id: "s1".into(),
                        screen_only: false,
                    }),
                    reverse_split_headline: None,
                },
            )
        });
        assert_eq!(clean_mixed["news_lane"]["lane"], "older");
        assert_eq!(clean_mixed["news_lane"]["headline"], "CRSH prior SEC 8-K");
        assert_eq!(clean_mixed["news_lane"]["source"], "SEC");
        assert!(
            !clean_mixed
                .to_string()
                .to_ascii_lowercase()
                .contains("alpaca")
        );

        let tl_row = json!({
            "id": 7,
            "symbol": "CRSH",
            "entry_at": now.to_rfc3339(),
            "scan_at_entry": {
                "at": now.to_rfc3339(),
                "symbol": "CRSH",
                "shown": "5 / 5",
                "met": 5,
                "meets_all": true,
                "news": {
                    "state": "found",
                    "headline": "CRSH Alpaca secret story",
                    "source": "Alpaca",
                    "screen_only": true,
                },
                "missing": [],
            },
        });
        let clean_tl = sanitize_trade_log_row_for_non_screen(tl_row, &[], 24);
        assert_eq!(clean_tl["scan_at_entry"]["news"]["state"], "not_checked");
        assert_eq!(clean_tl["scan_at_entry"]["met"], 4);
        assert_eq!(clean_tl["scan_at_entry"]["meets_all"], false);
        assert_eq!(clean_tl["scan_at_entry"]["shown"], "4 / 5 ?");
        assert_eq!(
            clean_tl["scan_at_entry"]["missing"],
            json!(["news catalyst"])
        );
        assert!(!clean_tl.to_string().to_ascii_lowercase().contains("alpaca"));
    }
}
