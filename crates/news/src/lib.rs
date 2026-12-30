pub mod alpaca;
pub mod edgar;
pub mod finnhub;
pub mod marketnews;
pub mod score;
pub mod sec;
pub mod wirealpha;

use anyhow::{Result, bail};
use chrono::{DateTime, NaiveDate, NaiveTime, TimeZone, Utc};
use serde::Serialize;

pub const HEADLINE_MAX: usize = 300;
pub const LINK_MAX: usize = 500;
pub const FEED_MAX_BYTES: usize = 2_000_000;
pub const HALTS_MAX_BYTES: usize = 8_000_000;

pub const FED: &str = "FED";
pub const OIL: &str = "OIL";
pub const MARKETS: &str = "MARKETS";
pub const TOPICS: &[&str] = &[MARKETS, FED, OIL];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeedKind {
    Rss,
    NasdaqHalts,
}

#[derive(Debug, Clone, Copy)]
pub struct Feed {
    pub code: &'static str,
    pub name: &'static str,
    pub url: &'static str,
    pub kind: FeedKind,
    pub topics: &'static [&'static str],
    pub every_secs: u64,
    pub terms_url: &'static str,
    pub terms: &'static str,
    pub home: &'static str,
}

pub const FEEDS: &[Feed] = &[
    Feed {
        code: "FRB",
        name: "Federal Reserve Board press releases",
        url: "https://www.federalreserve.gov/feeds/press_all.xml",
        kind: FeedKind::Rss,
        topics: &[FED],
        every_secs: 600,
        terms_url: "https://www.federalreserve.gov/disclaimer.htm",
        terms: "public domain; may be copied and distributed without permission; cite the Board as the source",
        home: "https://www.federalreserve.gov/newsevents/pressreleases.htm",
    },
    Feed {
        code: "FRB-MP",
        name: "Federal Reserve Board press releases: monetary policy",
        url: "https://www.federalreserve.gov/feeds/press_monetary.xml",
        kind: FeedKind::Rss,
        topics: &[FED],
        every_secs: 600,
        terms_url: "https://www.federalreserve.gov/disclaimer.htm",
        terms: "public domain; may be copied and distributed without permission; cite the Board as the source",
        home: "https://www.federalreserve.gov/newsevents/pressreleases.htm",
    },
    Feed {
        code: "ECB",
        name: "European Central Bank press releases",
        url: "https://www.ecb.europa.eu/rss/press.html",
        kind: FeedKind::Rss,
        topics: &[FED],
        every_secs: 900,
        terms_url: "https://www.ecb.europa.eu/services/disclaimer/html/index.en.html",
        terms: "may be reproduced if shown accurately with the ECB cited as the source; robots.txt asks 5 s between requests",
        home: "https://www.ecb.europa.eu/press/html/index.en.html",
    },
    Feed {
        code: "NASDAQ-HALTS",
        name: "Nasdaq Trader trade halts",
        url: "https://www.nasdaqtrader.com/rss.aspx?feed=tradehalts",
        kind: FeedKind::NasdaqHalts,
        topics: &[],
        every_secs: 60,
        terms_url: "https://www.nasdaqtrader.com/content/administrationsupport/agreementstrading/THRSSFeedTermsCond.pdf",
        terms: "a free service; shown unedited; query at most once a minute",
        home: "https://www.nasdaqtrader.com/Trader.aspx?id=TradeHalts",
    },
];

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Headline {
    pub published_at: DateTime<Utc>,
    pub source: String,
    pub headline: String,
    pub link: Option<String>,
    pub symbols: Vec<String>,
    /// The stocks the story is on by its source's own word, the first the most: see `about`.
    #[serde(skip)]
    pub about: Vec<String>,
    pub topics: Vec<String>,
    pub key: String,
}

pub fn invisible(c: char) -> bool {
    matches!(c,
        '\u{00AD}' | '\u{061C}' | '\u{180E}' | '\u{FEFF}'
        | '\u{200B}'..='\u{200F}'
        | '\u{202A}'..='\u{202E}'
        | '\u{2060}'..='\u{2064}'
        | '\u{2066}'..='\u{2069}')
}

pub fn clean_text(s: &str) -> String {
    let one: String = s
        .chars()
        .filter(|c| !invisible(*c))
        .map(|c| {
            if c.is_control() || c.is_whitespace() {
                ' '
            } else {
                c
            }
        })
        .collect();
    let words: Vec<&str> = one.split(' ').filter(|w| !w.is_empty()).collect();
    let joined = words.join(" ");
    if joined.chars().count() > HEADLINE_MAX {
        let mut t: String = joined.chars().take(HEADLINE_MAX - 1).collect();
        t.push('…');
        t
    } else {
        joined
    }
}

/// IBKR's headlines start with a block of metadata in braces
/// (`{A:800015:L:en:K:0.84:C:0.83}`); the headline is what follows.
pub fn clean_ibkr_headline(s: &str) -> String {
    let t = s.trim_start();
    let rest = match t.strip_prefix('{').and_then(|r| r.split_once('}')) {
        Some((meta, rest)) if meta.len() < 200 && !meta.contains('{') => rest,
        _ => t,
    };
    clean_text(rest)
}

pub fn safe_link(raw: &str, base: Option<&str>) -> Option<String> {
    let s = raw.trim();
    if s.is_empty() || s.len() > LINK_MAX {
        return None;
    }
    if s.chars()
        .any(|c| c.is_control() || c.is_whitespace() || c == '"' || c == '<' || c == '>')
    {
        return None;
    }
    let abs = if s.starts_with('/') && !s.starts_with("//") {
        let b = base?.trim_end_matches('/');
        format!("{b}{s}")
    } else {
        s.to_string()
    };
    let lower = abs.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))?;
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    if host.is_empty()
        || !host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || ".-:".contains(c))
    {
        return None;
    }
    Some(abs)
}

pub fn host_of(url: &str) -> Option<String> {
    let lower = url.trim().to_ascii_lowercase();
    let rest = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))?;
    let host = rest.split(['/', '?', '#']).next()?.split(':').next()?;
    (!host.is_empty()).then(|| host.to_string())
}

pub fn same_site(link: &str, feed_url: &str) -> bool {
    let site = |h: &str| {
        let parts: Vec<&str> = h.split('.').collect();
        parts[parts.len().saturating_sub(2)..].join(".")
    };
    match (host_of(link), host_of(feed_url)) {
        (Some(a), Some(b)) => site(&a) == site(&b),
        _ => false,
    }
}

fn words_of(s: &str) -> String {
    let w: String = s
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    format!(" {} ", w.split_whitespace().collect::<Vec<_>>().join(" "))
}

const FED_WORDS: &[&str] = &[
    "fed",
    "fomc",
    "federal reserve",
    "powell",
    "rate cut",
    "rate cuts",
    "rate hike",
    "rate hikes",
    "interest rate",
    "interest rates",
    "monetary policy",
    "central bank",
    "central banks",
    "ecb",
    "discount rate",
    "treasury yields",
    "bond yields",
];
const OIL_WORDS: &[&str] = &[
    "oil",
    "crude",
    "opec",
    "brent",
    "wti",
    "gasoline",
    "natural gas",
    "refinery",
    "refiners",
    "petroleum",
    "energy prices",
];
const MARKET_WORDS: &[&str] = &[
    "stocks",
    "stock market",
    "markets",
    "market",
    "s p 500",
    "nasdaq",
    "dow",
    "wall street",
    "equities",
    "treasuries",
    "yields",
    "etf",
    "etfs",
    "indexes",
    "rally",
    "selloff",
    "sell off",
    "futures",
];

pub fn topics_for(headline: &str, source_topics: &[&str]) -> Vec<String> {
    let w = words_of(headline);
    let has = |list: &[&str]| list.iter().any(|k| w.contains(&format!(" {k} ")));
    let mut out: Vec<String> = vec![];
    for t in TOPICS {
        let by_words = match *t {
            FED => has(FED_WORDS),
            OIL => has(OIL_WORDS),
            _ => has(MARKET_WORDS),
        };
        if by_words || source_topics.contains(t) {
            out.push(t.to_string());
        }
    }
    out
}

pub fn symbols_in(headline: &str, known: &[String]) -> Vec<String> {
    let toks: Vec<&str> = headline
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '$'))
        .map(|t| t.trim_start_matches('$').trim_end_matches('.'))
        .collect();
    let mut out: Vec<String> = known
        .iter()
        .filter(|k| k.len() >= 2 && toks.iter().any(|t| t == k))
        .cloned()
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The stocks a story is on: those its headline gives with a US exchange, "(NASDAQ: ABCD)", then
/// the source's own list, those named in the headline first. The rest of `symbols` only stand
/// somewhere in the words, as "AI" may.
pub fn about(headline: &str, symbols: &[String], listed: &[String]) -> Vec<String> {
    let given = headline.match_indices(':').filter_map(|(i, _)| {
        let exchange = headline[..i].rsplit(['(', '[', ',', ';', '/']).next()?;
        let after = headline[i + 1..].trim_start();
        let end = after.find(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '-'));
        let ticker = after[..end.unwrap_or(after.len())].trim_end_matches(['.', '-']);
        (wirealpha::us_exchange(exchange) && symbols.iter().any(|s| s == ticker))
            .then(|| ticker.to_string())
    });
    let named = symbols_in(headline, listed);
    let rest = |in_headline: bool| {
        let named = &named;
        listed
            .iter()
            .filter(move |s| named.contains(s) == in_headline)
            .cloned()
    };
    let mut out: Vec<String> = vec![];
    for s in given.chain(rest(true)).chain(rest(false)) {
        if !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

pub fn parse_date(s: &str) -> Option<DateTime<Utc>> {
    let t = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if let Ok(d) = DateTime::parse_from_rfc2822(&t) {
        return Some(d.with_timezone(&Utc));
    }
    if let Ok(d) = DateTime::parse_from_rfc3339(&t) {
        return Some(d.with_timezone(&Utc));
    }
    None
}

fn child_text<'a>(n: roxmltree::Node<'a, 'a>, name: &str) -> Option<String> {
    n.children()
        .find(|c| c.is_element() && c.tag_name().name() == name)
        .map(|c| {
            c.descendants()
                .filter(|d| d.is_text())
                .filter_map(|d| d.text())
                .collect::<String>()
        })
}

fn halt_time(date: &str, time: &str) -> Option<DateTime<Utc>> {
    let d = NaiveDate::parse_from_str(date.trim(), "%m/%d/%Y").ok()?;
    let hms = time.trim().split('.').next().unwrap_or("");
    let t = NaiveTime::parse_from_str(hms, "%H:%M:%S").ok()?;
    chrono_tz::America::New_York
        .from_local_datetime(&d.and_time(t))
        .earliest()
        .map(|x| x.with_timezone(&Utc))
}

pub const FEED_XML: edgar::XmlLimits = edgar::XmlLimits {
    elements: 50_000,
    depth: 32,
    attrs: 16,
    namespaces: 16,
    cdata: 1_000,
    cdata_bytes: FEED_MAX_BYTES,
    marks: 120_000,
};

pub const HALTS_XML: edgar::XmlLimits = edgar::XmlLimits {
    elements: 300_000,
    depth: 32,
    attrs: 16,
    namespaces: 16,
    cdata: 8_000,
    cdata_bytes: HALTS_MAX_BYTES,
    marks: 600_000,
};

pub fn feed_max_bytes(feed: &Feed) -> usize {
    if feed.kind == FeedKind::NasdaqHalts {
        HALTS_MAX_BYTES
    } else {
        FEED_MAX_BYTES
    }
}

fn feed_limits(feed: &Feed) -> &'static edgar::XmlLimits {
    if feed.kind == FeedKind::NasdaqHalts {
        &HALTS_XML
    } else {
        &FEED_XML
    }
}

pub fn feed_fit<'a>(feed: &Feed, xml: &'a str) -> Result<(std::borrow::Cow<'a, str>, bool)> {
    let cap = feed_max_bytes(feed);
    if xml.len() <= cap || feed.kind != FeedKind::NasdaqHalts {
        return Ok((xml.into(), false));
    }
    let end = xml.as_bytes()[..cap]
        .windows(7)
        .rposition(|w| w == b"</item>")
        .map(|p| p + 7);
    match end {
        Some(e) => Ok((format!("{}</channel></rss>", &xml[..e]).into(), true)),
        None => bail!(
            "{} sent more than {} bytes with no whole halt in them",
            feed.code,
            cap
        ),
    }
}

fn feed_doc<'x>(feed: &Feed, xml: &'x str) -> std::result::Result<roxmltree::Document<'x>, String> {
    let head: String = xml
        .trim_start_matches('\u{feff}')
        .trim_start()
        .chars()
        .take(14)
        .collect::<String>()
        .to_ascii_lowercase();
    if head.starts_with("<!doctype html") || head.starts_with("<html") {
        return Err("it sent a web page, perhaps an error page".into());
    }
    edgar::xml_doc_with(xml, feed_limits(feed)).map_err(|e| match e {
        Ok(words) => words,
        Err(e) => e.to_string(),
    })
}

pub fn parse_feed(feed: &Feed, xml: &str, known: &[String]) -> Result<Vec<Headline>> {
    let doc = feed_xml(feed, xml)?;
    Ok(feed_items(&doc)
        .filter_map(|item| match feed.kind {
            FeedKind::Rss => rss_item(feed, item, known),
            FeedKind::NasdaqHalts => halt_row(item).map(|h| h.headline(feed)),
        })
        .collect())
}

fn feed_xml<'x>(feed: &Feed, xml: &'x str) -> Result<roxmltree::Document<'x>> {
    if xml.len() > feed_max_bytes(feed) {
        bail!(
            "{} sent {} bytes, more than a feed should be",
            feed.code,
            xml.len()
        );
    }
    let doc = match feed_doc(feed, xml) {
        Ok(d) => d,
        Err(e) => bail!("{} did not send a feed ({e})", feed.code),
    };
    let root = doc.root_element().tag_name().name().to_string();
    if root != "rss" && root != "feed" && root != "RDF" {
        bail!("{} did not send a feed (its answer is <{root}>)", feed.code);
    }
    Ok(doc)
}

fn feed_items<'a>(
    doc: &'a roxmltree::Document<'a>,
) -> impl Iterator<Item = roxmltree::Node<'a, 'a>> {
    doc.descendants()
        .filter(|n| n.is_element() && matches!(n.tag_name().name(), "item" | "entry"))
}

/// The trade-halts list as Nasdaq sent it.
#[derive(Debug, Clone)]
pub struct HaltList {
    pub rows: Vec<Halt>,
    /// Rows sent that could not be read.
    pub unread: usize,
    /// When Nasdaq made the list, which is before it was read.
    pub made_at: DateTime<Utc>,
}

/// The trade-halts list, held to its own count and time: one with rows missing, no rows or no time is
/// an error, never a shorter list. `cut`: the text was cut to fit, so its count cannot match.
pub fn parse_halts(feed: &Feed, xml: &str, cut: bool) -> Result<HaltList> {
    let doc = feed_xml(feed, xml)?;
    let channel = doc
        .root_element()
        .children()
        .find(|n| n.tag_name().name() == "channel");
    let head = |name: &str| channel.and_then(|c| child_text(c, name));
    let mut sent = 0;
    let rows: Vec<Halt> = feed_items(&doc)
        .inspect(|_| sent += 1)
        .filter_map(halt_row)
        .collect();
    if sent == 0 {
        bail!("{} sent an empty list", feed.code);
    }
    if rows.is_empty() {
        bail!("{} sent {sent} rows and none could be read", feed.code);
    }
    let says = head("numItems").and_then(|n| n.trim().parse::<usize>().ok());
    match says {
        _ if cut => {}
        Some(n) if n == sent => {}
        Some(n) => bail!("{} sent {sent} rows of a list of {n}", feed.code),
        None => bail!("{} did not say how many rows its list has", feed.code),
    }
    let Some(made_at) = head("pubDate").and_then(|d| parse_date(&d)) else {
        bail!("{} did not say when its list was made", feed.code);
    };
    Ok(HaltList {
        unread: sent - rows.len(),
        rows,
        made_at,
    })
}

fn rss_item(feed: &Feed, item: roxmltree::Node, known: &[String]) -> Option<Headline> {
    let title = clean_text(&child_text(item, "title")?);
    if title.is_empty() {
        return None;
    }
    let raw_link = child_text(item, "link")
        .filter(|l| !l.trim().is_empty())
        .or_else(|| {
            item.children()
                .find(|c| c.is_element() && c.tag_name().name() == "link")
                .and_then(|c| c.attribute("href"))
                .map(str::to_string)
        })
        .unwrap_or_default();
    let base = feed.url.split('/').take(3).collect::<Vec<_>>().join("/");
    let link = safe_link(&raw_link, Some(&base)).filter(|l| same_site(l, feed.url));
    let date = child_text(item, "pubDate")
        .or_else(|| child_text(item, "updated"))
        .or_else(|| child_text(item, "published"))
        .and_then(|d| parse_date(&d))?;
    let guid = child_text(item, "guid").or_else(|| child_text(item, "id"));
    let key = format!(
        "{}|{}",
        feed.code,
        guid.or(link.clone())
            .unwrap_or_else(|| format!("{}|{title}", date.to_rfc3339()))
    );
    let symbols = symbols_in(&title, known);
    Some(Headline {
        published_at: date,
        source: feed.code.to_string(),
        about: about(&title, &symbols, &[]),
        symbols,
        topics: topics_for(&title, feed.topics),
        headline: title,
        link,
        key,
    })
}

/// One row of the trade-halts list.
#[derive(Debug, Clone, PartialEq)]
pub struct Halt {
    pub symbol: String,
    pub name: String,
    pub market: String,
    pub code: String,
    pub halted_at: DateTime<Utc>,
    pub quote_at: Option<DateTime<Utc>>,
    /// When trading resumes. Quotes come back first: a quote time says nothing about trading.
    pub trade_at: Option<DateTime<Utc>>,
    trade_given: String,
    key: String,
}

impl Halt {
    pub fn headline(&self, feed: &Feed) -> Headline {
        let mut headline = format!(
            "HALT {} · {} · {} · reason code {}",
            self.symbol, self.name, self.market, self.code
        );
        if !self.trade_given.is_empty() {
            headline.push_str(&format!(" · resumption trade time {}", self.trade_given));
        }
        Headline {
            published_at: self.halted_at,
            source: feed.code.to_string(),
            headline: clean_text(&headline),
            link: Some(feed.home.to_string()),
            symbols: vec![self.symbol.clone()],
            about: vec![self.symbol.clone()],
            topics: vec![],
            key: format!("{}|{}", feed.code, self.key),
        }
    }
}

fn halt_row(item: roxmltree::Node) -> Option<Halt> {
    let sym = clean_text(&child_text(item, "IssueSymbol")?);
    if sym.is_empty() || sym.len() > 12 {
        return None;
    }
    let name = clean_text(&child_text(item, "IssueName").unwrap_or_default());
    let market = clean_text(&child_text(item, "Market").unwrap_or_default());
    let code = clean_text(&child_text(item, "ReasonCode").unwrap_or_default());
    let date = child_text(item, "HaltDate").unwrap_or_default();
    let time = child_text(item, "HaltTime").unwrap_or_default();
    let halted_at = halt_time(&date, &time)
        .or_else(|| child_text(item, "pubDate").and_then(|d| parse_date(&d)))?;
    let resumed = |n: &str| {
        let day = child_text(item, "ResumptionDate").unwrap_or_default();
        halt_time(&day, &child_text(item, n).unwrap_or_default())
    };
    Some(Halt {
        quote_at: resumed("ResumptionQuoteTime"),
        // A time not after the halt cannot be its end.
        trade_at: resumed("ResumptionTradeTime").filter(|t| *t > halted_at),
        trade_given: clean_text(&child_text(item, "ResumptionTradeTime").unwrap_or_default()),
        key: format!("{sym}|{}|{}", date.trim(), time.trim()),
        symbol: sym,
        name,
        market,
        code,
        halted_at,
    })
}

pub const MARKET_SYMBOLS: &[&str] = &[
    "SPY", "QQQ", "DIA", "IWM", "AAPL", "MSFT", "NVDA", "AMZN", "GOOGL", "META", "TSLA", "JPM",
    "XOM", "GLD", "TLT", "USO",
];

pub fn ibkr_ask(mine: &[String], max: usize) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for s in mine
        .iter()
        .cloned()
        .chain(MARKET_SYMBOLS.iter().map(|s| s.to_string()))
    {
        if out.len() >= max {
            break;
        }
        if !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

pub fn ibkr_headline(
    provider: &str,
    article_id: &str,
    unix: i64,
    raw: &str,
    symbol: &str,
    known: &[String],
) -> Option<Headline> {
    let headline = clean_ibkr_headline(raw);
    if headline.is_empty() {
        return None;
    }
    let at = Utc.timestamp_opt(unix, 0).single()?;
    let mut symbols = symbols_in(&headline, known);
    symbols.push(symbol.to_string());
    symbols.sort();
    symbols.dedup();
    let source_topics: &[&str] = if MARKET_SYMBOLS.contains(&symbol) {
        &[MARKETS]
    } else {
        &[]
    };
    Some(Headline {
        published_at: at,
        source: format!("IBKR:{}", clean_text(provider)),
        topics: topics_for(&headline, source_topics),
        about: about(&headline, &symbols, &[symbol.to_string()]),
        headline,
        link: None,
        symbols,
        key: format!("IBKR|{}", clean_text(article_id)),
    })
}

pub const STORY_MAX: usize = 60_000;
pub const SUMMARY_MAX: usize = 600;

fn entity(name: &str) -> Option<char> {
    if let Some(n) = name.strip_prefix('#') {
        let code = match n.strip_prefix(['x', 'X']) {
            Some(h) => u32::from_str_radix(h, 16).ok()?,
            None => n.parse().ok()?,
        };
        return char::from_u32(code).filter(|c| *c != '\0');
    }
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        "ndash" => '–',
        "mdash" => '—',
        "lsquo" => '‘',
        "rsquo" => '’',
        "ldquo" => '“',
        "rdquo" => '”',
        "hellip" => '…',
        "bull" => '•',
        "middot" => '·',
        "copy" => '©',
        "reg" => '®',
        "trade" => '™',
        "euro" => '€',
        "pound" => '£',
        "yen" => '¥',
        "cent" => '¢',
        "deg" => '°',
        "times" => '×',
        "frac12" => '½',
        "frac14" => '¼',
        "frac34" => '¾',
        _ => return None,
    })
}

const DROPPED: &[&str] = &[
    "script", "style", "head", "title", "noscript", "template", "iframe", "object", "svg",
];
const BLOCKS: &[&str] = &[
    "p",
    "br",
    "div",
    "li",
    "ul",
    "ol",
    "tr",
    "table",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "pre",
    "blockquote",
    "hr",
    "section",
    "article",
];

const INLINE: &[&str] = &[
    "html",
    "body",
    "a",
    "abbr",
    "b",
    "big",
    "caption",
    "center",
    "cite",
    "code",
    "col",
    "colgroup",
    "dd",
    "dl",
    "dt",
    "em",
    "figcaption",
    "figure",
    "font",
    "footer",
    "header",
    "i",
    "img",
    "link",
    "main",
    "meta",
    "nav",
    "nobr",
    "q",
    "s",
    "small",
    "span",
    "strike",
    "strong",
    "sub",
    "sup",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "tt",
    "u",
    "wbr",
    "aside",
    "base",
    "label",
    "time",
    "mark",
    "ins",
    "del",
    "address",
    "dfn",
    "kbd",
    "samp",
    "var",
    "bdi",
    "bdo",
    "data",
    "ruby",
    "rt",
    "rp",
    "source",
    "picture",
    "video",
    "audio",
    "track",
    "map",
    "area",
    "form",
    "input",
    "button",
    "select",
    "option",
    "textarea",
    "fieldset",
    "legend",
    "details",
    "summary",
    "menu",
    "embed",
    "param",
    "canvas",
    "dialog",
    "acronym",
    "basefont",
    "marquee",
];

fn is_tag(name: &str) -> bool {
    let namespaced = name.split_once(':').is_some_and(|(ns, local)| {
        !ns.is_empty()
            && !local.is_empty()
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == ':')
    });
    namespaced || INLINE.contains(&name) || DROPPED.contains(&name) || BLOCKS.contains(&name)
}

pub fn plain_text(raw: &str, max: usize) -> String {
    let cs: Vec<char> = raw.chars().collect();
    tidy(&plain_from(&cs, 0, true), max)
}

const LOOKS_PER_CHAR: usize = 4;

fn find_in(cs: &[char], from: usize, pat: &[char], budget: &mut usize) -> Option<usize> {
    let mut k = from;
    while k + pat.len() <= cs.len() {
        if *budget == 0 {
            return None;
        }
        *budget -= 1;
        if cs[k..k + pat.len()] == *pat {
            return Some(k);
        }
        k += 1;
    }
    None
}

fn plain_from(cs: &[char], from: usize, drop: bool) -> String {
    let mut out = String::new();
    let mut i = from;
    let mut skip: Option<(String, usize)> = None;
    let mut budget = cs.len().saturating_mul(LOOKS_PER_CHAR) + 4096;
    while i < cs.len() {
        let c = cs[i];
        if c == '<' {
            let next = cs.get(i + 1).copied();
            if !matches!(next, Some(n) if n.is_ascii_alphabetic() || n == '/' || n == '!' || n == '?')
            {
                if skip.is_none() {
                    out.push('<');
                }
                i += 1;
                continue;
            }
            if next == Some('!') || next == Some('?') {
                let end = if cs[i + 1..].starts_with(&['!', '-', '-']) {
                    find_in(cs, i + 4, &['-', '-', '>'], &mut budget).map(|e| e + 3)
                } else {
                    find_in(cs, i + 2, &['>'], &mut budget).map(|e| e + 1)
                };
                match end {
                    Some(e) => i = e,
                    None => {
                        if skip.is_none() {
                            out.push('<');
                        }
                        i += 1;
                    }
                }
                continue;
            }
            let mut tag = String::new();
            let mut quote: Option<char> = None;
            let mut j = i + 1;
            let mut closed = false;
            while j < cs.len() && budget > 0 {
                budget -= 1;
                let d = cs[j];
                match quote {
                    Some(q) if d == q => quote = None,
                    Some(_) => {}
                    None if d == '"' || d == '\'' => quote = Some(d),
                    None if d == '>' => {
                        closed = true;
                        break;
                    }
                    None => tag.push(d),
                }
                j += 1;
            }
            if !closed {
                if skip.is_none() {
                    out.push('<');
                }
                i += 1;
                continue;
            }
            let closing = tag.starts_with('/');
            let raw: String = tag
                .trim_start_matches('/')
                .chars()
                .take_while(|c| !c.is_whitespace() && *c != '/')
                .collect();
            let name = raw.to_ascii_lowercase();
            let ticker = raw.contains(':') && !raw.chars().any(|c| c.is_ascii_lowercase());
            if let Some((until, _)) = &skip {
                if closing && name == *until {
                    skip = None;
                }
                i = j + 1;
                continue;
            }
            if ticker || !is_tag(&name) {
                out.extend(&cs[i..=j]);
                i = j + 1;
                continue;
            }
            if drop
                && !closing
                && DROPPED.contains(&name.as_str())
                && !tag.trim_end().ends_with('/')
            {
                skip = Some((name, j + 1));
                i = j + 1;
                continue;
            }
            if BLOCKS.contains(&name.as_str()) {
                out.push_str(if name == "br" { "\n" } else { "\n\n" });
            }
            i = j + 1;
            continue;
        }
        if skip.is_some() {
            i += 1;
            continue;
        }
        i += 1;
        if c == '&' {
            let mut name = String::new();
            let mut ended = false;
            while let Some(&n) = cs.get(i) {
                if n == ';' {
                    i += 1;
                    ended = true;
                    break;
                }
                if !(n.is_ascii_alphanumeric() || n == '#') || name.len() > 10 {
                    break;
                }
                name.push(n);
                i += 1;
            }
            match entity(&name).filter(|_| ended) {
                Some(e) => out.push(e),
                None => {
                    out.push('&');
                    out.push_str(&name);
                    if ended {
                        out.push(';');
                    }
                }
            }
            continue;
        }
        out.push(c);
    }
    if let Some((_, start)) = skip {
        out.push_str(&plain_from(cs, start, false));
    }
    out
}

fn tidy(s: &str, max: usize) -> String {
    let mut paras: Vec<String> = vec![];
    let mut cur: Vec<String> = vec![];
    for line in s.replace("\r\n", "\n").replace('\r', "\n").split('\n') {
        let l: String = line
            .chars()
            .filter(|c| !invisible(*c))
            .map(|c| {
                if c.is_control() || c.is_whitespace() {
                    ' '
                } else {
                    c
                }
            })
            .collect::<String>()
            .split(' ')
            .filter(|w| !w.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        if l.is_empty() {
            if !cur.is_empty() {
                paras.push(cur.join("\n"));
                cur.clear();
            }
        } else {
            cur.push(l);
        }
    }
    if !cur.is_empty() {
        paras.push(cur.join("\n"));
    }
    let all = paras.join("\n\n");
    if all.chars().count() > max {
        let mut t: String = all.chars().take(max.saturating_sub(1)).collect();
        t.push('…');
        t
    } else {
        all
    }
}

pub fn summary_of(raw: &str, headline: &str) -> Option<String> {
    let s = plain_text(raw, usize::MAX);
    let one = clean_text_max(&s, SUMMARY_MAX);
    let same = |a: &str, b: &str| words_of(a) == words_of(b);
    (!one.is_empty() && !same(&one, headline)).then_some(one)
}

pub(crate) fn clean_text_max(s: &str, max: usize) -> String {
    let s: String = s.chars().filter(|c| !invisible(*c)).collect();
    let words: Vec<String> = s
        .split(|c: char| c.is_control() || c.is_whitespace())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect();
    let joined = words.join(" ");
    if joined.chars().count() > max {
        let mut t: String = joined.chars().take(max - 1).collect();
        t.push('…');
        t
    } else {
        joined
    }
}

pub fn parse_feed_with_summaries(
    feed: &Feed,
    xml: &str,
    known: &[String],
) -> Result<Vec<(Headline, Option<String>)>> {
    let items = parse_feed(feed, xml, known)?;
    if feed.kind != FeedKind::Rss {
        return Ok(items.into_iter().map(|h| (h, None)).collect());
    }
    let doc = feed_doc(feed, xml)
        .map_err(|e| anyhow::anyhow!("{} did not send a feed ({e})", feed.code))?;
    let mut by_key: std::collections::HashMap<String, String> = Default::default();
    for item in doc
        .descendants()
        .filter(|n| n.is_element() && matches!(n.tag_name().name(), "item" | "entry"))
    {
        let Some(h) = rss_item(feed, item, known) else {
            continue;
        };
        if let Some(s) = child_text(item, "description")
            .or_else(|| child_text(item, "summary"))
            .and_then(|d| summary_of(&d, &h.headline))
        {
            by_key.insert(h.key, s);
        }
    }
    Ok(items
        .into_iter()
        .map(|h| {
            let s = by_key.get(&h.key).cloned();
            (h, s)
        })
        .collect())
}

pub fn ibkr_story_ref(source: &str, key: &str) -> Option<(String, String)> {
    let provider = source.strip_prefix("IBKR:")?;
    let id = key.strip_prefix("IBKR|")?;
    let plain = |s: &str, most: usize| {
        !s.is_empty()
            && s.len() <= most
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || "$-_.:".contains(c))
    };
    (plain(provider, 20) && plain(id, 80)).then(|| (provider.to_string(), id.to_string()))
}

pub fn part_of(headline: &str) -> (&str, u32) {
    let t = headline.trim_end();
    if let Some(rest) = t.strip_suffix('-')
        && let Some(i) = rest.rfind(" -")
        && let Ok(n) = rest[i + 2..].parse::<u32>()
        && n >= 2
    {
        return (rest[..i].trim_end(), n);
    }
    (t, 1)
}

pub const PART_STEM_WORDS: usize = 4;
pub const PART_STEM_CHARS: usize = 20;

pub fn next_part(key: &str, headline: &str, same_minute: &[(String, String)]) -> Option<String> {
    let (stem, n) = part_of(headline);
    if stem.is_empty() {
        return None;
    }
    let long = |s: &str| {
        s.split_whitespace().count() >= PART_STEM_WORDS && s.chars().count() >= PART_STEM_CHARS
    };
    let mut fits: Vec<&String> = same_minute
        .iter()
        .filter(|(k, h)| {
            let (s, m) = part_of(h);
            k != key && m == n + 1 && long(s) && stem.starts_with(s)
        })
        .map(|(k, _)| k)
        .collect();
    fits.sort();
    fits.iter()
        .find(|k| k.as_str() > key)
        .or(fits.first())
        .map(|k| k.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(f: &str) -> String {
        std::fs::read_to_string(format!("{}/tests/fixtures/{f}", env!("CARGO_MANIFEST_DIR")))
            .unwrap()
    }
    fn feed(code: &str) -> &'static Feed {
        FEEDS.iter().find(|f| f.code == code).unwrap()
    }

    #[test]
    fn the_fed_feed_reads_with_its_mark_cdata_and_entities() {
        let h = parse_feed(feed("FRB-MP"), &fixture("fed_press_monetary.xml"), &[]).unwrap();
        assert_eq!(h.len(), 15);
        assert_eq!(
            h[0].headline,
            "Minutes of the Board's discount rate meetings on October 19 and October 28, 2026"
        );
        assert_eq!(
            h[0].link.as_deref(),
            Some("https://www.federalreserve.gov/newsevents/pressreleases/monetary20261124a.htm")
        );
        assert_eq!(h[0].published_at.to_rfc3339(), "2026-11-24T19:00:00+00:00");
        assert!(h.iter().all(|x| x.topics.contains(&FED.to_string())));
        let all = parse_feed(feed("FRB"), &fixture("fed_press_all.xml"), &[]).unwrap();
        assert_eq!(all.len(), 20);
    }

    #[test]
    fn the_ecb_feed_reads_with_its_offset_dates_and_double_slashes() {
        let h = parse_feed(feed("ECB"), &fixture("ecb_press.xml"), &[]).unwrap();
        assert!(!h.is_empty());
        assert_eq!(h[0].published_at.to_rfc3339(), "2026-11-27T14:00:00+00:00");
        assert!(
            h[0].link
                .as_deref()
                .unwrap()
                .starts_with("https://www.ecb.europa.eu//press/")
        );
        assert!(!h[0].headline.starts_with(' '));
    }

    #[test]
    fn nasdaq_halts_read_as_given_with_their_symbol_and_new_york_time() {
        let h = parse_feed(feed("NASDAQ-HALTS"), &fixture("nasdaq_halts.xml"), &[]).unwrap();
        assert_eq!(h.len(), 3);
        assert!(
            h[0].headline
                .starts_with("HALT CHAI · Core AI Hldgs Cmn · NASDAQ · reason code T1"),
            "{}",
            h[0].headline
        );
        assert_eq!(h[0].symbols, ["CHAI"]);
        assert_eq!(h[0].published_at.to_rfc3339(), "2026-11-27T21:50:00+00:00");
        assert_eq!(
            h[0].link.as_deref(),
            Some("https://www.nasdaqtrader.com/Trader.aspx?id=TradeHalts")
        );
    }

    #[test]
    fn a_halts_end_is_its_trade_time_and_never_its_quote_time() {
        let f = feed("NASDAQ-HALTS");
        assert_eq!(f.every_secs, 60);
        let xml = fixture("nasdaq_halts_now.xml");
        let list = parse_halts(f, &xml, false).unwrap();
        assert_eq!((list.rows.len(), list.unread), (8, 0));
        let h = list.rows;
        let of = |s: &str| h.iter().find(|x| x.symbol == s).unwrap();
        let t = |s: &str| Some(s.parse::<DateTime<Utc>>().unwrap());
        let paused = of("ABCD");
        assert_eq!(paused.quote_at, t("2026-11-30T14:32:59Z"));
        assert_eq!(paused.trade_at, None);
        assert_eq!(Some(paused.halted_at), t("2026-11-30T14:32:59Z"));
        assert_eq!(
            (paused.code.as_str(), paused.market.as_str()),
            ("LUDP", "NASDAQ")
        );
        assert_eq!(of("EFGH").trade_at, t("2026-11-30T14:35:31Z"));
        assert_eq!(of("MNOP").trade_at, None);
        // The day as well as the time of a halt from long ago.
        assert_eq!(Some(of("UVWX").halted_at), t("2019-02-22T21:02:01Z"));
        // The stored headline of a row keeps its key when its end is filled in later.
        let ended = xml.replacen(
            "<ndaq:ResumptionQuoteTime>09:32:59</ndaq:ResumptionQuoteTime>\n      <ndaq:ResumptionTradeTime />",
            "<ndaq:ResumptionQuoteTime>09:37:59</ndaq:ResumptionQuoteTime>\n      <ndaq:ResumptionTradeTime>09:42:59</ndaq:ResumptionTradeTime>",
            1,
        );
        let e = parse_halts(f, &ended, false).unwrap().rows;
        let e = e.iter().find(|x| x.symbol == "ABCD").unwrap();
        assert_eq!(e.trade_at, t("2026-11-30T14:42:59Z"));
        assert_eq!(e.headline(f).key, paused.headline(f).key);
        assert!(
            e.headline(f)
                .headline
                .ends_with("resumption trade time 09:42:59")
        );
    }

    #[test]
    fn a_halts_list_is_held_to_its_own_count_and_time() {
        let f = feed("NASDAQ-HALTS");
        let xml = fixture("nasdaq_halts_now.xml");
        let list = parse_halts(f, &xml, false).unwrap();
        // The list's own time, not a row's.
        assert_eq!(list.made_at.to_rfc3339(), "2026-11-30T14:34:00+00:00");
        let why = |xml: &str, cut| parse_halts(f, xml, cut).unwrap_err().to_string();
        let count = "<ndaq:numItems>8</ndaq:numItems>";
        let made = "<pubDate>Mon, 30 Nov 2026 14:34:00 GMT</pubDate>";
        assert!(xml.contains(count) && xml.contains(made));
        assert_eq!(
            why(
                &xml.replace(count, "<ndaq:numItems>9</ndaq:numItems>"),
                false
            ),
            "NASDAQ-HALTS sent 8 rows of a list of 9"
        );
        assert_eq!(
            why(&xml.replace(count, ""), false),
            "NASDAQ-HALTS did not say how many rows its list has"
        );
        assert_eq!(
            why(&xml.replace(made, ""), false),
            "NASDAQ-HALTS did not say when its list was made"
        );
        assert_eq!(
            why("<rss><channel></channel></rss>", false),
            "NASDAQ-HALTS sent an empty list"
        );
        assert_eq!(
            why(&xml.replace("IssueSymbol", "Ticker"), false),
            "NASDAQ-HALTS sent 8 rows and none could be read"
        );
        // Text cut to fit has fewer rows than its count, and still needs its time.
        let part = xml.replace(count, "<ndaq:numItems>900</ndaq:numItems>");
        assert_eq!(parse_halts(f, &part, true).unwrap().rows.len(), 8);
        assert!(why(&part.replace(made, ""), true).ends_with("when its list was made"));
        // One row that cannot be read never holds up the rest, and is counted.
        let odd = xml.replacen("<ndaq:IssueSymbol>YZAB<", "<ndaq:IssueSymbol><", 1);
        let list = parse_halts(f, &odd, false).unwrap();
        assert_eq!((list.rows.len(), list.unread), (7, 1));
    }

    #[test]
    fn an_error_page_is_said_as_a_web_page() {
        for (code, page) in [
            ("FRB", fixture("not_a_feed.html")),
            (
                "NASDAQ-HALTS",
                "\u{feff}  <HTML><body>Service unavailable</body></HTML>".into(),
            ),
        ] {
            let e = parse_feed(feed(code), &page, &[]).unwrap_err().to_string();
            assert_eq!(
                e,
                format!("{code} did not send a feed (it sent a web page, perhaps an error page)")
            );
        }
    }

    #[test]
    fn an_error_page_is_not_a_feed() {
        let e = parse_feed(feed("FRB"), &fixture("not_a_feed.html"), &[]).unwrap_err();
        assert!(e.to_string().contains("did not send a feed"), "{e}");
        assert!(parse_feed(feed("FRB"), "", &[]).is_err());
        let dtd = "<?xml version=\"1.0\"?><!DOCTYPE r [<!ENTITY a \"aaaaaaaaaa\">]><rss><channel><item><title>&a;&a;</title></item></channel></rss>";
        assert!(parse_feed(feed("FRB"), dtd, &[]).is_err());
    }

    #[test]
    fn a_hostile_feed_is_refused_before_it_is_parsed() {
        let n = 200_000;
        let deep = format!(
            "<rss><channel>{}{}</channel></rss>",
            "<a>".repeat(n),
            "</a>".repeat(n)
        );
        let huge = format!("<rss><channel>{}</channel></rss>", "<a/>".repeat(400_000));
        let cdata = format!(
            "<rss><channel><item><title>{}</title></item></channel></rss>",
            "<![CDATA[x]]>".repeat(5_000)
        );
        for (xml, why) in [
            (&deep, "nested more than 32 deep"),
            (&huge, "more than 50000 elements"),
            (&cdata, "more than 1000 CDATA sections"),
        ] {
            for code in ["FRB", "ECB"] {
                let t = std::time::Instant::now();
                let e = parse_feed(feed(code), xml, &[]).unwrap_err().to_string();
                assert!(
                    e.contains("did not send a feed (the XML was refused: ") && e.contains(why),
                    "{e}"
                );
                let e = parse_feed_with_summaries(feed(code), xml, &[])
                    .unwrap_err()
                    .to_string();
                assert!(e.contains(why), "{e}");
                assert!(t.elapsed() < std::time::Duration::from_secs(2));
            }
        }
    }

    fn halt(i: usize) -> String {
        let blanks: String = (0..23).map(|k| format!("<ndaq:Extra{k} />")).collect();
        format!(
            "<item><title>H{i:05}</title><pubDate>Fri, 27 Nov 2026 05:00:00 GMT</pubDate><ndaq:HaltDate>11/27/2026</ndaq:HaltDate><ndaq:HaltTime>16:50:00.000</ndaq:HaltTime><ndaq:IssueSymbol>H{i:05}</ndaq:IssueSymbol><ndaq:IssueName>Halted Company {i}</ndaq:IssueName><ndaq:Market>NASDAQ</ndaq:Market><ndaq:ReasonCode>T1</ndaq:ReasonCode><ndaq:PauseThresholdPrice /><ndaq:ResumptionDate /><ndaq:ResumptionQuoteTime /><ndaq:ResumptionTradeTime /><description><![CDATA[<table><tr><td>H{i:05}</td><td>Halted Company {i}</td><td>NASDAQ</td><td>T1</td></tr></table>{}]]></description>{blanks}</item>\n",
            " ".repeat(700)
        )
    }

    fn halts_feed(n: usize) -> String {
        let items: String = (0..n).map(halt).collect();
        format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<rss version=\"2.0\" xmlns:ndaq=\"http://www.nasdaqtrader.com/\"><channel><title>NASDAQTrader.com</title>{items}</channel></rss>"
        )
    }

    #[test]
    fn the_halts_feed_reads_a_busy_day_in_full_and_a_longer_one_in_part() {
        let f = feed("NASDAQ-HALTS");
        let one = halt(0);
        assert!((1_300..1_700).contains(&one.len()), "{}", one.len());
        assert_eq!(one.matches("<![CDATA[").count(), 1);
        let (a, rest) = one.split_once("<![CDATA[").unwrap();
        let outside = format!("{a}{}", rest.split_once("]]>").unwrap().1);
        assert_eq!(
            outside.matches('<').count() - outside.matches("</").count(),
            37
        );
        let busy = halts_feed(3_000);
        let t = std::time::Instant::now();
        let (fit, cut) = feed_fit(f, &busy).unwrap();
        assert!(!cut);
        let h = parse_feed_with_summaries(f, &fit, &[]).unwrap();
        assert_eq!(h.len(), 3_000);
        assert!(
            h[2_999].0.headline.starts_with("HALT H02999"),
            "{}",
            h[2_999].0.headline
        );
        assert!(t.elapsed() < std::time::Duration::from_secs(5));

        let long = halts_feed(6_000);
        assert!(long.len() > HALTS_MAX_BYTES);
        assert!(parse_feed(f, &long, &[]).is_err());
        let (fit, cut) = feed_fit(f, &long).unwrap();
        assert!(cut && fit.len() <= HALTS_MAX_BYTES + 20);
        let h = parse_feed(f, &fit, &[]).unwrap();
        assert!((4_500..6_000).contains(&h.len()), "{}", h.len());
        assert!(h[0].headline.starts_with("HALT H00000"));
        let none = format!("<rss><channel>{}", " ".repeat(HALTS_MAX_BYTES + 1));
        assert!(
            feed_fit(f, &none)
                .unwrap_err()
                .to_string()
                .contains("no whole halt")
        );
        assert!(!feed_fit(feed("FRB"), &long).unwrap().1);

        let n = 200_000;
        let deep = format!(
            "<rss><channel>{}{}</channel></rss>",
            "<a>".repeat(n),
            "</a>".repeat(n)
        );
        let huge = format!("<rss><channel>{}</channel></rss>", "<a/>".repeat(400_000));
        let cdata = format!(
            "<rss><channel><item><title>{}</title></item></channel></rss>",
            "<![CDATA[x]]>".repeat(10_000)
        );
        for (xml, why) in [
            (&deep, "nested more than 32 deep"),
            (&huge, "more than 300000 elements"),
            (&cdata, "more than 8000 CDATA sections"),
        ] {
            let t = std::time::Instant::now();
            let e = parse_feed(f, xml, &[]).unwrap_err().to_string();
            assert!(
                e.contains("the XML was refused: ") && e.contains(why),
                "{e}"
            );
            assert!(t.elapsed() < std::time::Duration::from_secs(2));
        }
    }

    #[test]
    fn a_link_is_kept_only_on_the_sources_own_site() {
        let f = "https://www.federalreserve.gov/feeds/press_all.xml";
        assert!(same_site(
            "https://www.federalreserve.gov/newsevents/x.htm",
            f
        ));
        assert!(same_site("https://federalreserve.gov/x", f));
        assert!(!same_site("https://evil.example/federalreserve.gov", f));
        assert!(!same_site("https://federalreserve.gov.evil.example/x", f));
        assert!(!same_site("http://127.0.0.1:8770/ticket?symbol=X", f));
    }

    #[test]
    fn links_are_http_or_https_only() {
        assert_eq!(safe_link("javascript:alert(1)", None), None);
        assert_eq!(safe_link("JAVASCRIPT:alert(1)", None), None);
        assert_eq!(safe_link("data:text/html,<b>x</b>", None), None);
        assert_eq!(safe_link("https://a.example/x\"onmouseover=1", None), None);
        assert_eq!(safe_link("//evil.example/x", None), None);
        assert_eq!(safe_link("ftp://a.example/x", None), None);
        assert_eq!(
            safe_link("https://www.eia.gov/x", None).as_deref(),
            Some("https://www.eia.gov/x")
        );
        assert_eq!(
            safe_link("/pressroom/p.php", Some("https://www.eia.gov")).as_deref(),
            Some("https://www.eia.gov/pressroom/p.php")
        );
        assert_eq!(safe_link("/x", None), None);
    }

    #[test]
    fn headlines_are_one_line_of_text_and_ibkr_metadata_is_dropped() {
        assert_eq!(
            clean_ibkr_headline("{A:800015:L:en:K:0.84:C:0.8359}Trump Trade: who gains"),
            "Trump Trade: who gains"
        );
        assert_eq!(
            clean_ibkr_headline("{A:800015:L:en}SPY ETF Falls 0.5%"),
            "SPY ETF Falls 0.5%"
        );
        assert_eq!(clean_ibkr_headline("No braces here"), "No braces here");
        assert_eq!(clean_text("a\nb\t\u{7}c   d"), "a b c d");
        assert_eq!(clean_text(&"x".repeat(400)).chars().count(), HEADLINE_MAX);
        assert_eq!(
            clean_text("<script>alert(1)</script>"),
            "<script>alert(1)</script>"
        );
    }

    #[test]
    fn topics_and_symbols_are_tagged() {
        let known: Vec<String> = ["GLDM", "QQQ", "A"].iter().map(|s| s.to_string()).collect();
        assert_eq!(topics_for("Powell says the Fed may cut", &[]), [FED]);
        assert_eq!(
            topics_for("Crude oil jumps as OPEC trims output", &[]),
            [OIL]
        );
        assert_eq!(topics_for("Stocks rally on Wall Street", &[]), [MARKETS]);
        assert!(topics_for("Federal Reserve holds; oil and stocks slip", &[]).len() == 3);
        assert!(topics_for("A quiet day for gardening", &[]).is_empty());
        assert!(
            topics_for("Fedora release notes", &[]).is_empty(),
            "whole words only"
        );
        assert_eq!(
            symbols_in("$GLDM inflows rise; QQQ dips", &known),
            ["GLDM", "QQQ"]
        );
        assert!(
            symbols_in("A big day", &known).is_empty(),
            "one letter is never a match"
        );
        assert!(symbols_in("gldm lowercase", &known).is_empty());
        let h = ibkr_headline(
            "DJ-N",
            "DJ-N$1f9",
            1_763_560_800,
            "{A:800015:L:en}SPY ETF Declines 0.7%",
            "SPY",
            &known,
        )
        .unwrap();
        assert_eq!(h.source, "IBKR:DJ-N");
        assert_eq!(h.symbols, ["SPY"]);
        assert!(h.topics.contains(&MARKETS.to_string()));
        assert_eq!(h.link, None);
    }

    #[test]
    fn jeszies_symbols_come_first_and_the_market_fills_the_rest() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let mine = s(&["GLDM", "QQQM", "QQQ", "XLC", "XLY"]);
        let a = ibkr_ask(&mine, 20);
        assert_eq!(a.len(), 20);
        assert_eq!(a[..5], mine[..]);
        assert_eq!(a.iter().filter(|x| *x == "QQQ").count(), 1);
        assert!(a.contains(&"SPY".to_string()) && a.contains(&"USO".to_string()));
        let many: Vec<String> = (0..25).map(|i| format!("S{i:02}")).collect();
        assert_eq!(ibkr_ask(&many, 20), many[..20]);
        assert_eq!(ibkr_ask(&[], 20).len(), MARKET_SYMBOLS.len());
        assert_eq!(MARKET_SYMBOLS.len(), 16);
        let h = ibkr_headline("DJ-N", "x", 1_763_560_800, "Chips slide", "NVDA", &mine).unwrap();
        assert!(h.topics.contains(&MARKETS.to_string()));
        assert_eq!(h.symbols, ["NVDA"]);
    }

    #[test]
    fn a_story_in_html_reaches_the_page_as_plain_text() {
        let html = "<html><head><title>T</title><style>p{color:red}</style></head><body>\
            <script>alert('x')</script><p>Stocks <b>rose</b> &amp; bonds fell &mdash; \
            the Fed&#39;s &#x2019;call&#8217;.</p><p>See <a href=\"javascript:alert(1)\">this \
            page</a> and <a href='https://evil.example/x'>that</a>.<br>Next line.</p>\
            <!-- <p>hidden</p> --><img src=x onerror=alert(1)><noscript>no</noscript>\
            <SCRIPT type=\"text/javascript\">var a = '<p>not text</p>';</SCRIPT>\
            <div>Last &unknown; &lt;b&gt; 3 < 4</div></body></html>";
        let t = plain_text(html, STORY_MAX);
        assert_eq!(
            t,
            "Stocks rose & bonds fell — the Fed's ’call’.\n\nSee this page and that.\nNext line.\n\nLast &unknown; <b> 3 < 4"
        );
        for gone in [
            "alert", "color", "evil", "href", "hidden", "onerror", "not text", "var a",
        ] {
            assert!(!t.contains(gone), "{gone} in {t}");
        }
        assert!(t.contains("<b>"));
    }

    #[test]
    fn plain_text_keeps_its_paragraphs_and_has_a_cap() {
        let s = "  First   paragraph\r\nsame paragraph.\n\n\n\nSecond.\t\u{7}\n";
        assert_eq!(
            plain_text(s, STORY_MAX),
            "First paragraph\nsame paragraph.\n\nSecond."
        );
        let long = "word ".repeat(30_000);
        assert_eq!(plain_text(&long, STORY_MAX).chars().count(), STORY_MAX);
        assert!(plain_text(&long, 10).ends_with('…'));
        assert_eq!(plain_text("a <b", 100), "a <b");
        assert_eq!(plain_text("<script>never closed", 100), "never closed");
    }

    #[test]
    fn hostile_text_cannot_make_plain_text_slow() {
        let n = 2_000_000;
        let shapes = [
            ("<a w ", ""),
            ("<a\"w ", ">"),
            ("<a'w\" ", ""),
            ("<!--w ", ""),
            ("<!w ", ""),
            ("<?w ", ""),
            ("<script>", "<a w "),
        ];
        for (unit, tail) in shapes {
            let text = format!("{}{tail}word", unit.repeat(n / unit.len()));
            let t = std::time::Instant::now();
            let out = plain_text(&text, usize::MAX);
            let took = t.elapsed();
            assert!(took < std::time::Duration::from_secs(5), "{unit}: {took:?}");
            assert!(out.ends_with("word"), "{unit}");
            assert!(out.contains('w'), "{unit}");
        }
        let html = "<p>Up <b class=\"x>y\">3%</b></p>".repeat(50_000);
        let out = plain_text(&html, usize::MAX);
        assert!(!out.contains('<') && out.matches("Up 3%").count() == 50_000);
    }

    #[test]
    fn a_ticker_with_its_exchange_in_angle_brackets_stays() {
        assert_eq!(
            plain_text("Shares of <NYSE:IBM> and <NASDAQ:AAPL> rose", 200),
            "Shares of <NYSE:IBM> and <NASDAQ:AAPL> rose"
        );
        assert_eq!(
            plain_text("<w:WordDocument>Body</w:WordDocument><o:p></o:p>", 200),
            "Body"
        );
    }

    #[test]
    fn plain_text_never_drops_real_words_silently() {
        assert_eq!(
            plain_text(
                "Write to <reporter at the desk> about <SPX> and <b>this</b>.",
                200
            ),
            "Write to <reporter at the desk> about <SPX> and this."
        );
        assert_eq!(
            plain_text("<U.S. stocks> rally", 200),
            "<U.S. stocks> rally"
        );
        assert_eq!(plain_text("<P>Up</P><P>Down</P>", 200), "Up\n\nDown");
        assert_eq!(plain_text("Text<o:p></o:p> stays", 200), "Text stays");
        assert_eq!(plain_text("<?xml version=\"1.0\"?>Hello", 200), "Hello");
        assert_eq!(plain_text("<time>9:30</time> open", 200), "9:30 open");
        assert_eq!(plain_text("<FONT size=2>Small</FONT>", 200), "Small");
        assert_eq!(plain_text("<?never closed", 200), "<?never closed");
        assert_eq!(
            plain_text("Up 3% <unclosed and more words", 200),
            "Up 3% <unclosed and more words"
        );
        assert_eq!(
            plain_text("Text <!-- a comment never closed", 200),
            "Text <!-- a comment never closed"
        );
        assert_eq!(
            plain_text("Before <style>p{} and the rest", 200),
            "Before p{} and the rest"
        );
        assert_eq!(plain_text("<p>a</p><!-- gone --><p>b</p>", 200), "a\n\nb");
        assert_eq!(
            plain_text("<a href=\"x\" title='>'>words</a> stay", 200),
            "words stay"
        );
    }

    #[test]
    fn invisible_direction_marks_are_removed() {
        let s = "Buy\u{202E} now\u{200B} \u{2066}x\u{2069}\u{FEFF}";
        assert_eq!(clean_text(s), "Buy now x");
        assert_eq!(plain_text(s, 100), "Buy now x");
        assert_eq!(summary_of(s, "other"), Some("Buy now x".into()));
        assert!(!clean_ibkr_headline("{A:1}Rates\u{200F} rise").contains('\u{200F}'));
    }

    #[test]
    fn a_short_stem_never_names_another_story_as_its_next_part() {
        let minute = vec![
            ("IBKR|DJ-N$2".to_string(), "U.S. -2-".to_string()),
            ("IBKR|DJ-N$3".to_string(), "U.S. Stocks -2-".to_string()),
        ];
        assert_eq!(
            next_part("IBKR|DJ-N$1", "U.S. Stocks Fall on Rate Fears", &minute),
            None
        );
        let long = vec![(
            "IBKR|DJ-N$4".to_string(),
            "U.S. Stocks Fall on Rate Fears -2-".to_string(),
        )];
        assert_eq!(
            next_part(
                "IBKR|DJ-N$1",
                "U.S. Stocks Fall on Rate Fears as Yields Jump",
                &long
            )
            .as_deref(),
            Some("IBKR|DJ-N$4")
        );
    }

    #[test]
    fn a_kept_ibkr_headline_names_its_story_and_nothing_else_does() {
        assert_eq!(
            ibkr_story_ref("IBKR:DJ-N", "IBKR|DJ-N$1ff0b74d"),
            Some(("DJ-N".into(), "DJ-N$1ff0b74d".into()))
        );
        assert_eq!(ibkr_story_ref("FRB", "FRB|https://x"), None);
        assert_eq!(ibkr_story_ref("IBKR:DJ-N", "BIGDATA|x"), None);
        assert_eq!(ibkr_story_ref("IBKR:DJ-N", "IBKR|a b"), None);
        assert_eq!(ibkr_story_ref("IBKR:", "IBKR|x"), None);
        assert_eq!(ibkr_story_ref("IBKR:DJ-N", "IBKR|x\"/><script>"), None);
    }

    #[test]
    fn dow_jones_parts_follow_one_another() {
        assert_eq!(
            part_of("Iranian Oil Is Trickling Through the U.S. -2-"),
            ("Iranian Oil Is Trickling Through the U.S.", 2)
        );
        assert_eq!(part_of("Up 3-2-1"), ("Up 3-2-1", 1));
        assert_eq!(part_of("A -1-"), ("A -1-", 1));
        let same = |v: &[(&str, &str)]| {
            v.iter()
                .map(|(k, h)| (k.to_string(), h.to_string()))
                .collect::<Vec<_>>()
        };
        let minute = same(&[
            (
                "IBKR|DJ-RTPRO$1ff0c642",
                "Iranian Oil Is Trickling Through the U.S. Blockade of Hormuz -- Commodities Roundup",
            ),
            (
                "IBKR|DJ-RTPRO$1ff0c643",
                "Iranian Oil Is Trickling Through the U.S. -2-",
            ),
            (
                "IBKR|DJ-RTPRO$1ff0c644",
                "Iranian Oil Is Trickling Through the U.S. -3-",
            ),
            ("IBKR|DJ-RTPRO$1ff0c645", "Something else -2-"),
        ]);
        let first =
            "Iranian Oil Is Trickling Through the U.S. Blockade of Hormuz -- Commodities Roundup";
        assert_eq!(
            next_part("IBKR|DJ-RTPRO$1ff0c642", first, &minute).as_deref(),
            Some("IBKR|DJ-RTPRO$1ff0c643")
        );
        assert_eq!(
            next_part(
                "IBKR|DJ-RTPRO$1ff0c643",
                "Iranian Oil Is Trickling Through the U.S. -2-",
                &minute
            )
            .as_deref(),
            Some("IBKR|DJ-RTPRO$1ff0c644")
        );
        assert_eq!(
            next_part(
                "IBKR|DJ-RTPRO$1ff0c644",
                "Iranian Oil Is Trickling Through the U.S. -3-",
                &minute
            ),
            None
        );
        assert_eq!(next_part("IBKR|DJ-N$1", "A headline alone", &minute), None);
    }

    #[test]
    fn a_feeds_summary_is_its_description_only_when_it_says_more() {
        for (code, f) in [
            ("FRB", "fed_press_all.xml"),
            ("FRB-MP", "fed_press_monetary.xml"),
        ] {
            let h = parse_feed_with_summaries(feed(code), &fixture(f), &[]).unwrap();
            assert!(
                !h.is_empty() && h.iter().all(|(_, s)| s.is_none()),
                "{code}"
            );
        }
        let xml = "<rss><channel><item><title>Board announces rule</title>\
            <link>https://www.federalreserve.gov/a.htm</link><pubDate>Tue, 24 Nov 2026 19:00:00 GMT</pubDate>\
            <description><![CDATA[<p>The rule &amp; its <a href=\"https://evil.example\">notes</a>.</p>]]></description>\
            </item></channel></rss>";
        let h = parse_feed_with_summaries(feed("FRB"), xml, &[]).unwrap();
        assert_eq!(h[0].1.as_deref(), Some("The rule & its notes."));
        let e = parse_feed_with_summaries(feed("ECB"), &fixture("ecb_press.xml"), &[]).unwrap();
        assert!(e.iter().all(|(_, s)| s.is_none()));
        let n = parse_feed_with_summaries(feed("NASDAQ-HALTS"), &fixture("nasdaq_halts.xml"), &[])
            .unwrap();
        assert!(n.iter().all(|(_, s)| s.is_none()));
        assert_eq!(
            summary_of("<p>Rates &amp; <script>x</script>more</p>", "Rates"),
            Some("Rates & more".into())
        );
        assert_eq!(summary_of("  ", "x"), None);
    }

    #[test]
    fn dates_from_us_feeds_parse() {
        assert!(parse_date("Fri, 27 Nov 2026  09:00:00 EST").is_some());
        assert!(parse_date("Tue, 24 Nov 2026 19:00:00 GMT").is_some());
        assert!(parse_date("2026-11-27T10:00:00Z").is_some());
        assert!(parse_date("yesterday").is_none());
    }
}
