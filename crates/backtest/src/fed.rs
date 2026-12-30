use regex::Regex;

const MONTHS: &str =
    "January|February|March|April|May|June|July|August|September|October|November|December";
const WEEKDAYS: &str = "Monday|Tuesday|Wednesday|Thursday|Friday|Saturday|Sunday";

/// Countries and places, longest first so "United States" goes before "States".
const PLACES: &[&str] = &[
    "United States",
    "U.S.",
    "America",
    "American",
    "Ukraine",
    "Russia",
    "Russian",
    "China",
    "Chinese",
    "Europe",
    "European",
    "Middle East",
    "Israel",
    "Gaza",
    "Iran",
    "Japan",
    "Canada",
    "Mexico",
    "New York",
    "Boston",
    "Philadelphia",
    "Cleveland",
    "Richmond",
    "Atlanta",
    "Chicago",
    "St. Louis",
    "Minneapolis",
    "Kansas City",
    "Dallas",
    "San Francisco",
];

const EVENTS: &[&str] = &[
    "COVID-19 pandemic",
    "coronavirus pandemic",
    "COVID-19",
    "coronavirus",
    "Omicron variant",
    "Delta variant",
    "Omicron",
    "pandemic",
    "virus",
    "the war",
    "war",
    "invasion",
    "hurricanes",
    "hurricane",
    "Brexit",
    "banking stress",
    "tariffs",
];

fn people(text: &str) -> Vec<String> {
    let roles = Regex::new(r"\b(Chair|Vice Chair|Governor|President)\b").expect("regex");
    let mut out: Vec<String> = vec![];
    for para in text.split("\n\n") {
        if !(para.starts_with("Voting for") || para.starts_with("Voting against")) {
            continue;
        }
        let tail = para
            .split_once(" were ")
            .or_else(|| para.split_once(" was "))
            .map(|x| x.1)
            .unwrap_or("");
        for part in tail.split(';') {
            for piece in part.split(", and ").flat_map(|x| x.split(" and ")) {
                let name = piece
                    .split(',')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .trim_end_matches('.');
                let name = roles.replace_all(name, "").trim().to_string();
                let words: Vec<&str> = name.split_whitespace().collect();
                if words.len() >= 2
                    && words
                        .iter()
                        .all(|w| w.chars().next().is_some_and(char::is_uppercase))
                {
                    out.push(name.clone());
                    if let Some(last) = words.last() {
                        out.push((*last).to_string());
                    }
                }
            }
        }
    }
    out.sort_by_key(|s| std::cmp::Reverse(s.len()));
    out.dedup();
    out
}

fn words(list: &[&str]) -> Regex {
    let mut v: Vec<&str> = list.to_vec();
    v.sort_by_key(|s| std::cmp::Reverse(s.len()));
    let alts: Vec<String> = v.iter().map(|s| regex::escape(s)).collect();
    Regex::new(&format!(r"(?i)\b(?:{})(?:'s)?\b", alts.join("|"))).expect("regex")
}

pub fn redact(text: &str) -> String {
    let names = people(text);
    let mut t = text.to_string();
    let mut sub = |pattern: &str, with: &str| {
        t = Regex::new(pattern)
            .expect("regex")
            .replace_all(&t, with)
            .into_owned();
    };
    sub(r"(?i)\b(?:https?://|www\.)\S+", "");
    sub(&format!(r"\b(?:{WEEKDAYS}),?\s+"), "");
    sub(
        &format!(r"\b(?:{MONTHS})\s+\d{{1,2}}(?:\s*-\s*\d{{1,2}})?,?\s+\d{{4}}"),
        "",
    );
    sub(&format!(r"\b(?:{MONTHS})\s+\d{{1,2}}\b"), "");
    sub(&format!(r"\b(?:{MONTHS})\b"), "");
    sub(&format!(r"\b(?:{WEEKDAYS})\b"), "");
    sub(r"\b(?:19|20)\d{2}\b", "[YEAR]");
    let num = r"\d+(?:\.\d+)?(?:[-\s]\d+/\d+)?|\d+/\d+";
    sub(
        &format!(r"(?:{num})(?:\s*(?:to|and|-)\s*(?:{num}))?\s*(?:percentage points?|percent|%)"),
        "[RATE]",
    );
    for n in &names {
        sub(&format!(r"\b{}\b", regex::escape(n)), "[NAME]");
    }
    sub(
        r"\bFederal Reserve Bank of [A-Z][A-Za-z.]*(?:\s[A-Z][A-Za-z.]*)?",
        "[NAME]",
    );
    sub(r"\bFederal Open Market Committee\b", "[NAME]");
    sub(r"\bFOMC\b", "[NAME]");
    sub(r"\bFederal Reserve(?:'s)?\b", "[NAME]");
    sub(r"\b(?:the )?Committee(?:'s)?\b", "[NAME]");
    sub(r"\bU\.S\.(?:'s)?", "[NAME]");
    t = words(PLACES).replace_all(&t, "[NAME]").into_owned();
    t = words(EVENTS).replace_all(&t, "[EVENT]").into_owned();
    let tidy = [
        (r"[ \t]{2,}", " "),
        (r" +([,.;:])", "$1"),
        (r",\s*,", ","),
        (r"\(\s*\)", ""),
    ];
    for (p, w) in tidy {
        t = Regex::new(p)
            .expect("regex")
            .replace_all(&t, w)
            .into_owned();
    }
    t.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hides_dates_rates_names_and_events() {
        let s = "The Federal Reserve is committed. The COVID-19 pandemic is causing hardship across the United States and the U.S. economy. \
                 The Committee decided on January 27, 2021 to keep the target range at 0 to 1/4 percent, and inflation at 2 percent. \
                 See https://www.federalreserve.gov/x.htm on Wednesday.\n\n\
                 Voting for the monetary policy action were Jerome H. Powell, Chair; John C. Williams, Vice Chair; and Christopher J. Waller.";
        let r = redact(s);
        for gone in [
            "2021",
            "January",
            "Wednesday",
            "percent",
            "Powell",
            "Waller",
            "Federal Reserve",
            "Committee",
            "COVID",
            "United States",
            "https",
        ] {
            assert!(!r.contains(gone), "{gone} left in: {r}");
        }
        assert!(r.contains("[RATE]") && r.contains("[NAME]") && r.contains("[EVENT]"));
        assert_eq!(redact(s), r);
    }
}
