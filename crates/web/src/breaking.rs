//! Which new headline is breaking news for this trader: a fresh story on a stock held, on AskJ's
//! list or moving on the scanner. It only marks a headline for the screen.

use std::collections::HashSet;

use chrono::{DateTime, Duration, Utc};
use news::Headline;

use crate::no_news::{SYMBOLS_MOST, no_news, says};
use crate::scanner::view::plain_words;

const FRESH_FOR: Duration = Duration::minutes(15);
const AHEAD_MOST: Duration = Duration::minutes(1);
const MARKED_FOR: Duration = Duration::hours(2);

/// Words too common in headlines to tell one story from another.
const COMMON_WORDS: &[&str] = &[
    "about",
    "after",
    "also",
    "amid",
    "analyst",
    "analysts",
    "announce",
    "announced",
    "announces",
    "announcing",
    "april",
    "august",
    "been",
    "business",
    "common",
    "companies",
    "company",
    "corp",
    "corporation",
    "december",
    "february",
    "filed",
    "files",
    "filing",
    "financial",
    "first",
    "fiscal",
    "form",
    "fourth",
    "friday",
    "from",
    "group",
    "have",
    "higher",
    "holdings",
    "incorporated",
    "into",
    "january",
    "july",
    "june",
    "limited",
    "lower",
    "lowered",
    "lowers",
    "maintains",
    "march",
    "market",
    "markets",
    "monday",
    "more",
    "nasdaq",
    "news",
    "november",
    "nyse",
    "october",
    "ordinary",
    "over",
    "press",
    "price",
    "prices",
    "quarter",
    "quarterly",
    "raised",
    "raises",
    "rating",
    "release",
    "report",
    "reported",
    "reporting",
    "reports",
    "results",
    "said",
    "says",
    "second",
    "september",
    "share",
    "shares",
    "stock",
    "stocks",
    "target",
    "targets",
    "than",
    "that",
    "their",
    "third",
    "this",
    "thursday",
    "today",
    "trade",
    "trading",
    "tuesday",
    "under",
    "update",
    "updated",
    "upon",
    "wednesday",
    "when",
    "where",
    "which",
    "while",
    "will",
    "with",
    "year",
    "years",
];

/// What happens to a deal or an offering later is a story of its own: one of these words in one
/// headline and not in the other.
const LATER_STEPS: [&[&str]; 3] = [
    &["prices", "priced", "pricing"],
    &[
        "closes",
        "closed",
        "closing",
        "complete",
        "completes",
        "completed",
        "completion",
        "finalizes",
    ],
    &[
        "terminate",
        "terminates",
        "terminated",
        "termination",
        "withdraws",
        "withdrawn",
        "cancels",
        "canceled",
        "cancelled",
        "postpones",
        "delays",
        "retracts",
        "retracted",
        "denies",
        "rejects",
        "rejected",
        "reverses",
        "suspends",
        "halts",
        "pauses",
        "resolves",
        "resolved",
        "restores",
    ],
];

/// A turn in a story: one of a row's words in the new headline and none of them in the earlier.
const TURNS: [&[&str]; 7] = [
    &["cuts", "lowers", "slashes", "reduces", "trims"],
    &[
        "raises",
        "lifts",
        "hikes",
        "boosts",
        "increases",
        "increased",
        "increase",
    ],
    &[
        "approves",
        "approve",
        "approved",
        "approval",
        "clears",
        "cleared",
        "clearance",
        "authorizes",
        "authorized",
        "authorization",
    ],
    &[
        "declines to",
        "refuses",
        "turns down",
        "vote down",
        "votes down",
        "vote against",
        "votes against",
        "complete response letter",
    ],
    &[
        "agrees",
        "agree",
        "agreed",
        "agreement",
        "accepts",
        "accept",
        "accepted",
    ],
    &[
        "sues", "sue", "sued", "blocks", "block", "blocked", "lawsuit",
    ],
    &[
        "fails",
        "fail",
        "failed",
        "failure",
        "misses",
        "missed",
        "falls short",
        "did not meet",
        "does not meet",
    ],
];

/// Analysts' lines are all alike: only the same words make two of them one story.
const ANALYST_WORDS: &[&str] = &[
    "price target",
    "price targets",
    "upgrade",
    "upgrades",
    "upgraded",
    "downgrade",
    "downgrades",
    "downgraded",
    "initiates coverage",
    "reiterates",
    "buy rating",
    "sell rating",
    "hold rating",
    "neutral rating",
    "overweight rating",
    "underweight rating",
    "outperform rating",
    "underperform rating",
    "equal weight rating",
    "market perform rating",
];

/// An 8-K's headline is the form's own words, the same for many filings: only the link tells two
/// of them apart.
fn form_8k(h: &Headline) -> bool {
    h.source == news::sec::SOURCE && says(&plain_words(&h.headline), &["8 k"])
}

/// The headline as the screen compares two: normHeadline in screen/src/newsstream.ts.
fn norm_headline(headline: &str) -> String {
    const LEADING: &[&str] = &[
        "update",
        "updated",
        "corrected",
        "correction",
        "exclusive",
        "breaking",
        "press",
        "release",
        "news",
    ];
    let t = headline.trim_end();
    let part = t.strip_suffix('-').and_then(|rest| {
        let (stem, n) = rest.rsplit_once(" -")?;
        (n.parse::<u32>().ok()? >= 2).then(|| stem.trim_end())
    });
    let w = plain_words(part.unwrap_or(t));
    let mut w: Vec<&str> = w.split_whitespace().collect();
    while w.len() >= 3 && LEADING.contains(&w[0]) {
        w.remove(0);
    }
    w.join(" ")
}

/// The stories marked in the last two hours: when, the headline and the link.
#[derive(Default)]
pub struct Marked(Vec<(DateTime<Utc>, String, Option<String>)>);

impl Marked {
    pub fn add(&mut self, h: &Headline, now: DateTime<Utc>) {
        self.0.retain(|(at, ..)| now - *at < MARKED_FOR);
        self.0
            .push((now, norm_headline(&h.headline), h.link.clone()));
    }

    fn has(&self, h: &Headline, now: DateTime<Utc>) -> bool {
        let head = norm_headline(&h.headline);
        let by_words = !head.is_empty() && !form_8k(h);
        self.0.iter().any(|(at, was, link)| {
            now - *at < MARKED_FOR
                && ((by_words && *was == head) || (link.is_some() && *link == h.link))
        })
    }
}

/// What the headline alone can say: fresh, and news of a company.
pub fn may_be(h: &Headline, now: DateTime<Utc>) -> bool {
    if !(-AHEAD_MOST..=FRESH_FOR).contains(&(now - h.published_at)) {
        return false;
    }
    (1..=SYMBOLS_MOST).contains(&h.about.len()) && !no_news(&h.headline, &h.source)
}

/// A headline's numbers without their zeros, so $5,000,000 is $5 million. Years do not count.
fn numbers(headline: &str) -> HashSet<String> {
    headline
        .split(|c: char| !(c.is_ascii_digit() || c == ',' || c == '.'))
        .map(|n| n.replace([',', '.'], ""))
        .filter(|n| !(n.len() == 4 && n.starts_with("20")))
        .map(|n| n.trim_matches('0').to_string())
        .filter(|n| !n.is_empty())
        .collect()
}

/// The words of `a` that tell its story, by their first letters: not the ticker, nor the company's
/// name, which is taken to be the words one of the two begins with and the other has too.
fn telling<'a>(a: &'a str, b: &str, symbols: &[String]) -> HashSet<&'a str> {
    let has = |of: &str, w: &str| of.contains(&format!(" {w} "));
    let named = |w: &str| {
        [(a, b), (b, a)].iter().any(|(one, other)| {
            one.split_whitespace()
                .take(3)
                .take_while(|n| has(other, n) && !COMMON_WORDS.contains(n))
                .any(|n| n == w)
        })
    };
    a.split_whitespace()
        .filter(|w| w.len() > 3 && !w.bytes().all(|c| c.is_ascii_digit()))
        .filter(|w| !COMMON_WORDS.contains(w) && !named(w))
        .filter(|w| !symbols.iter().any(|s| s.eq_ignore_ascii_case(w)))
        .map(|w| &w[..w.len().min(5)])
        .collect()
}

/// True when a headline kept earlier tells the same story in its own words: at least half of the
/// shorter one's telling words are in the other, and at least two where it has two.
pub fn told_before(h: &Headline, earlier: &str) -> bool {
    if form_8k(h) {
        return false;
    }
    let (a, b) = (plain_words(&h.headline), plain_words(earlier));
    if a == b {
        return !a.trim().is_empty();
    }
    let steps = |w: &str| LATER_STEPS.map(|s| says(w, s));
    let turned = TURNS.iter().any(|t| says(&a, t) && !says(&b, t));
    if says(&a, ANALYST_WORDS) || says(&b, ANALYST_WORDS) || steps(&a) != steps(&b) || turned {
        return false;
    }
    let (n, m) = (numbers(&h.headline), numbers(earlier));
    if !n.is_empty() && !m.is_empty() && n.is_disjoint(&m) {
        return false;
    }
    let (x, y) = (telling(&a, &b, &h.symbols), telling(&b, &a, &h.symbols));
    let (shorter, both) = (x.len().min(y.len()), x.intersection(&y).count());
    shorter > 0 && both >= shorter.min(2) && 2 * both >= shorter
}

/// The stock this is breaking news on, and why: one the story is on by its own source, a stock
/// held before one on AskJ's list, and that before one moving on the scanner.
pub fn breaking<'a>(
    h: &'a Headline,
    held: &HashSet<String>,
    listed: &HashSet<String>,
    moving: &HashSet<String>,
    marked: &Marked,
    now: DateTime<Utc>,
) -> Option<(&'a str, &'static str)> {
    if !may_be(h, now) || marked.has(h, now) {
        return None;
    }
    let named = |of: &HashSet<String>, why| {
        let s = h.about.iter().find(|s| of.contains(s.as_str()))?;
        Some((s.as_str(), why))
    };
    named(held, "held")
        .or_else(|| named(listed, "list"))
        .or_else(|| named(moving, "scanner"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::no_news::law_firm_ad;
    use chrono::TimeZone;

    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 11, 30, 15, 0, 0).unwrap()
    }

    fn item(headline: &str, symbols: &[&str]) -> Headline {
        Headline {
            published_at: now() - Duration::minutes(2),
            source: "WIREALPHA".into(),
            headline: headline.into(),
            link: Some("https://www.prnewswire.com/made-up-1".into()),
            symbols: symbols.iter().map(|s| s.to_string()).collect(),
            about: symbols.iter().map(|s| s.to_string()).collect(),
            topics: vec![],
            key: "WIREALPHA|made-up-1".into(),
        }
    }

    fn set(symbols: &[&str]) -> HashSet<String> {
        symbols.iter().map(|s| s.to_string()).collect()
    }

    /// Held: PLMF. On AskJ's list: QMVR. Moving on the scanner: PLMF, QMVR and WXYZ.
    fn mark(h: &Headline, marked: &Marked) -> Option<(String, &'static str)> {
        let moving = set(&["PLMF", "QMVR", "WXYZ"]);
        breaking(h, &set(&["PLMF"]), &set(&["QMVR"]), &moving, marked, now())
            .map(|(s, why)| (s.to_string(), why))
    }

    fn new(h: &Headline) -> Option<(String, &'static str)> {
        mark(h, &Marked::default())
    }

    #[test]
    fn only_a_stock_held_listed_or_moving_is_breaking_in_that_order() {
        let contract = |s: &[&str]| item("Palm Foods wins a $40 million supply contract", s);
        assert_eq!(new(&contract(&["PLMF"])), Some(("PLMF".into(), "held")));
        assert_eq!(new(&contract(&["WXYZ"])), Some(("WXYZ".into(), "scanner")));
        assert_eq!(
            new(&contract(&["WXYZ", "PLMF"])),
            Some(("PLMF".into(), "held"))
        );
        let three = contract(&["WXYZ", "QMVR", "PLMF"]);
        assert_eq!(new(&three), Some(("PLMF".into(), "held")));
        let two = contract(&["WXYZ", "QMVR"]);
        assert_eq!(new(&two), Some(("QMVR".into(), "list")));
        assert_eq!(new(&contract(&["ABCD"])), None);
        assert_eq!(new(&contract(&[])), None);

        let mut only_in_its_words = contract(&["ABCD", "PLMF", "WXYZ"]);
        only_in_its_words.about = vec!["ABCD".into()];
        assert_eq!(new(&only_in_its_words), None);
        let mut names_many = contract(&["A", "B", "C", "D", "E", "PLMF"]);
        names_many.about = vec!["PLMF".into()];
        assert!(new(&names_many).is_some(), "a story on one stock");
    }

    #[test]
    fn an_old_story_and_one_from_the_future_are_not_breaking() {
        let at = |ago: Duration| {
            let mut h = item("Palm Foods wins a supply contract", &["PLMF"]);
            h.published_at = now() - ago;
            new(&h).is_some()
        };
        assert!(at(Duration::minutes(15)));
        assert!(!at(Duration::seconds(15 * 60 + 1)));
        assert!(at(Duration::seconds(-60)));
        assert!(!at(Duration::seconds(-61)));
    }

    #[test]
    fn a_halt_notice_and_a_list_of_stocks_are_not_breaking() {
        let mut halt = item("PLMF: news pending", &["PLMF"]);
        assert!(new(&halt).is_some());
        halt.source = "NASDAQ-HALTS".into();
        assert_eq!(new(&halt), None);
        for headline in [
            "Palm Foods Shares Halted On Circuit Breaker To The Upside",
            "Nasdaq Halts Palm Foods",
            "Palm Foods To Resume Trading At 10:15",
            "12 Consumer Stocks Moving In Monday's Pre-Market Session",
            "Monday's Biggest Movers: Palm Foods And More",
            "Palm Foods Among Top Premarket Gainers",
            "Palm Foods And Other Big Stocks Moving Higher On Monday",
        ] {
            assert_eq!(new(&item(headline, &["PLMF"])), None, "{headline}");
        }
        for headline in [
            "Palm Foods Halts Phase 3 Trial After A Safety Review",
            "Palm Foods Moves Its Headquarters",
        ] {
            assert!(new(&item(headline, &["PLMF"])).is_some(), "{headline}");
        }
        let joint = "Palm Foods and partners sign a supply contract";
        assert!(new(&item(joint, &["A", "B", "C", "PLMF"])).is_some());
        assert_eq!(new(&item(joint, &["A", "B", "C", "D", "PLMF"])), None);
    }

    #[test]
    fn a_story_is_marked_once_in_two_hours_whatever_brings_it_second() {
        let first = item("Palm Foods wins a supply contract", &["PLMF"]);
        let mut marked = Marked::default();
        marked.add(&first, now() - Duration::minutes(119));
        assert_eq!(mark(&first, &marked), None);

        let mut same_words = item("UPDATE: Palm Foods Wins a Supply Contract!", &["PLMF"]);
        same_words.source = "ALPACA".into();
        same_words.link = Some("https://www.benzinga.com/1".into());
        assert_eq!(mark(&same_words, &marked), None);
        assert!(new(&same_words).is_some());

        let same_link = item("Palm Foods signs a deal", &["PLMF"]);
        assert_eq!(mark(&same_link, &marked), None);

        let mut other = item("Palm Foods names a finance chief", &["PLMF"]);
        other.link = None;
        assert!(mark(&other, &marked).is_some());

        let mut old = Marked::default();
        old.add(&first, now() - Duration::minutes(120));
        assert!(mark(&first, &old).is_some());
    }

    #[test]
    fn a_story_told_before_in_other_words_is_told_from_a_new_one() {
        let told = |new: &str, earlier: &str| {
            let (h, was) = (item(new, &["PLMF"]), item(earlier, &["PLMF"]));
            let one_way = told_before(&h, earlier);
            assert_eq!(one_way, told_before(&was, new), "{new} | {earlier}");
            one_way
        };
        for (earlier, late_copy) in [
            (
                "Palm Foods, Inc. Announces 15% Increase in Quarterly Cash Dividend",
                "Palm Foods Increases Quarterly Dividend By 15%",
            ),
            (
                "Palm Foods Awarded $1.9 Billion Contract to Supply Frozen Meals to the Navy",
                "Palm Foods Wins $1.9 Billion Navy Contract for Frozen Meals",
            ),
            (
                "PALM FOODS TO JOIN A CASH TENDER OFFER FOR UP TO $5,000,000 OF OCEAN SNACKS",
                "Palm Foods Joins Tender Offer for $5 Million of Ocean Snacks",
            ),
            (
                "Ocean Snacks Completes Its Acquisition of Palm Foods' Frozen Meal Plants",
                "Palm Foods: Ocean Snacks Completes Acquisition of Frozen Meal Plants",
            ),
            (
                "Palm Foods Reports First Quarter 2026 Financial Results",
                "Palm Foods reports first quarter 2026 financial results",
            ),
        ] {
            assert!(told(late_copy, earlier), "{late_copy} | {earlier}");
        }
        for (earlier, new) in [
            (
                "Palm Foods Wins $40 Million Supply Contract With the Navy",
                "Palm Foods Names Its Next Finance Chief",
            ),
            (
                "Palm Foods Wins $40 Million Supply Contract With the Navy",
                "Palm Foods Wins $12 Million Supply Contract With the Army",
            ),
            (
                "Palm Foods Announces Proposed Public Offering of Common Stock",
                "Palm Foods Prices Public Offering of Common Stock",
            ),
            (
                "Regulator Approves Palm Foods' Frozen Meal Plant",
                "Palm Foods Retracts Its Word on the Approval of the Frozen Meal Plant",
            ),
            (
                "First Bank Raises Palm Foods Price Target to $12",
                "Second Bank Raises Palm Foods Price Target to $12",
            ),
            (
                "Palm Foods Sells Its Ohio Bakery",
                "Palm Foods Hires in Ohio",
            ),
            (
                "Palm Foods Opens a Frozen Meal Plant in Ohio",
                "Palm Foods Recalls Frozen Meal Trays Sold to Texas Schools",
            ),
            (
                "PLMF filed a Form 4 (insider trade)",
                "PLMF filed a Form 144",
            ),
            (
                "Palm Foods Reports First Quarter Results",
                "Palm Foods Announces Third Quarter Results Date",
            ),
            ("決算発表", "業績予想"),
        ] {
            assert!(!told(new, earlier), "{new} | {earlier}");
        }
    }

    #[test]
    fn a_turn_in_a_story_is_a_new_story() {
        for (earlier, new) in [
            (
                "Palm Foods Raises Full-Year Sales Outlook",
                "Palm Foods Cuts Full-Year Sales Outlook",
            ),
            (
                "Palm Foods Cuts Full-Year Sales Outlook",
                "Palm Foods Raises Full-Year Sales Outlook",
            ),
            (
                "FDA Panel Backs Palm Foods' Heart Drug",
                "FDA Declines to Approve Palm Foods' Heart Drug",
            ),
            (
                "FDA Panel Backs Palm Foods' Heart Drug",
                "FDA Approves Palm Foods' Heart Drug",
            ),
            (
                "Palm Foods in Talks to Be Acquired by Ocean Snacks",
                "Palm Foods Agrees to Be Acquired by Ocean Snacks for $12 a Share",
            ),
            (
                "Palm Foods Receives Buyout Offer From Ocean Snacks",
                "Palm Foods Accepts Buyout Offer From Ocean Snacks",
            ),
            (
                "Palm Foods Announces Merger With Ocean Snacks",
                "Palm Foods Shareholders Vote Down Merger With Ocean Snacks",
            ),
            (
                "Palm Foods, Ocean Snacks Agree to Merger",
                "Regulator Sues to Block Palm Foods, Ocean Snacks Merger",
            ),
            (
                "Palm Foods' Heart Drug Meets Main Goal in Phase 3 Trial",
                "Palm Foods' Heart Drug Fails Second Main Goal in Phase 3 Trial",
            ),
        ] {
            assert!(
                !told_before(&item(new, &["PLMF"]), earlier),
                "{new} | {earlier}"
            );
        }
        // A late copy that leaves the word out tells nothing new.
        let late = item("Palm Foods, Ocean Snacks to Merge in $2 Billion Deal", &[]);
        let earlier = "Palm Foods and Ocean Snacks Agree to Merge in a $2 Billion Deal";
        assert!(told_before(&late, earlier));
    }

    #[test]
    fn two_8k_filings_in_the_same_words_are_two_stories_and_two_insider_forms_are_one() {
        let filing = |line: &str, n: u32| {
            let mut h = item(line, &["PLMF"]);
            h.source = "SEC".into();
            h.link = Some(format!("https://www.sec.gov/made-up/{n}"));
            h
        };
        let twice = |line: &str| {
            let mut marked = Marked::default();
            marked.add(&filing(line, 1), now() - Duration::minutes(50));
            assert_eq!(mark(&filing(line, 1), &marked), None, "the same filing");
            mark(&filing(line, 2), &marked).is_some() && !told_before(&filing(line, 2), line)
        };
        assert!(twice("PLMF 8-K: Item 8.01, other events"));
        assert!(twice("PLMF filed an amended 8-K"));
        assert!(!twice("PLMF filed a Form 4 (insider trade)"));
    }

    #[test]
    fn no_link_and_no_letters_are_not_the_same_story() {
        let mut a = item("決算発表", &["PLMF"]);
        a.link = None;
        let mut marked = Marked::default();
        marked.add(&a, now());
        let mut b = item("業績予想", &["PLMF"]);
        b.link = None;
        assert!(mark(&b, &marked).is_some());
    }

    #[test]
    fn a_law_firms_advertisement_is_told_from_a_companys_own_news() {
        for ad in [
            "SHAREHOLDER ALERT: Claims Filed Against Palm Foods, Inc. - PLMF",
            "INVESTOR ALERT: Palm Foods Investors Urged to Act Before January 5",
            "Palm Foods, Inc. (PLMF) Class Action Lawsuit: Shareholders Should Act Now",
            "A Securities Class Action Has Been Filed Against Palm Foods",
            "Class Action Lawsuit Filed in U.S. District Court Against Palm Foods",
            "Notice of Class Action Settlement for Holders of Palm Foods Stock",
            "Palm Foods, Inc. (PLMF) Shareholder Investigation Announced",
            "Palm Foods Investors with Losses in Excess of $100K Should Act Now",
            "PLMF INVESTOR DEADLINE: Palm Foods Investors Have Opportunity to Lead Lawsuit",
            "Lead Plaintiff Deadline: January 5, 2027 in the Palm Foods Lawsuit",
            "Palm Foods Investors Who Lost Money Should Act Before January 5",
            "Pomerantz Law Firm Investigates Claims On Behalf of Investors of Palm Foods - PLMF",
            "ROSEN, A TOP RANKED LAW FIRM, Encourages Palm Foods Investors to Act - PLMF",
            "Robbins LLP Reminds Stockholders of the Palm Foods Lawsuit",
            "Bronstein, Gewirtz & Grossman, LLC Notifies Palm Foods Holders",
            "Levi & Korsinsky Announces an Investigation of Palm Foods",
            "Halper Sadeh LLC Investigates PLMF, WXYZ on Behalf of Shareholders",
            "The Gross Law Firm Reminds Holders of Palm Foods of an Upcoming Deadline",
            "Palm Foods Investigation Notice: SueWallSt Notifies Investors of a Pending Investigation",
            "PLMF Investors Have Opportunity to Join Palm Foods Fraud Investigation with SBS Law",
            "Palm Foods (PLMF) Faces Expanded Class Period in Pending Securities Lawsuit",
            "PLMF Holders Are Notified of the Pending Securities Fraud Investigation",
            "ALL PERSONS AND ENTITIES WHO PURCHASED OR ACQUIRED PALM FOODS COMMON STOCK",
        ] {
            assert!(law_firm_ad(ad, "WIREALPHA"), "{ad}");
            assert_eq!(new(&item(ad, &["PLMF"])), None, "{ad}");
        }
        for news in [
            "Web Accessibility Lawsuits on Pace for a Record Year",
            "Whirlpool settles lawsuit",
            "Palm Foods announces special shareholder meeting",
            "Palm Foods: deadline extended for tender offer",
            "Palm Foods Settles Class Action Lawsuit for $12 Million",
            "Judge Dismisses Securities Class Action Against Palm Foods",
            "Appeals Court Throws Out Class Action Against Palm Foods",
            "Regulator Charges Palm Foods Finance Chief With Securities Fraud",
            "Global Law Firm Picks Palm Software's Contract Tool",
            "Palm Foods Narrows Its Losses as Investors Cheer",
            "Palm Foods Ends the Quarter With Losses",
            "Palm Foods Lost Money on Its Frozen Meals",
            "Palm Foods Sees Its Opportunity to Lead in Frozen Meals",
            "Palm Foods Settles Securities Lawsuit for $12 Million",
            "Justice Department Opens Fraud Investigation Into Palm Foods",
            "SEC Drops Securities Investigation of Palm Foods",
            "Palm Foods to Pay $90 Million to End Class Action",
            "Jury Clears Palm Foods in Class Action",
            "Court Certifies Class Action Against Palm Foods",
            "State Attorneys General Sue Palm Foods on Behalf of Investors",
            "Attorneys General Clear Palm Foods Merger, Shareholders to Get $12 a Share",
            "Palm Foods Shareholders Approve Merger With Ocean Snacks",
        ] {
            assert!(!law_firm_ad(news, "WIREALPHA"), "{news}");
        }
        for by_a_newsroom in [
            "Class-Action Lawsuits Filed Against Palm Foods Following System Disruption",
            "Consumer Class Action Lawsuit Filed Against Palm Foods Regarding Tariff Refunds",
            "Palm Foods Faces Securities Fraud Investigation",
        ] {
            assert!(law_firm_ad(by_a_newsroom, "WIREALPHA"), "{by_a_newsroom}");
            assert!(!law_firm_ad(by_a_newsroom, "ALPACA"), "{by_a_newsroom}");
        }
        let still = "Rosen Law Firm Encourages Palm Foods Investors to Act";
        assert!(law_firm_ad(still, "ALPACA"));
    }

    #[test]
    fn a_headline_is_compared_as_the_screen_compares_it() {
        for (headline, as_compared) in [
            ("UPDATE: Palm Foods Wins!", "palm foods wins"),
            ("Press Release: Palm Foods wins", "palm foods wins"),
            ("Breaking news", "breaking news"),
            (
                "Palm Foods wins a contract -2-",
                "palm foods wins a contract",
            ),
            (
                "Palm Foods wins a contract -1-",
                "palm foods wins a contract 1",
            ),
            ("Palm’s café", "palm s caf"),
        ] {
            assert_eq!(norm_headline(headline), as_compared, "{headline}");
        }
    }
}
