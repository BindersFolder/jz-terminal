//! Moomoo's news search: news, notices and research for one US symbol. It needs no key and
//! sends none: one fixed GET path, its query built only from typed values.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use serde_json::Value;

use crate::{Fail, Got, Pace, us_symbol};

/// News searches a minute (a builder default; Moomoo states no limit for this service).
pub const NEWS_PER_MINUTE: usize = 20;
/// How a held search that was asked, and answered HTTP 429, begins.
pub const TOO_MANY: &str = "Moomoo's news search said too many requests";
/// After HTTP 429, no news search is asked for this long (a builder default).
pub const NEWS_BLOCKED_COOL_S: u64 = 60;
/// Items asked for each time, so the screen and ASKJ share one answer (a builder default).
pub const ASK_SIZE: usize = 20;
/// The program's name as the news search sees it: nothing about who runs it.
pub const USER_AGENT: &str = "TradingStation/0.1 (personal news reader)";
pub const PATH: &str = "/news_search";
const NAMES: [&str; 5] = ["keyword", "size", "news_type", "lang", "sort_type"];
const TIMEOUT: Duration = Duration::from_secs(15);
const MOST_BYTES: u64 = 2_000_000;
const TITLE_MOST: usize = 300;
const LINK_MOST: usize = 500;

#[cfg(not(any(test, feature = "fake")))]
pub(crate) fn news_base() -> &'static str {
    "https://ai-news-search.moomoo.com"
}

#[cfg(any(test, feature = "fake"))]
pub(crate) fn news_base() -> &'static str {
    "http://127.0.0.1:9"
}

/// The three kinds Moomoo's news search keeps apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    News,
    Notices,
    Research,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::News, Kind::Notices, Kind::Research];

    pub fn code(self) -> u8 {
        match self {
            Kind::News => 1,
            Kind::Notices => 2,
            Kind::Research => 3,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Kind::News => "news",
            Kind::Notices => "notices",
            Kind::Research => "research",
        }
    }

    pub fn from_word(w: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.word() == w)
    }
}

/// One item as the screen and ASKJ get it: plain text and a Moomoo link only.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub id: String,
    pub kind: Kind,
    pub title: String,
    pub published_ms: Option<i64>,
    pub url: Option<String>,
}

/// The query for one symbol and kind; None for anything that is not a US ticker.
pub fn query(ticker: &str, kind: Kind) -> Option<String> {
    let sym = us_symbol(ticker)?;
    let t = sym.strip_prefix("US.")?;
    Some(format!(
        "keyword={t}&size={ASK_SIZE}&news_type={}&lang=en&sort_type=2",
        kind.code()
    ))
}

fn plain(v: &str) -> bool {
    (1..=16).contains(&v.len())
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
}

/// The wall every news request passes: GET, the one path, each of its five names once with a
/// plain value.
pub fn news_gate(method: &str, path: &str, query: &str) -> Result<(), String> {
    if method != "GET" || path != PATH {
        return Err(format!(
            "{method} {path} is not the news search this crate asks"
        ));
    }
    let mut seen: Vec<&str> = vec![];
    for kv in query.split('&') {
        let Some((k, v)) = kv.split_once('=') else {
            return Err("not a plain query".into());
        };
        if !NAMES.contains(&k) || seen.contains(&k) || !plain(v) {
            return Err("not the news search's query".into());
        }
        seen.push(k);
    }
    if seen.len() != NAMES.len() {
        return Err("not the news search's query".into());
    }
    Ok(())
}

/// A GET on the news host: the status and the body. No header but the program's name.
pub trait Fetch: Send + Sync {
    fn get(&self, path: &str, query: &str, user_agent: &str) -> Result<(u16, String), String>;
}

struct Net;

fn agent() -> &'static ureq::Agent {
    static A: OnceLock<ureq::Agent> = OnceLock::new();
    A.get_or_init(|| {
        ureq::AgentBuilder::new()
            .timeout(TIMEOUT)
            .redirects(0)
            .build()
    })
}

impl Fetch for Net {
    fn get(&self, path: &str, query: &str, user_agent: &str) -> Result<(u16, String), String> {
        use std::io::Read as _;
        let url = format!("{}{path}?{query}", news_base());
        let r = match agent().get(&url).set("User-Agent", user_agent).call() {
            Ok(r) | Err(ureq::Error::Status(_, r)) => r,
            Err(ureq::Error::Transport(t)) => {
                return Err(format!(
                    "Moomoo's news search could not be reached ({})",
                    t.kind()
                ));
            }
        };
        let status = r.status();
        let mut buf = Vec::new();
        r.into_reader()
            .take(MOST_BYTES + 1)
            .read_to_end(&mut buf)
            .map_err(|e| format!("Moomoo's news answer could not be read ({:?})", e.kind()))?;
        if buf.len() as u64 > MOST_BYTES {
            return Err("Moomoo's news answer was larger than it should be".into());
        }
        Ok((status, String::from_utf8_lossy(&buf).to_string()))
    }
}

fn shared_news_pace() -> Arc<Pace> {
    static P: OnceLock<Arc<Pace>> = OnceLock::new();
    P.get_or_init(|| Arc::new(Pace::new(NEWS_PER_MINUTE)))
        .clone()
}

/// The news client. Every one in this process shares one pace of its own, apart from the
/// market-data pace, so news never takes the chart's requests.
pub struct News {
    fetch: Arc<dyn Fetch>,
    pace: Arc<Pace>,
}

impl Default for News {
    fn default() -> Self {
        Self::new()
    }
}

impl News {
    pub fn new() -> Self {
        Self {
            fetch: Arc::new(Net),
            pace: shared_news_pace(),
        }
    }

    #[cfg(any(test, feature = "fake"))]
    pub fn with(fetch: Arc<dyn Fetch>, pace: Arc<Pace>) -> Self {
        Self { fetch, pace }
    }

    /// Searches in the last minute, the ceiling and any hold, for the screen.
    pub fn shared_used() -> (usize, usize, Option<u64>) {
        let p = shared_news_pace();
        let (u, c) = p.used();
        (u, c, p.cooling_s())
    }

    /// The newest items of one kind for one US symbol.
    pub fn search(&self, ticker: &str, kind: Kind) -> Got<Vec<Item>> {
        let q = query(ticker, kind).ok_or_else(|| {
            Fail::Said("not a US symbol: Moomoo's news search was not asked".into())
        })?;
        news_gate("GET", PATH, &q).map_err(Fail::Said)?;
        self.pace.take().map_err(Fail::Held)?;
        let (status, body) = self.fetch.get(PATH, &q, USER_AGENT).map_err(Fail::Said)?;
        read(status, &body, kind, &self.pace)
    }
}

pub(crate) fn read(status: u16, body: &str, kind: Kind, pace: &Pace) -> Got<Vec<Item>> {
    if status == 429 {
        pace.cool_for(Duration::from_secs(NEWS_BLOCKED_COOL_S));
        return Err(Fail::Held(format!(
            "{TOO_MANY}: nothing is asked for {NEWS_BLOCKED_COOL_S} seconds"
        )));
    }
    if status >= 300 {
        return Err(Fail::Said(format!(
            "Moomoo's news search answered HTTP {status}"
        )));
    }
    let v: Value = serde_json::from_str(body)
        .map_err(|_| Fail::Said("Moomoo's news search did not answer in JSON".into()))?;
    match v["code"].as_i64() {
        Some(0) => {}
        Some(c) => {
            return Err(Fail::Said(format!(
                "Moomoo's news search answered code {c}"
            )));
        }
        None => {
            return Err(Fail::Said(
                "Moomoo's news search answered without its usual reply".into(),
            ));
        }
    }
    let mut out: Vec<Item> = v["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| item(x, kind))
        .take(ASK_SIZE)
        .collect();
    out.sort_by_key(|i| std::cmp::Reverse(i.published_ms));
    Ok(out)
}

fn item(x: &Value, kind: Kind) -> Option<Item> {
    let title = plain_title(x["title"].as_str().unwrap_or(""));
    if title.is_empty() {
        return None;
    }
    let id = x["news_id"]
        .as_str()
        .map(str::to_string)
        .or_else(|| x["news_id"].as_i64().map(|i| i.to_string()))
        .filter(|i| {
            (1..=40).contains(&i.len())
                && i.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
        .unwrap_or_default();
    Some(Item {
        id,
        kind,
        title,
        published_ms: published_ms(&x["publish_time"]),
        url: x["url"].as_str().and_then(moomoo_link),
    })
}

/// Seconds or milliseconds since 1970, as Moomoo may give either; never a time made up.
pub fn published_ms(v: &Value) -> Option<i64> {
    let n = v
        .as_i64()
        .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))?;
    if n <= 0 {
        None
    } else if n >= 100_000_000_000 {
        Some(n)
    } else {
        Some(n * 1000)
    }
}

/// A link kept only when it is https or http on Moomoo's own site.
pub fn moomoo_link(u: &str) -> Option<String> {
    let u = u.trim();
    if u.len() > LINK_MOST
        || u.chars()
            .any(|c| c.is_whitespace() || c.is_control() || "\"'<>\\`".contains(c))
    {
        return None;
    }
    let low = u.to_ascii_lowercase();
    let rest = low
        .strip_prefix("https://")
        .or_else(|| low.strip_prefix("http://"))?;
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    if host.contains('@') || host.contains(':') || !host.split('.').all(dns_label) {
        return None;
    }
    let site = ["moomoo", ".com"].concat();
    (host == site || host.ends_with(&format!(".{site}"))).then(|| u.to_string())
}

/// One plain DNS label: 1 to 63 of a-z, 0-9 and inner hyphens.
fn dns_label(l: &str) -> bool {
    (1..=63).contains(&l.len())
        && !l.starts_with('-')
        && !l.ends_with('-')
        && l.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn tag_at(s: &str) -> Option<usize> {
    let inner_end = s[1..].find('>')? + 1;
    let inner = &s[1..inner_end];
    if inner.len() > 200 || inner.contains('<') {
        return None;
    }
    let name = inner.strip_prefix('/').unwrap_or(inner);
    let mut chars = name.chars();
    if !chars.next().is_some_and(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    let word_end = name
        .find(|c: char| !c.is_ascii_alphanumeric())
        .unwrap_or(name.len());
    if word_end > 10 {
        return None;
    }
    let after = &name[word_end..];
    (after.is_empty() || after.starts_with([' ', '/', '\t', '\n'])).then_some(inner_end + 1)
}

/// A title as plain text: highlight and other tags dropped, the usual character references
/// read, no control or invisible marks, at most 300 characters. Never HTML.
pub fn plain_title(raw: &str) -> String {
    let mut no_tags = String::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        let rest = &raw[i..];
        if rest.starts_with('<')
            && let Some(n) = tag_at(rest)
        {
            i += n;
            continue;
        }
        let c = rest.chars().next().unwrap_or(' ');
        no_tags.push(c);
        i += c.len_utf8();
    }
    let read = no_tags
        .replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&amp;", "&");
    let words: Vec<&str> = read
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|w| !w.is_empty())
        .collect();
    words
        .join(" ")
        .chars()
        .filter(|c| !matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}'))
        .take(TITLE_MOST)
        .collect::<String>()
        .trim()
        .to_string()
}

#[cfg(any(test, feature = "fake"))]
pub mod fake {
    use std::sync::{Arc, Mutex};

    use super::Fetch;

    #[derive(Debug, Clone)]
    pub struct Asked {
        pub path: String,
        pub query: String,
        pub user_agent: String,
    }

    type Shared = Arc<Mutex<(Vec<Result<(u16, String), String>>, Vec<Asked>)>>;

    /// A stand-in news search: the answers given, in turn (the last one repeats), and every
    /// request it saw.
    #[derive(Clone, Default)]
    pub struct FakeNews(Shared);

    impl FakeNews {
        pub fn answer(&self, status: u16, body: serde_json::Value) {
            self.0
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .0
                .push(Ok((status, body.to_string())));
        }

        pub fn fail(&self, words: &str) {
            self.0
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .0
                .push(Err(words.to_string()));
        }

        pub fn asked(&self) -> Vec<Asked> {
            self.0.lock().unwrap_or_else(|p| p.into_inner()).1.clone()
        }

        pub fn client(&self) -> super::News {
            super::News::with(
                Arc::new(self.clone()),
                Arc::new(crate::Pace::new(super::NEWS_PER_MINUTE)),
            )
        }
    }

    impl Fetch for FakeNews {
        fn get(&self, path: &str, query: &str, user_agent: &str) -> Result<(u16, String), String> {
            let mut s = self.0.lock().unwrap_or_else(|p| p.into_inner());
            s.1.push(Asked {
                path: path.into(),
                query: query.into(),
                user_agent: user_agent.into(),
            });
            match s.0.len() {
                0 => Err("the fake has no answer".into()),
                1 => s.0[0].clone(),
                _ => s.0.remove(0),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fake::FakeNews;
    use super::*;
    use serde_json::json;

    fn answer() -> Value {
        let page = ["https://www.", "moomoo", ".com/news/post/111"].concat();
        json!({"code": 0, "message": "", "data": [
            {"news_id": 111, "news_type": 1, "title": "<em>AAPL</em> beats &amp; raises", "publish_time": 1765700000,
             "url": page, "img_url": "x"},
            {"news_id": "222", "news_type": 1, "title": "Later <img src=x onerror=alert(1)> one", "publish_time": 1765800000000_i64,
             "url": "https://elsewhere.example/a"},
            {"news_id": "333", "title": "  ", "publish_time": 1},
            {"news_id": "bad id!", "title": "No time", "url": "javascript:alert(1)"},
        ]})
    }

    #[test]
    fn a_search_asks_the_one_path_with_typed_values_and_no_key() {
        let f = FakeNews::default();
        f.answer(200, answer());
        let items = f.client().search("aapl", Kind::Research).unwrap();
        let a = f.asked();
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].path, "/news_search");
        assert_eq!(
            a[0].query,
            "keyword=AAPL&size=20&news_type=3&lang=en&sort_type=2"
        );
        assert_eq!(a[0].user_agent, USER_AGENT);
        assert!(!USER_AGENT.contains('@'));
        assert_eq!(items.len(), 3);
        assert!(items.iter().all(|i| i.kind == Kind::Research));
        let src = include_str!("news.rs");
        let code = &src[..src
            .find("#[cfg(any(test, feature = \"fake\"))]\npub mod fake")
            .unwrap()];
        for word in ["Keys", "sign::", "X-Api-Key", "Authorization", "headers("] {
            assert!(!code.contains(word), "news.rs names {word}");
        }
    }

    #[test]
    fn items_are_plain_text_newest_first_with_moomoo_links_only() {
        let f = FakeNews::default();
        f.answer(200, answer());
        let items = f.client().search("AAPL", Kind::News).unwrap();
        assert_eq!(items[0].title, "Later one");
        assert_eq!(items[0].published_ms, Some(1765800000000));
        assert_eq!(items[0].url, None);
        assert_eq!(items[1].title, "AAPL beats & raises");
        assert_eq!(items[1].published_ms, Some(1765700000000));
        assert_eq!(items[1].id, "111");
        assert!(items[1].url.as_deref().unwrap().ends_with("/news/post/111"));
        assert_eq!(items[2].title, "No time");
        assert_eq!(items[2].published_ms, None);
        assert_eq!(items[2].url, None);
        assert_eq!(items[2].id, "");
    }

    #[test]
    fn titles_lose_tags_and_keep_words_in_angles() {
        assert_eq!(plain_title("<em>Tesla</em> up"), "Tesla up");
        assert_eq!(
            plain_title("<b onclick='x'>Hi</b> <U.S. stocks> 3 < 4"),
            "Hi <U.S. stocks> 3 < 4"
        );
        assert_eq!(plain_title("&lt;script&gt;x"), "<script>x");
        assert_eq!(plain_title("a\u{202e}b\u{0007}c\n d"), "ab c d");
        assert_eq!(plain_title(&"x".repeat(400)).len(), 300);
        assert_eq!(plain_title("<em>"), "");
    }

    #[test]
    fn only_moomoo_s_own_pages_are_links() {
        let site = ["moomoo", ".com"].concat();
        assert!(moomoo_link(&format!("https://www.{site}/news/1")).is_some());
        assert!(moomoo_link(&format!("http://{site}/x?y=1")).is_some());
        assert!(moomoo_link(&format!("https://news-1.www.{site}#top")).is_some());
        for bad in [
            format!("https://{site}.evil.example/x"),
            format!("https://evil.example/{site}"),
            format!("https://user@www.{site}/x"),
            format!("https://www.{site}:8443/x"),
            format!("javascript://www.{site}/%0aalert(1)"),
            format!("https://www.{site}/a b"),
            format!("https://www.{site}/\"onx"),
            format!("https://.{site}/x"),
            format!("https://a..{site}/x"),
            format!("https://a%2fb.{site}/x"),
            format!("https://-a.{site}/x"),
            format!("https://a_b.{site}/x"),
            format!("https://{}.{site}/x", "a".repeat(64)),
        ] {
            assert_eq!(moomoo_link(&bad), None, "{bad}");
        }
    }

    #[test]
    fn a_time_in_seconds_or_milliseconds_reads_the_same() {
        assert_eq!(published_ms(&json!(1765700000)), Some(1765700000000));
        assert_eq!(published_ms(&json!(1765700000000_i64)), Some(1765700000000));
        assert_eq!(published_ms(&json!("1765700000")), Some(1765700000000));
        assert_eq!(published_ms(&json!(0)), None);
        assert_eq!(published_ms(&json!(null)), None);
    }

    #[test]
    fn the_wall_lets_through_only_the_news_search() {
        let q = query("BRK.B", Kind::Notices).unwrap();
        assert_eq!(news_gate("GET", PATH, &q), Ok(()));
        assert!(news_gate("POST", PATH, &q).is_err());
        assert!(news_gate("GET", "/news_search/../x", &q).is_err());
        assert!(news_gate("GET", PATH, &format!("{q}&extra=1")).is_err());
        assert!(news_gate("GET", PATH, &format!("{q}&size=50")).is_err());
        assert!(news_gate("GET", PATH, "keyword=AAPL").is_err());
        assert!(
            news_gate(
                "GET",
                PATH,
                "keyword=A%26B&size=20&news_type=1&lang=en&sort_type=2"
            )
            .is_err()
        );
        assert_eq!(query("A/B", Kind::News), None);
        assert_eq!(query("", Kind::News), None);
        assert_eq!(query("../x", Kind::News), None);
    }

    #[test]
    fn a_refusal_or_a_bad_answer_is_said_and_a_429_holds_every_search() {
        let f = FakeNews::default();
        f.answer(429, json!({}));
        let c = f.client();
        let e = c.search("AAPL", Kind::News).unwrap_err();
        assert!(matches!(e, Fail::Held(_)), "{e}");
        let e = c.search("MSFT", Kind::News).unwrap_err();
        assert!(e.words().contains("held back"), "{e}");
        assert_eq!(f.asked().len(), 1);

        let f = FakeNews::default();
        f.answer(
            200,
            json!({"code": 7, "message": "secret words", "data": []}),
        );
        let e = f.client().search("AAPL", Kind::News).unwrap_err();
        assert_eq!(e.words(), "Moomoo's news search answered code 7");
        let f = FakeNews::default();
        f.answer(503, json!({}));
        assert!(
            f.client()
                .search("AAPL", Kind::News)
                .unwrap_err()
                .words()
                .contains("HTTP 503")
        );
        let f = FakeNews::default();
        f.fail("Moomoo's news search could not be reached (Dns)");
        assert!(f.client().search("AAPL", Kind::News).is_err());
    }

    #[test]
    fn the_pace_caps_searches_a_minute() {
        let f = FakeNews::default();
        f.answer(200, json!({"code": 0, "data": []}));
        let c = f.client();
        for _ in 0..NEWS_PER_MINUTE {
            c.search("AAPL", Kind::News).unwrap();
        }
        assert!(matches!(
            c.search("AAPL", Kind::News).unwrap_err(),
            Fail::Held(_)
        ));
        assert_eq!(f.asked().len(), NEWS_PER_MINUTE);
        const { assert!(NEWS_PER_MINUTE <= 30) };
    }

    #[test]
    fn a_test_build_reaches_no_news_address() {
        assert_eq!(news_base(), "http://127.0.0.1:9");
    }

    #[test]
    fn kinds_read_their_words_and_codes() {
        for k in Kind::ALL {
            assert_eq!(Kind::from_word(k.word()), Some(k));
        }
        assert_eq!(Kind::from_word("filings"), None);
        assert_eq!(Kind::ALL.map(Kind::code), [1, 2, 3]);
    }
}
