use std::sync::OnceLock;

use chrono::{DateTime, Utc};
use regex::Regex;
use serde_json::Value;

use crate::wirealpha::{ticker_ok, us_exchange};
use crate::{Headline, about, clean_text, clean_text_max, safe_link, summary_of, topics_for};

pub const SOURCE: &str = "MARKETNEWS";

/// The press wires asked for, by the domain MarketNewsAPI names them with.
pub const WIRES: &[(&str, &str)] = &[
    ("globenewswire.com", "GlobeNewswire"),
    ("businesswire.com", "Business Wire"),
    ("prnewswire.com", "PR Newswire"),
    ("accessnewswire.com", "ACCESS Newswire"),
    ("newsfilecorp.com", "Newsfile"),
];

const SYMBOLS_MOST: usize = 20;
const EXTRAS_MOST: usize = 600;

pub fn wire_name(domain: &str) -> Option<&'static str> {
    WIRES.iter().find(|w| w.0 == domain).map(|w| w.1)
}

/// What it adds to a story. The first copy of a release comes without the summary and the tone.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Extras {
    /// Written by its AI, one to three sentences. No ticker is ever read from it.
    pub summary: Option<String>,
    /// How the wording sounds, from -1 to 1: the headline's and the text's. For reading only.
    pub tone: [Option<f64>; 2],
    /// Who issued it, and the wire: "Palmfield Foods, Inc. (GlobeNewswire)".
    pub publisher: Option<String>,
}

impl Extras {
    pub fn read(article: &Value) -> Self {
        let text = |v: &Value| {
            let t = clean_text_max(v.as_str().unwrap_or(""), EXTRAS_MOST);
            (!t.is_empty()).then_some(t)
        };
        let score = |of: &str| {
            let s = article["sentiment"][of]["score"].as_f64();
            s.filter(|s| (-1.0..=1.0).contains(s))
        };
        let source = &article["source"];
        let wire = source["domain"].as_str().and_then(wire_name);
        let wire = wire
            .map(str::to_string)
            .or_else(|| text(&source["name"]))
            .or_else(|| text(&source["domain"]));
        let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
        let publisher = match (text(&article["publisher"]), wire) {
            (Some(p), Some(w)) if !same(&p, &w) && source["name"].as_str() != Some(p.as_str()) => {
                Some(format!("{p} ({w})"))
            }
            (p, w) => w.or(p),
        };
        Self {
            summary: text(&article["summary"]),
            tone: [score("headline"), score("body")],
            publisher,
        }
    }

    /// This copy's, and what it leaves out as an earlier one gave it.
    pub fn over(self, was: Self) -> Self {
        Self {
            summary: self.summary.or(was.summary),
            tone: [self.tone[0].or(was.tone[0]), self.tone[1].or(was.tone[1])],
            publisher: self.publisher.or(was.publisher),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub headline: Headline,
    pub summary: Option<String>,
    pub extras: Extras,
    pub outlet: String,
    /// A press release of the five wires, not another publisher's story.
    pub release: bool,
    pub received_minutes: Option<i64>,
    /// The release's text is still to come, and no ticker is given without it.
    pub waits: bool,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Read {
    pub items: Vec<Item>,
    pub other_wires: usize,
    pub unread: usize,
    pub listed: usize,
    pub oldest: Option<DateTime<Utc>>,
    pub newest: Option<DateTime<Utc>>,
    pub next: Option<String>,
    pub delayed_minutes: u64,
}

fn time(v: &Value) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(v.as_str()?)
        .ok()
        .map(|t| t.with_timezone(&Utc))
}

/// The release without its Markdown: `(NYSE: [ABCD](#x))` is `(NYSE: ABCD)`.
fn unmarked(text: &str) -> String {
    static LINK_END: OnceLock<Regex> = OnceLock::new();
    let link_end = LINK_END.get_or_init(|| Regex::new(r"\]\([^)]*\)").expect("a pattern"));
    link_end
        .replace_all(text, "")
        .chars()
        .filter(|c| !matches!(c, '[' | '*' | '\\'))
        .collect()
}

const US_EXCHANGE: &str = r"(?i:NYSE(?:[ -]?(?:American|MKT|Arca|Texas))?|New York Stock Exchange|NASDAQ(?:[ -]?(?:GS|GM|CM|Global(?: Select)?(?: Market)?|Capital(?: Market)?))?(?: Market| Exchange)?|AMEX|CBOE(?: BZX)?|OTC(?: ?QX| ?QB| ?ID|MKTS| ?Markets?| ?Pink(?: Sheets| Current)?| ?PK)?|Pink(?: Sheets)?)";
const TICKER: &str = r"[A-Z][A-Z0-9]{0,5}(?:[./-][A-Z]{1,3})?\b";

/// The tickers a release gives beside a US exchange, "(NYSE American: ABCD)", in their order.
/// MarketNewsAPI's own tags are guesses from words: every ACCESS Newswire release is on ACCS and
/// every "quantum" on QMCO, and a company of another country is given the US stock of its letters.
pub fn given_us(text: &str) -> Vec<String> {
    static GIVEN: OnceLock<(Regex, Regex)> = OnceLock::new();
    let (given, ticker) = GIVEN.get_or_init(|| {
        let quote = r#"["“”'’$]*"#;
        let given = format!(
            r"(?:^|[^A-Za-z]){US_EXCHANGE}[®™]?(?:\s*(?:/|,|and|&|;)\s*[A-Za-z]{{2,12}})?\s*(?i:symbols?|tickers?(?: symbols?)?)?\s*[:：]\s*((?:{quote}{TICKER}{quote}\s*(?:(?:,|and|&|;|/|\|)\s*)*)+)"
        );
        (
            Regex::new(&given).expect("a pattern"),
            Regex::new(TICKER).expect("a pattern"),
        )
    });
    let mut out: Vec<String> = vec![];
    for run in given.captures_iter(text).filter_map(|c| c.get(1)) {
        let mut found: Vec<&str> = ticker.find_iter(run.as_str()).map(|m| m.as_str()).collect();
        // "(NYSE: SA, TSX: SEA)": the run's last word is the next exchange.
        if text[run.end()..].trim_start().starts_with([':', '：']) {
            found.pop();
        }
        for t in found {
            let t = t.replace('/', ".");
            if ticker_ok(&t) && !out.contains(&t) {
                out.push(t);
            }
        }
    }
    out
}

/// Whether the release says `ticker` is its symbol, "under the ticker symbol “ABCD”".
fn given_as_symbol(text: &str, ticker: &str) -> bool {
    static SYMBOL: OnceLock<Regex> = OnceLock::new();
    SYMBOL
        .get_or_init(|| {
            let p = format!(r"(?i:symbols?|tickers?)[^A-Za-z0-9]{{1,4}}({TICKER})");
            Regex::new(&p).expect("a pattern")
        })
        .captures_iter(text)
        .any(|c| &c[1] == ticker)
}

/// Its tags on a US exchange, but none whose letters it also lists in another country.
fn tagged_us_only(article: &Value) -> Vec<String> {
    let listings: Vec<(String, &str)> = article["listings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|l| {
            let symbol = l["symbol"].as_str()?.trim().to_ascii_uppercase();
            Some((symbol, l["exchange"].as_str()?))
        })
        .collect();
    listings
        .iter()
        .filter(|(s, e)| {
            let abroad = |(other, at): &(String, &str)| other == s && !us_exchange(at);
            us_exchange(e) && ticker_ok(s) && !listings.iter().any(abroad)
        })
        .map(|(s, _)| s.clone())
        .collect()
}

/// The tickers of a release: those its own text gives, never its tags alone.
fn release_symbols(article: &Value, text: &str) -> Vec<String> {
    let mut out = given_us(text);
    for t in tagged_us_only(article) {
        if !out.contains(&t) && given_as_symbol(text, &t) {
            out.push(t);
        }
    }
    out.truncate(SYMBOLS_MOST);
    out
}

/// One article of the archive, as a search gives it: from any publisher, and never kept as news.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub id: String,
    pub headline: String,
    pub published_at: DateTime<Utc>,
    pub link: Option<String>,
    /// A release's as its text gives them, another article's as MarketNewsAPI tagged it.
    pub symbols: Vec<String>,
    pub extras: Extras,
}

impl Found {
    fn read(article: &Value) -> Option<Self> {
        let headline = clean_text(article["title"].as_str()?);
        let id = clean_text(article["id"].as_str()?);
        if headline.is_empty() || id.is_empty() || id.len() > 40 {
            return None;
        }
        let symbols = if article["category"] == "crypto" {
            vec![] // its BTC is the coin, the app's BTC is a fund
        } else if article["type"] == "press_release" {
            let part = |of: &str| unmarked(article[of].as_str().unwrap_or(""));
            let text = format!("{headline}\n{}\n{}", part("snippet"), part("body"));
            release_symbols(article, &text)
        } else {
            let mut s = tagged_us_only(article);
            s.truncate(SYMBOLS_MOST);
            s
        };
        let symbols = symbols.iter().map(|s| dotted(s)).collect();
        Some(Self {
            published_at: time(&article["published_at"])?,
            link: article["url"].as_str().and_then(|u| safe_link(u, None)),
            symbols,
            extras: Extras::read(article),
            headline,
            id,
        })
    }
}

/// A share class as the app writes it. MarketNewsAPI's lists have "LEN-B", its docs "LEN.B".
fn dotted(symbol: &str) -> String {
    symbol.trim().to_ascii_uppercase().replace('-', ".")
}

/// A page of the archive and the way to the next one. `None` for an answer that is not a page.
pub fn found(v: &Value) -> Option<(Vec<Found>, Option<String>)> {
    let items = v["data"].as_array()?.iter().filter_map(Found::read);
    let next = v["meta"]["next_cursor"].as_str().map(str::to_string);
    Some((items.collect(), next))
}

/// The tickers most written about and how many articles each has, most first. `None` for an
/// answer that is not such a list.
pub fn trending(v: &Value) -> Option<Vec<(String, u64)>> {
    let mut out: Vec<(String, u64)> = vec![];
    for x in v["data"].as_array()? {
        let symbol = dotted(x["symbol"].as_str().unwrap_or(""));
        if ticker_ok(&symbol)
            && !out.iter().any(|o| o.0 == symbol)
            && let Some(n) = x["articles"].as_u64()
        {
            out.push((symbol, n));
        }
    }
    out.sort_by_key(|o| std::cmp::Reverse(o.1));
    Some(out)
}

pub fn read(v: &Value) -> Read {
    let mut r = Read {
        next: v["meta"]["next_cursor"].as_str().map(str::to_string),
        delayed_minutes: v["meta"]["delayed_minutes"].as_u64().unwrap_or(0),
        ..Default::default()
    };
    for x in v["data"].as_array().into_iter().flatten() {
        r.listed += 1;
        let published = time(&x["published_at"]);
        if let Some(t) = published {
            r.oldest = Some(r.oldest.map_or(t, |o| o.min(t)));
            r.newest = Some(r.newest.map_or(t, |n| n.max(t)));
        }
        let Some(outlet) = x["source"]["domain"].as_str().and_then(wire_name) else {
            r.other_wires += 1;
            continue;
        };
        match item(x, outlet, None) {
            Some(i) => r.items.push(i),
            None => r.unread += 1,
        }
    }
    r
}

/// Words that say what kind of company it is, and that a headline leaves out.
const KIND_WORDS: &[&str] = &[
    "ag",
    "and",
    "co",
    "com",
    "company",
    "companies",
    "corp",
    "corporation",
    "enterprises",
    "group",
    "holding",
    "holdings",
    "inc",
    "incorporated",
    "international",
    "limited",
    "llc",
    "lp",
    "ltd",
    "nv",
    "of",
    "pharma",
    "pharmaceutical",
    "pharmaceuticals",
    "biosciences",
    "biotherapeutics",
    "platforms",
    "plc",
    "sa",
    "sciences",
    "se",
    "solutions",
    "systems",
    "technologies",
    "technology",
    "the",
    "therapeutics",
    "trust",
];
/// Names that are also ordinary words: "price target" is not Target Corp.
const PLAIN_WORDS: &[&str] = &[
    "affirm",
    "american",
    "bill",
    "block",
    "cars",
    "chart",
    "circle",
    "compass",
    "core",
    "energy",
    "figure",
    "first",
    "frontier",
    "gap",
    "general",
    "global",
    "gold",
    "life",
    "match",
    "national",
    "nice",
    "open",
    "progress",
    "progressive",
    "root",
    "service",
    "silver",
    "snap",
    "southern",
    "strategy",
    "target",
    "trade",
    "travelers",
    "united",
    "unity",
    "visa",
    "vital",
];

fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// Whether `headline` names the company the SEC lists as `name`: by the first two words of it, or
/// by the first alone, with a capital, where the second only says what kind of company it is.
fn names_company(headline: &str, name: &str) -> bool {
    let mut name = words(name);
    if name.first().is_some_and(|w| w == "the") {
        name.remove(0);
    }
    let head = words(headline);
    match name.as_slice() {
        [first, second, ..] if !KIND_WORDS.contains(&second.as_str()) => {
            head.windows(2).any(|w| w[0] == *first && w[1] == *second)
        }
        [first, ..] => {
            first.chars().count() >= 3
                && !PLAIN_WORDS.contains(&first.as_str())
                && (headline.split(|c: char| !c.is_alphanumeric()))
                    .any(|w| w.to_lowercase() == *first && w.chars().any(|c| !c.is_lowercase()))
        }
        [] => false,
    }
}

/// Companies that headlines call by a name the SEC's list has not, or by an ordinary word.
const KNOWN_AS: &[(&str, &str)] = &[
    ("C", "Citi"),
    ("CART", "Instacart"),
    ("CRCL", "Circle"),
    ("GOOG", "Google"),
    ("GOOGL", "Google"),
    ("PBR", "Petrobras"),
    ("SPCX", "SpaceX"),
    ("V", "Visa"),
];
/// Tickers that a headline has as words of their own.
const TICKER_WORDS: &[&str] = &["API", "ASX", "BTC", "EPS", "ETH", "IPO", "USA"];

/// What an analyst's headline is about: "Truist Adjusts Price Target on KB Home" is on KB Home.
fn rated(headline: &str) -> &str {
    let low = headline.to_ascii_lowercase();
    let calls = [
        "price target",
        "rating",
        "coverage",
        "downgrades",
        "upgrades",
    ];
    if !calls.iter().any(|c| low.contains(c)) {
        return headline;
    }
    let does = [
        "adjusts",
        "cuts",
        "downgrades",
        "initiates",
        "issues",
        "lowers",
        "maintains",
        "raises",
        "reiterates",
        "revises",
        "updates",
        "upgrades",
    ];
    let after = |v: &&str| low.find(&format!(" {v} ")).map(|at| at + v.len() + 1);
    does.iter()
        .filter_map(after)
        .min()
        .map_or(headline, |at| &headline[at..])
}

/// Whether `headline` is on `ticker` by its own words: it gives the ticker, or names the company the
/// SEC lists as `company`, for which one telling first word is enough. A tag alone is not: Alpaca
/// has Dr. Martens under DOCS, which is Doximity here, and BMW, which is no US stock.
pub fn headline_on(headline: &str, ticker: &str, company: Option<&str>) -> bool {
    let Some(company) = company else {
        return false;
    };
    let headline = rated(headline);
    let has = |word: &str| {
        let whole = |c: char| !(c.is_alphanumeric() || c == '.');
        headline.split(whole).any(|w| w.trim_matches('.') == word)
    };
    let root = ticker.split('.').next().unwrap_or(ticker);
    if headline.contains(&format!("({ticker})"))
        || headline.contains(&format!(": {ticker})"))
        || (ticker.len() >= 3 && !TICKER_WORDS.contains(&ticker) && has(ticker))
        || KNOWN_AS.iter().any(|(t, name)| *t == root && has(name))
    {
        return true;
    }
    let first = words(company).into_iter().find(|w| w != "the");
    names_company(headline, company)
        || first.is_some_and(|f| {
            f.chars().count() >= 4
                && !PLAIN_WORDS.contains(&f.as_str())
                && (headline.split(|c: char| !c.is_alphanumeric()))
                    .any(|w| w.to_lowercase() == f && w.chars().any(char::is_uppercase))
        })
}

/// Whether the story itself bears out MarketNewsAPI's tag `ticker`. Its headline names the company,
/// or its text gives "(PLMF)" and the company's first word: "artificial intelligence (AI)" is not
/// C3.ai.
fn borne_out(ticker: &str, name: &str, headline: &str, text: &str) -> bool {
    names_company(headline, name)
        || (text.contains(&format!("({ticker})"))
            && (words(name).iter().find(|w| *w != "the")).is_some_and(|w| words(text).contains(w)))
}

/// A ticker's company, as the SEC lists it.
pub type NameOf<'a> = &'a dyn Fn(&str) -> Option<String>;

/// One article of the live stream: a release of the five wires as a page gives it, or any other
/// publisher's story, on the tagged stocks whose company, by `name_of`, it really names. Legal
/// notices are law firms' advertisements, and the app reads the SEC's filings itself.
pub fn streamed(article: &Value, name_of: NameOf) -> Option<Item> {
    let source = &article["source"];
    let wire = source["domain"].as_str().and_then(wire_name);
    if let Some(wire) = wire.filter(|_| article["type"] == "press_release") {
        return item(article, wire, None);
    }
    if article["type"] == "legal" || source["domain"] == "sec.gov" {
        return None;
    }
    let name = clean_text_max(source["name"].as_str().unwrap_or(""), 60);
    item(article, &name, Some(name_of))
}

/// `name_of` for a story that is no release of the five wires.
fn item(x: &Value, outlet: &str, name_of: Option<NameOf>) -> Option<Item> {
    let title = clean_text(x["title"].as_str().unwrap_or(""));
    let id = x["id"]
        .as_str()
        .map(clean_text)
        .filter(|i| !i.is_empty() && i.len() <= 40)?;
    let at = time(&x["published_at"]).filter(|_| !title.is_empty())?;
    let snippet = unmarked(x["snippet"].as_str().unwrap_or(""));
    let body = unmarked(x["body"].as_str().unwrap_or(""));
    let text = format!("{title}\n{snippet}\n{body}");
    let mut listed = release_symbols(x, &text);
    if let Some(name_of) = name_of {
        for t in tagged_us_only(x) {
            let named = name_of(&t).is_some_and(|n| borne_out(&t, &n, &title, &text));
            let short = dotted(&t);
            if named && !listed.contains(&short) {
                listed.push(short);
            }
        }
        listed.truncate(SYMBOLS_MOST);
    }
    let mut symbols = listed.clone();
    symbols.sort();
    let told = if body.trim().is_empty() {
        &snippet
    } else {
        &body
    };
    Some(Item {
        waits: name_of.is_none() && body.trim().is_empty() && listed.is_empty(),
        release: name_of.is_none(),
        summary: summary_of(told, &title),
        received_minutes: time(&x["ingested_at"])
            .map(|i| (i - at).num_minutes())
            .filter(|m| *m >= 0),
        headline: Headline {
            published_at: at,
            source: SOURCE.into(),
            topics: topics_for(&title, &[]),
            link: x["url"].as_str().and_then(|u| safe_link(u, None)),
            about: about(&title, &symbols, &listed),
            symbols,
            key: format!("{SOURCE}|{id}"),
            headline: title,
        },
        outlet: outlet.to_string(),
        extras: Extras::read(x),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture() -> Value {
        let t = std::fs::read_to_string(format!(
            "{}/tests/fixtures/marketnews_articles.json",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        serde_json::from_str(&t).unwrap()
    }

    #[test]
    fn a_release_is_read_with_the_tickers_its_own_text_gives() {
        let r = read(&fixture());
        assert_eq!((r.listed, r.items.len()), (7, 5));
        assert_eq!((r.other_wires, r.unread), (1, 1));
        assert_eq!((r.next.as_deref(), r.delayed_minutes), (Some("abc"), 0));
        let a = &r.items[0];
        assert_eq!(a.headline.source, "MARKETNEWS");
        assert_eq!(a.headline.key, "MARKETNEWS|art_1");
        assert_eq!(
            (a.outlet.as_str(), a.received_minutes),
            ("Business Wire", Some(0))
        );
        assert_eq!(a.headline.symbols, ["PLMF"]);
        assert_eq!(a.headline.about, ["PLMF"]);
        assert_eq!(
            a.headline.link.as_deref(),
            Some("https://www.businesswire.com/news/home/1/en/")
        );
        assert_eq!(
            a.summary.as_deref(),
            Some(
                "SPRINGFIELD--(BUSINESS WIRE)--Palmfield Foods, Inc. (Nasdaq: PLMF) today said it agreed to be bought for $7 a share."
            )
        );
        // The wire's own ticker, on all of its releases.
        assert_eq!(r.items[1].outlet, "ACCESS Newswire");
        assert!(r.items[1].headline.symbols.is_empty());
        // CSE:BETR, tagged NASDAQ:BETR too.
        assert_eq!(r.items[2].headline.symbols, ["BETRF"]);
        // No tag at all, but the text gives it.
        assert_eq!(r.items[3].headline.about, ["LISX"]);
        assert_eq!(
            r.items.iter().map(|i| i.waits).collect::<Vec<_>>(),
            [false, false, false, false, true]
        );
        assert_eq!(r.oldest.unwrap().to_rfc3339(), "2026-12-23T12:00:00+00:00");
        assert_eq!(r.newest.unwrap().to_rfc3339(), "2026-12-23T21:05:00+00:00");
    }

    #[test]
    fn the_archive_gives_every_publisher_and_a_release_only_its_own_tickers() {
        let article = |kind: &str, body: &str| {
            json!({"id": "art_9", "type": kind, "title": "Palmfield  Foods is bought", "body": body,
                   "url": "https://www.nasdaq.com/a", "published_at": "2004-03-02T14:00:00Z",
                   "source": {"name": "Nasdaq", "domain": "nasdaq.com"}, "publisher": "Nasdaq",
                   "listings": [{"symbol": "PLMF", "exchange": "NASDAQ"}],
                   "summary": "It is bought.", "sentiment": {"headline": {"score": 0.3}}})
        };
        let one = |a: Value| {
            let v = json!({"data": [a, {"id": "art_8"}], "meta": {"next_cursor": "abc"}});
            let (mut items, next) = found(&v).unwrap();
            assert_eq!((items.len(), next.as_deref()), (1, Some("abc")));
            items.remove(0)
        };
        let f = one(article("news", ""));
        assert_eq!(f.headline, "Palmfield Foods is bought");
        assert_eq!(f.published_at.to_rfc3339(), "2004-03-02T14:00:00+00:00");
        assert_eq!(f.link.as_deref(), Some("https://www.nasdaq.com/a"));
        assert_eq!(f.symbols, ["PLMF"]);
        assert_eq!(f.extras.publisher.as_deref(), Some("Nasdaq"));
        assert_eq!(f.extras.tone, [Some(0.3), None]);
        assert!(one(article("press_release", "")).symbols.is_empty());
        let given = one(article("press_release", "Palmfield (Nasdaq: PLMF)"));
        assert_eq!(given.symbols, ["PLMF"]);
        assert_eq!(found(&json!({"error": "no"})), None);
    }

    #[test]
    fn a_tag_counts_only_where_the_story_names_the_company() {
        let ok = |ticker: &str, name: &str, headline: &str| {
            super::borne_out(ticker, name, headline, headline)
        };
        for (ticker, name, headline) in [
            (
                "RKLB",
                "Rocket Lab Corp",
                "Rocket Lab's Neutron nears its first flight",
            ),
            ("TSLA", "Tesla, Inc.", "Why Tesla stock fell today"),
            (
                "JNJ",
                "JOHNSON & JOHNSON",
                "Johnson & Johnson wins a talc appeal",
            ),
            (
                "COST",
                "COSTCO WHOLESALE CORP /NEW",
                "Costco (COST) beats estimates",
            ),
            (
                "GLD",
                "SPDR GOLD TRUST",
                "Money leaves SPDR Gold Shares (GLD)",
            ),
        ] {
            assert!(ok(ticker, name, headline), "{headline}");
        }
        // Real tags of December 2026 that were wrong, and words that are also names.
        for (ticker, name, headline) in [
            (
                "CARS",
                "Cars.com Inc.",
                "Chinese cars take a third of Mexico's market",
            ),
            (
                "TKLF",
                "Tokyo Lifestyle Ltd",
                "Toyota shares rise as Tokyo stocks climb",
            ),
            (
                "QQQ",
                "INVESCO QQQ TRUST, SERIES 1",
                "Tech stocks end the year on a high",
            ),
            (
                "AI",
                "C3.ai, Inc.",
                "Artificial intelligence (AI) spending doubles",
            ),
            ("TGT", "TARGET CORP", "Analyst lifts price target on Tesla"),
            (
                "AXP",
                "AMERICAN EXPRESS CO",
                "American airlines cancel flights",
            ),
        ] {
            assert!(!ok(ticker, name, headline), "{headline}");
        }
    }

    #[test]
    fn a_story_of_the_stream_keeps_only_the_tickers_its_text_names() {
        let article = |kind: &str, domain: &str, title: &str, body: Value| {
            json!({"id": "art_7", "type": kind, "title": title, "snippet": title, "body": body,
                   "source": {"name": "Some Paper", "domain": domain},
                   "published_at": "2026-12-28T14:00:00Z", "ingested_at": "2026-12-28T14:01:00Z",
                   "listings": [{"symbol": "PLMF", "exchange": "NASDAQ"},
                                {"symbol": "LINE", "exchange": "NASDAQ"}]})
        };
        let deal = "Palmfield Foods (PLMF) is bought, line by line";
        let names = |t: &str| match t {
            "PLMF" => Some("PALMFIELD FOODS, INC.".to_string()),
            "LINE" => Some("Lineage, Inc.".to_string()),
            _ => None,
        };
        let streamed = |a: &Value| super::streamed(a, &names);
        let news = streamed(&article("news", "paper.com", deal, Value::Null)).unwrap();
        assert_eq!((news.release, news.waits), (false, false));
        assert_eq!(news.outlet, "Some Paper");
        assert_eq!(news.headline.symbols, ["PLMF"]);
        assert_eq!(news.headline.about, ["PLMF"]);
        let on = |title: &str| {
            let a = article("news", "paper.com", title, Value::Null);
            streamed(&a).unwrap().headline.symbols
        };
        assert_eq!(on("Oakridge buys Palmfield Foods"), ["PLMF"]);
        assert!(on("Food makers are bought").is_empty(), "a tag is a guess");
        assert!(
            super::streamed(&article("news", "paper.com", deal, Value::Null), &|_| None)
                .unwrap()
                .headline
                .symbols
                .is_empty()
        );
        assert_eq!(
            streamed(&article("legal", "prnewswire.com", deal, Value::Null)),
            None
        );
        assert_eq!(
            streamed(&article("news", "sec.gov", deal, Value::Null)),
            None
        );
        // A release: its text decides, and one without it waits.
        let wire = |body: Value| {
            streamed(&article("press_release", "prnewswire.com", deal, body)).unwrap()
        };
        let whole = wire(json!("(Nasdaq: PLMF)"));
        assert_eq!((whole.release, whole.waits), (true, false));
        assert_eq!(whole.headline.symbols, ["PLMF"]);
        assert_eq!(whole.headline.key, "MARKETNEWS|art_7");
        assert!(wire(Value::Null).waits);
    }

    #[test]
    fn the_most_written_about_tickers_come_most_first() {
        let v = json!({"data": [
            {"symbol": "plmf", "kind": "ticker", "articles": 3},
            {"symbol": "OAKR-B", "kind": "ticker", "articles": 41},
            {"symbol": "PLMF", "kind": "ticker", "articles": 9},
            {"symbol": "not a ticker", "articles": 5},
            {"symbol": "LISX"},
        ]});
        let most = trending(&v).unwrap();
        assert_eq!(most, [("OAKR.B".to_string(), 41), ("PLMF".to_string(), 3)]);
        assert_eq!(trending(&json!({})), None);
    }

    #[test]
    fn tickers_beside_a_us_exchange_are_found_however_they_are_written() {
        for (text, found) in [
            ("Acme (NYSE American: ABCD) said", &["ABCD"][..]),
            ("(NASDAQ:ABCD)(TSX: ABC)", &["ABCD"]),
            ("(TSXV:GPUX)(OTCQB:GPUXF)", &["GPUXF"]),
            ("(NYSE/TSX: BAMX) is", &["BAMX"]),
            ("(NASDAQ: RCEX, ASX: AVHX)", &["RCEX"]),
            ("(NYSE: LUX and HKEX: 6623)", &["LUX"]),
            ("(Nasdaq: ABCD, ABCDW)", &["ABCD", "ABCDW"]),
            ("(NYSE: BRK.A, BRK.B)", &["BRK.A", "BRK.B"]),
            ("(NasdaqGS: OXSX) (“the Company”)", &["OXSX"]),
            ("(Nasdaq: “ABCD”)", &["ABCD"]),
            ("Nasdaq Capital Market:\u{a0}ABCD", &["ABCD"]),
            ("(OTC PK: CLEX) and (OTC QB: BNEX)", &["CLEX", "BNEX"]),
            ("(OTC Pink: ABCDF)", &["ABCDF"]),
            ("(CSE: BETR / OTCQB: BETRF)", &["BETRF"]),
            ("(ASX/TSX: PRUX) is hosting", &[]),
            ("(TSX: ALKX; ASX: ALKX)", &[]),
            ("(Euronext: ABIX)", &[]),
            ("CAR-T therapy at the NYSE", &[]),
            ("Nasdaq: the exchange said", &[]),
            ("(NASDAQ: abcd)", &[]),
        ] {
            assert_eq!(given_us(text), found, "{text}");
        }
        assert_eq!(
            given_us(&unmarked("(NYSE: [**CNSX**](#financial))")),
            ["CNSX"]
        );
    }

    #[test]
    fn a_symbol_told_in_words_counts_only_with_its_tag_and_no_namesake_abroad() {
        let of = |body: &str, listings: Value| {
            let v = json!({"data": [{
                "id": "art_9", "title": "A release", "source": {"domain": "prnewswire.com"},
                "published_at": "2026-12-23T12:00:00Z", "body": body, "listings": listings,
            }]});
            read(&v).items[0].headline.symbols.clone()
        };
        let us = json!([{"symbol": "LVWX", "exchange": "NYSE"}]);
        let both =
            json!([{"symbol": "LVWX", "exchange": "NYSE"}, {"symbol": "LVWX", "exchange": "TSXV"}]);
        let words = "trades under the ticker symbol “LVWX”.";
        assert_eq!(of(words, us.clone()), ["LVWX"]);
        assert!(of(words, both).is_empty());
        assert!(of(words, json!([])).is_empty());
        assert!(of("LVWX is a word here.", us).is_empty());
    }

    #[test]
    fn its_summary_tone_and_publisher_are_read_and_a_later_copy_fills_them_in() {
        let story = |publisher: Value, summary: Value, headline: Value, body: Value| {
            Extras::read(&json!({
                "source": {"name": "Newsfile Corp", "domain": "newsfilecorp.com"},
                "publisher": publisher, "summary": summary,
                "sentiment": {"headline": {"score": headline}, "body": body},
            }))
        };
        let first = story(
            json!("Palmfield Foods"),
            json!(null),
            json!(0.41),
            json!(null),
        );
        assert_eq!(
            first.publisher.as_deref(),
            Some("Palmfield Foods (Newsfile)")
        );
        assert_eq!((&first.summary, first.tone), (&None, [Some(0.41), None]));
        let later = story(
            json!(null),
            json!("It was  bought."),
            json!(7),
            json!({"score": -0.2}),
        );
        assert_eq!(later.publisher.as_deref(), Some("Newsfile"));
        assert_eq!(later.tone, [None, Some(-0.2)], "7 is no score");
        let both = later.over(first);
        assert_eq!(both.summary.as_deref(), Some("It was bought."));
        assert_eq!(both.tone, [Some(0.41), Some(-0.2)]);
        // The wire itself, by either of its names.
        for name in ["Newsfile", "Newsfile Corp"] {
            let x = story(json!(name), json!(""), json!(null), json!(null));
            assert_eq!(x.publisher.as_deref(), Some("Newsfile"));
            assert_eq!(x.summary, None);
        }
        assert_eq!(Extras::read(&json!("x")), Extras::default());
        // Its words give no ticker.
        let v = json!({"data": [{
            "id": "art_9", "title": "A release", "source": {"domain": "prnewswire.com"},
            "published_at": "2026-12-23T12:00:00Z", "body": "No ticker here.",
            "summary": "Acme (Nasdaq: ACMX) did.", "publisher": "Acme (NYSE: ACMY)",
        }]});
        assert!(read(&v).items[0].headline.symbols.is_empty());
    }

    #[test]
    fn a_wrong_shape_reads_as_nothing() {
        for v in [
            json!([]),
            json!({"data": "x"}),
            json!({"error": {"code": "invalid_api_key"}}),
            json!(null),
        ] {
            assert_eq!(read(&v), Read::default());
        }
    }
}
