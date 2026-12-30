use std::collections::HashMap;

use chrono::{DateTime, Duration, Utc};

use crate::part_of;

pub const KEY_WORDS: usize = 10;
pub const KEY_MIN_WORDS: usize = 5;
pub const FIRST_WINDOW_MIN: i64 = 60;
pub const LEAD_WINDOW_HOURS: i64 = 6;
pub const WINDOWS: [i64; 3] = [1, 7, 30];

const LEADING: &[&str] = &[
    "update",
    "updated",
    "corrected",
    "correction",
    "exclusive",
    "breaking",
    "wsj",
    "dj",
    "press",
    "release",
    "news",
];

pub fn story_key(headline: &str) -> Option<String> {
    let (stem, _) = part_of(headline);
    let lower = stem.to_lowercase();
    let mut words: Vec<String> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect();
    while words.first().is_some_and(|w| LEADING.contains(&w.as_str())) {
        words.remove(0);
    }
    (words.len() >= KEY_MIN_WORDS).then(|| {
        words.truncate(KEY_WORDS);
        words.join(" ")
    })
}

pub fn dow_jones(source: &str) -> bool {
    source.starts_with("IBKR:DJ")
}

#[derive(Debug, Clone)]
pub struct Row {
    pub source: String,
    pub published_at: DateTime<Utc>,
    pub headline: String,
    pub symbols: Vec<String>,
    pub summary: bool,
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub source: String,
    pub published_at: DateTime<Utc>,
    pub key: Option<String>,
    pub mine: bool,
    pub summary: bool,
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct Count {
    pub days: i64,
    pub brought: usize,
    pub mine: usize,
    pub summaries: usize,
    pub first: usize,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Score {
    pub source: String,
    pub windows: Vec<Count>,
    pub lead_minutes: Option<f64>,
    pub lead_stories: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CappedScore {
    pub score: Score,
    pub first_uncertain: Vec<bool>,
    pub lead_uncertain: bool,
}

pub fn score(rows: &[Row], mine: &[String], now: DateTime<Utc>) -> Vec<Score> {
    let entries: Vec<Entry> = rows
        .iter()
        .map(|r| Entry {
            source: r.source.clone(),
            published_at: r.published_at,
            key: story_key(&r.headline),
            mine: r.symbols.iter().any(|s| mine.contains(s)),
            summary: r.summary,
        })
        .collect();
    score_entries(&entries, now)
}

pub fn score_entries(entries: &[Entry], now: DateTime<Utc>) -> Vec<Score> {
    score_entries_capped(entries, now, None, false)
        .into_iter()
        .map(|c| c.score)
        .collect()
}

pub fn score_entries_capped(
    entries: &[Entry],
    now: DateTime<Utc>,
    capped_at: Option<DateTime<Utc>>,
    dj_missing: bool,
) -> Vec<CappedScore> {
    let mut groups: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, r) in entries.iter().enumerate() {
        if let Some(k) = r.key.as_deref() {
            groups.entry(k).or_default().push(i);
        }
    }
    let window = Duration::minutes(FIRST_WINDOW_MIN);
    let lead_window = Duration::hours(LEAD_WINDOW_HOURS);
    let mut out: Vec<CappedScore> = vec![];
    let mut leads: HashMap<String, (f64, usize)> = HashMap::new();
    for (i, r) in entries.iter().enumerate() {
        let group = r
            .key
            .as_deref()
            .and_then(|k| groups.get(k))
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let beaten = group.iter().any(|&j| {
            let o = &entries[j];
            j != i
                && o.source != r.source
                && o.published_at <= r.published_at
                && o.published_at >= r.published_at - window
        });
        let uncertain_first = !beaten
            && r.key.is_some()
            && capped_at.is_some_and(|cut| r.published_at <= cut + window);
        let first = !beaten && !uncertain_first;
        let at = match out.iter().position(|s| s.score.source == r.source) {
            Some(p) => p,
            None => {
                out.push(CappedScore {
                    score: Score {
                        source: r.source.clone(),
                        windows: WINDOWS
                            .iter()
                            .map(|d| Count {
                                days: *d,
                                ..Count::default()
                            })
                            .collect(),
                        lead_minutes: None,
                        lead_stories: 0,
                    },
                    first_uncertain: vec![false; WINDOWS.len()],
                    lead_uncertain: false,
                });
                out.len() - 1
            }
        };
        if !dow_jones(&r.source) {
            let dj = group
                .iter()
                .map(|&j| &entries[j])
                .filter(|o| dow_jones(&o.source))
                .filter(|o| (o.published_at - r.published_at).abs() <= lead_window)
                .min_by_key(|o| (o.published_at - r.published_at).abs());
            let near_cut = dj_missing
                && r.key.is_some()
                && capped_at.is_some_and(|cut| r.published_at <= cut + lead_window);
            if near_cut {
                let cut = capped_at.unwrap();
                if let Some(dj) =
                    dj.filter(|d| (d.published_at - r.published_at).abs() < r.published_at - cut)
                {
                    let e = leads.entry(r.source.clone()).or_default();
                    e.0 += (dj.published_at - r.published_at).num_seconds() as f64 / 60.0;
                    e.1 += 1;
                } else {
                    out[at].lead_uncertain = true;
                }
            } else if let Some(dj) = dj {
                let e = leads.entry(r.source.clone()).or_default();
                e.0 += (dj.published_at - r.published_at).num_seconds() as f64 / 60.0;
                e.1 += 1;
            }
        }
        let item = &mut out[at];
        for (c, u) in item
            .score
            .windows
            .iter_mut()
            .zip(item.first_uncertain.iter_mut())
        {
            if r.published_at >= now - Duration::days(c.days) {
                c.brought += 1;
                c.mine += usize::from(r.mine);
                c.summaries += usize::from(r.summary);
                c.first += usize::from(first);
                if uncertain_first {
                    *u = true;
                }
            }
        }
    }
    for s in out.iter_mut() {
        if let Some((sum, n)) = leads.get(&s.score.source) {
            s.score.lead_minutes = Some((sum / *n as f64 * 10.0).round() / 10.0);
            s.score.lead_stories = *n;
        }
    }
    out.sort_by(|a, b| a.score.source.cmp(&b.score.source));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn row(source: &str, min: i64, headline: &str, sym: &[&str], summary: bool) -> Row {
        Row {
            source: source.into(),
            published_at: Utc.with_ymd_and_hms(2026, 12, 2, 15, 0, 0).unwrap()
                + Duration::minutes(min),
            headline: headline.into(),
            symbols: sym.iter().map(|s| s.to_string()).collect(),
            summary,
        }
    }

    #[test]
    fn the_same_story_is_a_rough_match_of_the_headline() {
        assert_eq!(
            story_key("UPDATE: Apple Beats Estimates as Services Revenue Climbs -2-"),
            story_key("Apple beats estimates, as services revenue climbs")
        );
        assert_eq!(story_key("Stocks rise"), None);
        assert_ne!(
            story_key("Apple beats estimates as services revenue climbs"),
            story_key("Apple misses estimates as services revenue slides")
        );
    }

    #[test]
    fn first_mine_summaries_and_the_lead_over_dow_jones_are_counted() {
        let now = Utc.with_ymd_and_hms(2026, 12, 2, 18, 0, 0).unwrap();
        let rows = vec![
            row(
                "FINNHUB",
                0,
                "Apple beats estimates as services revenue climbs",
                &["AAPL"],
                true,
            ),
            row(
                "IBKR:DJ-N",
                12,
                "Apple Beats Estimates as Services Revenue Climbs",
                &["AAPL"],
                false,
            ),
            row(
                "BIGDATA",
                30,
                "Apple beats estimates as services revenue climbs",
                &[],
                true,
            ),
            row(
                "FINNHUB",
                -3 * 24 * 60,
                "Gold slides as the dollar firms on rate bets",
                &[],
                false,
            ),
            row(
                "SEC",
                5,
                "AAPL filed a Form 4 (insider trade)",
                &["AAPL"],
                false,
            ),
        ];
        let s = score(&rows, &["AAPL".to_string()], now);
        let get = |src: &str| s.iter().find(|x| x.source == src).unwrap().clone();
        let f = get("FINNHUB");
        assert_eq!(
            f.windows[0],
            Count {
                days: 1,
                brought: 1,
                mine: 1,
                summaries: 1,
                first: 1
            }
        );
        assert_eq!(
            f.windows[1],
            Count {
                days: 7,
                brought: 2,
                mine: 1,
                summaries: 1,
                first: 2
            }
        );
        assert_eq!(f.lead_minutes, Some(12.0));
        assert_eq!(f.lead_stories, 1);
        assert_eq!(get("IBKR:DJ-N").windows[0].first, 0);
        assert_eq!(get("IBKR:DJ-N").lead_minutes, None);
        assert_eq!(get("BIGDATA").windows[0].first, 0);
        assert_eq!(get("BIGDATA").lead_minutes, Some(-18.0));
        assert_eq!(get("SEC").windows[0].first, 1);
        assert_eq!(get("SEC").windows[0].mine, 1);
    }

    #[test]
    fn capped_scoring_never_overcounts_first_across_the_cut() {
        let base = Utc.with_ymd_and_hms(2026, 12, 2, 15, 0, 0).unwrap();
        let now = base + Duration::hours(3);
        let entries = vec![
            Entry {
                source: "FINNHUB".into(),
                published_at: base + Duration::minutes(10),
                key: story_key("Apple beats estimates as services revenue climbs"),
                mine: false,
                summary: false,
            },
            Entry {
                source: "FINNHUB".into(),
                published_at: base + Duration::minutes(90),
                key: story_key("Gold slides as the dollar firms on rate bets"),
                mine: false,
                summary: false,
            },
            Entry {
                source: "FINNHUB".into(),
                published_at: base + Duration::minutes(5),
                key: None,
                mine: false,
                summary: false,
            },
        ];
        let cs = score_entries_capped(&entries, now, Some(base), true);
        assert_eq!(cs.len(), 1);
        assert_eq!(cs[0].score.windows[0].first, 2);
        assert_eq!(cs[0].first_uncertain, vec![true, true, true]);
        assert!(cs[0].lead_uncertain);
    }
}
