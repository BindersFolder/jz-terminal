//! Remarks the screen shows once, and the log they go to. Words for the eye only: no check,
//! size, limit, book, reader or Send reads them.

use std::collections::BTreeMap;

use alerts::Messenger;
use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use engine::OrderPort;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Answer, ApiError, App};

/// The screen_marks row that keeps them. Display only.
pub const MARK: &str = "notices";
/// Said again within this, it is the same happening: two windows count it once.
const SAME_MS: i64 = 5 * 60_000;
const LINE_DAYS: i64 = 30;
const LINES_MAX: usize = 150;
const KINDS_MAX: usize = 400;
const KEY_MAX: usize = 80;
const WORDS_MAX: usize = 300;
const PAGE_MAX: usize = 40;
const AT_ONCE: usize = 60;
/// Breaking news has an allowance of its own: many stories push no remark out, nor that one was seen.
const STORY: &str = "news.breaking.";
const STORIES_MAX: usize = 30;

/// One kind of remark. Its words go when the line is old; that it was seen stays, so it does not come back.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Kind {
    key: String,
    words: String,
    page: String,
    times: u32,
    first: i64,
    last: i64,
    seen: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Kept {
    /// When the log was last opened: a kind first said after it is new.
    opened: i64,
    kinds: Vec<Kind>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Happening {
    key: String,
    words: String,
    page: String,
    at: i64,
}

/// What changed in one window since it last told: never the whole log, so no window undoes another's.
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Told {
    #[serde(default)]
    said: Vec<Happening>,
    /// Seen, or to be shown once more.
    #[serde(default)]
    seen: BTreeMap<String, bool>,
    #[serde(default)]
    opened: Option<i64>,
}

/// One plain line, at most `max` characters.
fn plain(s: &str, max: usize) -> String {
    let unseen = |c: char| {
        c.is_control()
            || matches!(c as u32, 0x200B..=0x200F | 0x2028..=0x202E | 0x2060..=0x2069 | 0xFEFF)
    };
    let one: String = s.chars().map(|c| if unseen(c) { ' ' } else { c }).collect();
    let one = one.split_whitespace().collect::<Vec<_>>().join(" ");
    one.chars().take(max).collect()
}

/// What looks like an account number, a key or a token keeps its last three characters, whatever a page hands over.
fn masked(s: &str) -> String {
    let mut out = String::new();
    let mut run = String::new();
    for c in s.chars().chain(['\0']) {
        if c.is_ascii_alphanumeric() || c == '_' {
            run.push(c);
            continue;
        }
        let digits = run.chars().filter(char::is_ascii_digit).count();
        let mixed = run.len() >= 10 && digits >= 2 && digits < run.len();
        if digits >= 7 || mixed || run.len() >= 32 {
            out.push('…');
            out.push_str(&run[run.len() - 3..]);
        } else {
            out.push_str(&run);
        }
        run.clear();
        if c != '\0' {
            out.push(c);
        }
    }
    out
}

impl Kept {
    fn of(text: Option<&str>) -> Kept {
        text.and_then(|t| serde_json::from_str(t).ok())
            .unwrap_or_default()
    }

    fn take(&mut self, told: &Told, now: i64) {
        for h in &told.said {
            let key = plain(&h.key, KEY_MAX);
            let words = plain(&masked(&h.words), WORDS_MAX);
            if key.is_empty() || words.is_empty() {
                continue;
            }
            let page = plain(&h.page, PAGE_MAX);
            let at = h.at.clamp(now - 24 * 3_600_000, now);
            match self.kinds.iter_mut().find(|k| k.key == key) {
                Some(k) => {
                    // Its old line has gone from the log: this one starts it again.
                    if k.words.is_empty() {
                        (k.times, k.first) = (0, at);
                    }
                    if k.times == 0 || (at - k.last).abs() >= SAME_MS {
                        k.times = k.times.saturating_add(1);
                    }
                    if at >= k.last || k.words.is_empty() {
                        (k.words, k.page) = (words, page);
                    }
                    k.last = k.last.max(at);
                }
                None => self.kinds.push(Kind {
                    key,
                    words,
                    page,
                    times: 1,
                    first: at,
                    last: at,
                    seen: false,
                }),
            }
        }
        for (key, seen) in &told.seen {
            if let Some(k) = self.kinds.iter_mut().find(|k| k.key == *key) {
                k.seen = *seen;
            }
        }
        if let Some(t) = told.opened {
            self.opened = self.opened.max(t.min(now));
        }
        self.trim(now);
    }

    fn trim(&mut self, now: i64) {
        self.kinds.sort_by_key(|k| std::cmp::Reverse(k.last));
        let (mut stories, mut remarks) = (0, 0);
        self.kinds.retain_mut(|k| {
            let old = now - k.last > LINE_DAYS * 86_400_000;
            if k.key.starts_with(STORY) {
                stories += 1;
                return !old && stories <= STORIES_MAX;
            }
            if remarks >= LINES_MAX || old {
                k.words.clear();
                k.page.clear();
            }
            let stays = remarks < KINDS_MAX && (k.seen || !k.words.is_empty());
            remarks += usize::from(stays);
            stays
        });
    }

    fn json(&self, now: i64) -> Value {
        json!({
            "opened": self.opened,
            "kinds": self.kinds,
            "now": now,
            "src": format!("table screen_marks, row key={MARK}; display only"),
        })
    }
}

fn keep(st: &store::Store, told: &Told, now: i64) -> Result<Kept, ApiError> {
    if told.said.len() > AT_ONCE || told.seen.len() > KINDS_MAX {
        return Err(ApiError::bad(format!("at most {AT_ONCE} remarks at once")));
    }
    for _ in 0..8 {
        let before = st.mark(MARK)?;
        let was = Kept::of(before.as_deref());
        let mut next = was.clone();
        next.take(told, now);
        if next == was {
            return Ok(was);
        }
        let body = serde_json::to_string(&next).map_err(|e| ApiError::bad(e.to_string()))?;
        if st.set_mark_if(MARK, Some(&body), |cur| cur == before.as_deref())? {
            return Ok(next);
        }
    }
    Err(ApiError::bad("the log is being written: try again"))
}

/// Writes a remark of the program itself, already seen: a line in the log and no more. A key is
/// written once.
pub(crate) fn note(st: &store::Store, key: &str, words: &str, now: i64) -> Result<(), ApiError> {
    if Kept::of(st.mark(MARK)?.as_deref())
        .kinds
        .iter()
        .any(|k| k.key == key)
    {
        return Ok(());
    }
    let said = Happening {
        key: key.into(),
        words: words.into(),
        page: "Scanner".into(),
        at: now,
    };
    let told = Told {
        said: vec![said],
        seen: BTreeMap::from([(key.into(), true)]),
        opened: None,
    };
    keep(st, &told, now).map(|_| ())
}

pub async fn get<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    let now = chrono::Utc::now().timestamp_millis();
    Ok(Json(Kept::of(app.store().mark(MARK)?.as_deref()).json(now)))
}

pub async fn save<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Json(told): Json<Told>,
) -> Answer {
    app.require(&headers)?;
    let now = chrono::Utc::now().timestamp_millis();
    Ok(Json(keep(app.store(), &told, now)?.json(now)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: i64 = 1_800_000_000_000;
    const MIN: i64 = 60_000;

    fn said(key: &str, words: &str, at: i64) -> Told {
        Told {
            said: vec![Happening {
                key: key.into(),
                words: words.into(),
                page: "Desk".into(),
                at,
            }],
            ..Told::default()
        }
    }

    fn seen(key: &str, on: bool) -> Told {
        Told {
            seen: BTreeMap::from([(key.to_string(), on)]),
            ..Told::default()
        }
    }

    #[test]
    fn two_windows_count_one_happening_once_and_a_later_one_again() {
        let mut k = Kept::default();
        k.take(&said("chart.no-quote", "No quote for ABCD", T), T);
        k.take(
            &said("chart.no-quote", "No quote for ABCD", T + MIN),
            T + MIN,
        );
        assert_eq!((k.kinds.len(), k.kinds[0].times), (1, 1));
        k.take(
            &said("chart.no-quote", "No quote for WXYZ", T + 30 * MIN),
            T + 30 * MIN,
        );
        assert_eq!((k.kinds.len(), k.kinds[0].times), (1, 2));
        assert_eq!(k.kinds[0].words, "No quote for WXYZ");
        assert_eq!((k.kinds[0].first, k.kinds[0].last), (T, T + 30 * MIN));
    }

    #[test]
    fn seen_holds_when_said_again_until_it_is_asked_for_once_more() {
        let mut k = Kept::default();
        k.take(&said("a", "words", T), T);
        assert!(!k.kinds[0].seen);
        k.take(&seen("a", true), T);
        k.take(&said("a", "words", T + 60 * MIN), T + 60 * MIN);
        assert!(k.kinds[0].seen);
        k.take(&seen("a", false), T + 61 * MIN);
        assert!(!k.kinds[0].seen);
        k.take(&seen("not said", true), T);
        assert_eq!(k.kinds.len(), 1);
    }

    #[test]
    fn an_old_line_goes_and_is_still_known_as_seen() {
        let mut k = Kept::default();
        k.take(&said("seen", "words", T), T);
        k.take(&seen("seen", true), T);
        k.take(&said("unseen", "words", T), T);
        let later = T + 31 * 86_400_000;
        k.take(&said("new", "words", later), later);
        let by = |key: &str| k.kinds.iter().find(|x| x.key == key);
        assert!(by("unseen").is_none());
        assert_eq!(
            by("seen").map(|x| (x.words.as_str(), x.seen)),
            Some(("", true))
        );
        k.take(&said("seen", "back", later + MIN), later + MIN);
        let s = k.kinds.iter().find(|x| x.key == "seen").unwrap();
        assert_eq!(
            (s.words.as_str(), s.times, s.first, s.seen),
            ("back", 1, later + MIN, true)
        );
    }

    #[test]
    fn it_stays_small_whatever_is_said() {
        let mut k = Kept::default();
        for i in 0..2_000 {
            let key = format!("k{i}");
            k.take(&said(&key, &"word ".repeat(1_000), T + i), T + i);
            k.take(&seen(&key, true), T + i);
        }
        assert_eq!(k.kinds.len(), KINDS_MAX);
        assert_eq!(
            k.kinds.iter().filter(|x| !x.words.is_empty()).count(),
            LINES_MAX
        );
        assert!(serde_json::to_string(&k).unwrap().len() < 120_000);
        assert_eq!(k.kinds[0].words.chars().count(), WORDS_MAX);
    }

    #[test]
    fn many_stories_push_no_remark_out_and_only_the_newest_stay() {
        let mut k = Kept::default();
        k.take(&said("level2.lost", "Level 2 stopped", T), T);
        k.take(&seen("level2.lost", true), T);
        let story = |i: i64| format!("{STORY}{i}");
        for i in 1..=500 {
            k.take(&said(&story(i), "PLMF: a made-up story", T + i), T + i);
            k.take(&seen(&story(i), true), T + i);
        }
        let by = |key: &str| k.kinds.iter().find(|x| x.key == key);
        let warning = by("level2.lost").unwrap();
        assert_eq!(
            (warning.words.as_str(), warning.seen),
            ("Level 2 stopped", true)
        );
        assert_eq!(k.kinds.len(), 1 + STORIES_MAX);
        assert!(by(&story(500)).is_some() && by(&story(470)).is_none());
    }

    #[test]
    fn no_account_number_key_or_token_goes_in_whole() {
        assert_eq!(
            masked("Account 12345678 is off, U7654321 too"),
            "Account …678 is off, …321 too"
        );
        assert_eq!(masked("key PK9ABCDEFGHJ2 refused"), "key …HJ2 refused");
        assert_eq!(masked(&"w".repeat(40)), "…www");
        let plain_words =
            "Bars of ABCD from 2026-12-23 09:35 run 15 min late: 1,234,567 shares at $12.45";
        assert_eq!(masked(plain_words), plain_words);
    }

    #[test]
    fn words_are_one_plain_line() {
        assert_eq!(plain("  a\n\u{202e}b\u{0}  c ", 99), "a b c");
        assert_eq!(plain("abcdef", 3), "abc");
    }

    #[test]
    fn a_clock_ahead_does_not_reach_into_the_future() {
        let mut k = Kept::default();
        k.take(&said("a", "words", T + 9_999_999), T);
        assert_eq!(k.kinds[0].last, T);
        let o = |t| Told {
            opened: Some(t),
            ..Told::default()
        };
        k.take(&o(T + 9_999_999), T);
        assert_eq!(k.opened, T);
        k.take(&o(T - 5), T);
        assert_eq!(k.opened, T, "an older opening does not undo a newer one");
    }

    #[test]
    fn it_is_kept_in_the_store_and_an_empty_telling_writes_nothing() {
        let d = tempfile::tempdir().unwrap();
        let st = store::Store::open(&d.path().join("t.db")).unwrap();
        keep(&st, &Told::default(), T).unwrap();
        assert!(st.mark(MARK).unwrap().is_none());
        keep(&st, &said("a", "words", T), T).unwrap();
        keep(&st, &seen("a", true), T).unwrap();
        let k = Kept::of(st.mark(MARK).unwrap().as_deref());
        assert!(k.kinds[0].seen && k.kinds[0].words == "words");
        let many = Told {
            said: (0..=AT_ONCE)
                .map(|i| Happening {
                    key: format!("k{i}"),
                    words: "w".into(),
                    page: String::new(),
                    at: T,
                })
                .collect(),
            ..Told::default()
        };
        assert!(keep(&st, &many, T).is_err());
        assert_eq!(Kept::of(Some("not json")), Kept::default());
    }

    #[test]
    fn a_remark_of_the_program_is_kept_once_and_already_seen() {
        let d = tempfile::tempdir().unwrap();
        let st = store::Store::open(&d.path().join("t.db")).unwrap();
        note(
            &st,
            "scanner.quiet.2026-12-15",
            "No new prices since 5:28.",
            T,
        )
        .unwrap();
        note(
            &st,
            "scanner.quiet.2026-12-15",
            "No new prices since 9:12.",
            T + 90 * MIN,
        )
        .unwrap();
        let kept = Kept::of(st.mark(MARK).unwrap().as_deref());
        let [k] = &kept.kinds[..] else {
            panic!("{kept:?}")
        };
        assert_eq!(
            (k.words.as_str(), k.times),
            ("No new prices since 5:28.", 1)
        );
        assert!(k.seen);
    }

    #[test]
    fn this_module_has_no_way_to_an_order() {
        let src = include_str!("notices.rs");
        let code = &src[..src.find("#[cfg(test)]").unwrap()];
        for banned in [
            ".engine",
            "host.",
            "BookKey",
            "submit",
            "preview(",
            "place_order",
            "cancel(",
            "/api/ticket",
            "Intent",
            "OrderKind",
        ] {
            assert!(!code.contains(banned), "notices.rs mentions {banned}");
        }
    }
}
