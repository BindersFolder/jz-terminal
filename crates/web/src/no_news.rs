//! Which headlines are no news of a company, from their words and their source: a notice of a
//! trading halt, a list of stocks, a law firm's advertisement.

use crate::scanner::view::plain_words;

/// A story on more stocks than this is a list.
pub const SYMBOLS_MOST: usize = 4;
const HALTS_FEED: &str = "NASDAQ-HALTS";

/// Words that make a headline a notice of a trading halt.
const HALT_WORDS: &[&str] = &[
    "trading halt",
    "trading halted",
    "shares halted",
    "stock halted",
    "halted on circuit breaker",
    "nasdaq halts",
    "nyse halts",
    "trading resumes",
    "resume trading",
    "resumes trading",
];

/// Words that make a headline a list of stocks.
const LIST_WORDS: &[&str] = &[
    "stocks moving",
    "movers",
    "gainers",
    "losers",
    "stocks to watch",
    "big stocks",
    "stocks trading higher",
    "stocks trading lower",
];

/// Words that make an advertisement by themselves, whoever sends them.
const AD_WORDS: &[&str] = &[
    "shareholder alert",
    "shareholders alert",
    "stockholder alert",
    "investor alert",
    "investors alert",
    "deadline alert",
    "class action alert",
    "investor deadline",
    "shareholder deadline",
    "lead plaintiff",
    "have opportunity to lead",
    "have the opportunity to lead",
    "losses on their investment",
    "investigates claims",
    "investigating claims",
    "secure counsel",
    "investor counsel",
    "shareholder investigation",
    "notice of class action",
    "if you purchased",
    "investigation notice",
    "investigation initiated",
    "opportunity to join",
    "class period",
    "all persons and entities who",
    "who purchased or acquired",
];

/// Words of a case. In a press wire they are a law firm's, unless the headline has CASE_NEWS;
/// a newsroom writes them of news.
const CASE_WORDS: &[&str] = &[
    "class action",
    "class actions",
    "on behalf of investors",
    "on behalf of shareholders",
    "on behalf of stockholders",
    "securities investigation",
    "fraud investigation",
    "securities lawsuit",
];

/// Sources whose own people write the headlines.
const NEWSROOMS: &[&str] = &["ALPACA", "FINNHUB"];

/// Words that make an advertisement of a headline which also names investors or shareholders.
const AD_WORDS_TO_HOLDERS: &[&str] = &[
    "law firm",
    "law offices",
    "attorneys",
    "with losses",
    "with substantial losses",
    "with significant losses",
    "with large losses",
    "lost money",
];

/// Law firms that advertise in the press wires, as `plain_words` spells them.
const AD_FIRMS: &[&str] = &[
    "ademi firm",
    "ademi llp",
    "berger montague",
    "bernstein liebhard",
    "bfa law",
    "bleichmar fonti",
    "block leviton",
    "bragar eagel",
    "brodsky smith",
    "bronstein gewirtz",
    "djs law",
    "edelson lechtzin",
    "faruqi faruqi",
    "frank r cruz",
    "glancy prongay",
    "grabar law",
    "gross law firm",
    "hagens berman",
    "halper sadeh",
    "holzer holzer",
    "howard g smith",
    "johnson fistel",
    "kahn swick",
    "kaskela law",
    "kessler topaz",
    "kirby mcinerney",
    "kuehn law",
    "levi korsinsky",
    "monteverde associates",
    "pomerantz law firm",
    "pomerantz llp",
    "portnoy law",
    "robbins geller",
    "robbins llp",
    "rosen law firm",
    "sbs law",
    "schall law",
    "suewallst",
    "wolf haldenstein",
];

/// What news of a case says: what became of it, or who other than a law firm acts in it.
const CASE_NEWS: &[&str] = &[
    "settle",
    "settles",
    "settled",
    "settlement",
    "dismiss",
    "dismisses",
    "dismissed",
    "dismissal",
    "judge",
    "jury",
    "appeals court",
    "supreme court",
    "certifies",
    "pay",
    "pays",
    "sue",
    "sues",
    "opens",
    "drops",
    "clears",
    "justice department",
];

/// Whether `words`, as `plain_words` spells them, hold any of these.
pub fn says(words: &str, any: &[&str]) -> bool {
    any.iter().any(|w| words.contains(&format!(" {w} ")))
}

/// True for a law firm's advertisement to shareholders. News of a lawsuit or a settlement is none.
pub fn law_firm_ad(headline: &str, source: &str) -> bool {
    // A state's attorney general is no law firm's attorney.
    let w = plain_words(headline).replace(" attorneys general ", " ");
    let holders = says(
        &w,
        &[
            "investor",
            "investors",
            "shareholder",
            "shareholders",
            "stockholders",
        ],
    );
    says(&w, AD_WORDS)
        || says(&w, AD_FIRMS)
        || (holders && says(&w, AD_WORDS_TO_HOLDERS))
        || (says(&w, CASE_WORDS) && !says(&w, CASE_NEWS) && !NEWSROOMS.contains(&source))
}

/// Whether it is a press release on a stock: the wire's own page, whichever source brought it.
/// Law firms' advertisements go over the same wires and are none.
pub fn press_release(n: &store::NewsRow) -> bool {
    let host = n.link.as_deref().and_then(news::host_of);
    let wire = host.is_some_and(|h| {
        let h = h.trim_start_matches("www.");
        h == "accesswire.com" || news::marketnews::wire_name(h).is_some()
    });
    wire && !n.symbols.is_empty() && !law_firm_ad(&n.headline, &n.source)
}

/// Forms in which an insider or a large holder tells the SEC what they own.
const OWNER_FORMS: &[&str] = &[
    "form 144",
    "schedule 13d",
    "schedule 13g",
    "sc 13d",
    "sc 13g",
    "form 13f",
    "13f hr",
];

/// True for a filing about who owns the shares.
fn owner_form(headline: &str, source: &str) -> bool {
    let w = plain_words(headline);
    let filed = source == "SEC" || says(&w, &["sec", "filed", "files", "filing", "insider"]);
    says(&w, OWNER_FORMS)
        || (filed && says(&w, &["form 3", "form 4", "form 5"]))
        || (source == "SEC" && says(&w, &["insider"]))
}

/// Whether a stored headline can be the reason a stock moves: the scanner counts no other.
pub fn is_story(n: &store::NewsRow) -> bool {
    n.symbols.len() <= SYMBOLS_MOST
        && !n.headline.starts_with("HALT ")
        && !no_news(&n.headline, &n.source)
        && !owner_form(&n.headline, &n.source)
        && !says(&plain_words(&n.headline), &["unusual volume"])
}

/// The stock a headline's card in the news ticker is on, with its price and its logo beside it: a
/// US one, that the headline is really on where the source only tags its stories.
pub fn card_stock(n: &store::NewsRow) -> Option<&str> {
    let halt = n.source == HALTS_FEED;
    if !halt && !is_story(n) {
        return None;
    }
    // These two take a release's stocks from its own text.
    let read = matches!(n.source.as_str(), "MARKETNEWS" | "WIREALPHA");
    let sure = halt || read || !news::sec::names_read();
    n.symbols.iter().map(String::as_str).find(|s| {
        us_stock(s)
            && (sure
                || news::marketnews::headline_on(&n.headline, s, news::sec::name_of(s).as_deref()))
    })
}

/// A US stock's symbol, by its form: "BRK.B", and no 005930 or KOTAKBANK.
fn us_stock(s: &str) -> bool {
    let (root, class) = s.split_once('.').unwrap_or((s, "A"));
    let letters = |s: &str, most: usize| {
        (1..=most).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_uppercase())
    };
    letters(root, 5) && letters(class, 2)
}

/// True for a halt notice, a list of stocks or an advertisement: no news of a company.
pub fn no_news(headline: &str, source: &str) -> bool {
    let w = plain_words(headline);
    source == HALTS_FEED
        || says(&w, HALT_WORDS)
        || says(&w, LIST_WORDS)
        || law_firm_ad(headline, source)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_press_release_is_known_by_the_wire_that_carried_it() {
        let row = |headline: &str, link: Option<&str>, symbols: &[&str]| store::NewsRow {
            id: 1,
            published_at: "2026-12-22T14:00:00Z".into(),
            source: "ALPACA".into(),
            headline: headline.into(),
            link: link.map(str::to_string),
            symbols: symbols.iter().map(|s| s.to_string()).collect(),
            topics: vec![],
        };
        let won = "Palm Foods Wins a Contract";
        for wire in [
            "https://www.globenewswire.com/news/1",
            "https://www.businesswire.com/news/1",
            "https://www.prnewswire.com/news/1",
            "https://www.accessnewswire.com/1",
            "https://www.accesswire.com/1",
            "https://www.newsfilecorp.com/release/1",
        ] {
            assert!(press_release(&row(won, Some(wire), &["PLMF"])), "{wire}");
            assert!(!press_release(&row(won, Some(wire), &[])), "{wire}");
        }
        for other in [
            Some("https://www.benzinga.com/news/1"),
            Some("https://notprnewswire.com/1"),
            Some("https://prnewswire.com.example.org/1"),
            None,
        ] {
            assert!(!press_release(&row(won, other, &["PLMF"])), "{other:?}");
        }
        let ad = "Rosen Law Firm Encourages Palm Foods Investors to Act";
        let wire = Some("https://www.prnewswire.com/news/1");
        assert!(!press_release(&row(ad, wire, &["PLMF"])));
    }
    #[test]
    fn a_card_is_only_on_a_us_stock_the_headline_is_on() {
        news::sec::ciks(&serde_json::json!({
            "0": {"cik_str": 1, "ticker": "DOCS", "title": "Doximity, Inc."},
            "1": {"cik_str": 2, "ticker": "TGT", "title": "TARGET CORP"},
            "2": {"cik_str": 3, "ticker": "BRK-B", "title": "BERKSHIRE HATHAWAY INC"},
            "3": {"cik_str": 4, "ticker": "TFC", "title": "TRUIST FINANCIAL CORP"},
            "4": {"cik_str": 5, "ticker": "SPCX", "title": "Space Exploration Technologies Corp"},
            "5": {"cik_str": 6, "ticker": "ASX", "title": "ASE Technology Holding Co., Ltd."},
        }));
        let card = |source: &str, headline: &str, symbols: &[&str]| {
            let row = store::NewsRow {
                id: 1,
                published_at: "2026-12-27T21:01:00Z".into(),
                source: source.into(),
                headline: headline.into(),
                link: None,
                symbols: symbols.iter().map(|s| s.to_string()).collect(),
                topics: vec![],
            };
            card_stock(&row).map(str::to_string)
        };
        let on = |headline: &str, symbols: &[&str]| card("ALPACA", headline, symbols);
        assert_eq!(on("Dr. Martens Launches 2027 Collection", &["DOCS"]), None);
        for good in [
            "Doximity Raises Its Outlook",
            "Why DOCS is up today",
            "Two to watch: Hims & Hers (NYSE: HIMS), Doximity (NYSE: DOCS)",
        ] {
            assert_eq!(
                on(good, &["QQQ", "DOCS"]).as_deref(),
                Some("DOCS"),
                "{good}"
            );
        }
        assert_eq!(on("Analyst lifts price target", &["TGT"]), None);
        let class = on("Berkshire Hathaway buys more", &["BRK.B"]);
        assert_eq!(class.as_deref(), Some("BRK.B"));
        assert_eq!(on("005930 and KOTAKBANK", &["005930", "KOTAKBANK"]), None);
        assert_eq!(
            on("BMW Recalls 106,000 Cars", &["BMW"]),
            None,
            "no US stock"
        );
        assert_eq!(on("Empire Metals Cleared for ASX Listing", &["ASX"]), None);
        let known = on("SpaceX Sells Shares", &["SPCX"]);
        assert_eq!(known.as_deref(), Some("SPCX"));
        // The bank that rates a stock is not the stock.
        let both = &["TFC", "DOCS"];
        let rates = on("Truist Adjusts Price Target on Doximity", both);
        assert_eq!(rates.as_deref(), Some("DOCS"));
        assert_eq!(on("Truist Adjusts Price Target on KB Home", &["TFC"]), None);
        assert_eq!(
            on("Truist Raises Its Dividend", both).as_deref(),
            Some("TFC")
        );
        // A release gives its own stocks; a form or an advertisement is no story.
        let release = "New Drug Launched in China";
        assert_eq!(
            card("MARKETNEWS", release, &["DOCS"]).as_deref(),
            Some("DOCS")
        );
        assert_eq!(card("ALPACA", release, &["DOCS"]), None);
        let ad = "Rosen Law Firm Encourages DOCS Investors to Act";
        assert_eq!(on(ad, &["DOCS"]), None);
        let halt = "HALT DOCS LUDP";
        assert_eq!(card(HALTS_FEED, halt, &["DOCS"]).as_deref(), Some("DOCS"));
    }
}
