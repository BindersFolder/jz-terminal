use chrono::{DateTime, Utc};

use crate::clean_text;

/// How many filings one page of the "latest filings" feed lists. EDGAR
/// takes only 10, 20, …, 100 or 500 (any other count is an HTTP 400).
pub const LATEST_COUNT: u32 = 100;
pub const LATEST_COUNTS: &[u32] = &[10, 20, 30, 40, 50, 60, 70, 80, 90, 100, 500];

pub fn latest_path(start: u32) -> String {
    format!(
        "/cgi-bin/browse-edgar?action=getcurrent&type=&company=&CIK=&owner=include&start={start}&count={LATEST_COUNT}&output=atom"
    )
}

pub fn acc_ok(acc: &str) -> bool {
    acc.len() == 20
        && acc.chars().enumerate().all(|(i, c)| {
            if i == 10 || i == 13 {
                c == '-'
            } else {
                c.is_ascii_digit()
            }
        })
}

fn folder(cik: u64, acc: &str) -> Option<String> {
    (acc_ok(acc) && cik > 0 && cik < 10_000_000_000).then(|| {
        format!(
            "/Archives/edgar/data/{cik}/{}",
            acc.chars().filter(char::is_ascii_digit).collect::<String>()
        )
    })
}

pub fn headers_path(cik: u64, acc: &str) -> Option<String> {
    Some(format!("{}/{acc}-index-headers.html", folder(cik, acc)?))
}

pub fn plain_name(name: &str) -> Option<&str> {
    let n = name.trim();
    match n.split_once('/') {
        None => Some(n),
        Some((dir, rest)) if dir.starts_with("xsl") && !rest.contains('/') => Some(rest),
        Some(_) => None,
    }
}

pub fn name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 120
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

pub fn doc_path(cik: u64, acc: &str, name: &str) -> Option<String> {
    let n = plain_name(name).filter(|n| name_ok(n))?;
    Some(format!("{}/{n}", folder(cik, acc)?))
}

pub fn doc_link(cik: u64, acc: &str, name: &str) -> Option<String> {
    Some(format!("https://www.sec.gov{}", doc_path(cik, acc, name)?))
}

pub fn cik_in_link(link: &str) -> Option<u64> {
    let rest = link.strip_prefix("https://www.sec.gov/Archives/edgar/data/")?;
    let digits = rest.split('/').next()?;
    (!digits.is_empty() && digits.len() <= 10 && digits.chars().all(|c| c.is_ascii_digit()))
        .then(|| digits.parse().ok())
        .flatten()
        .filter(|c| *c > 0)
}

pub fn latin1(b: &[u8]) -> String {
    b.iter().map(|&c| c as char).collect()
}

pub fn text_of(b: &[u8]) -> String {
    match std::str::from_utf8(b) {
        Ok(s) => s.to_string(),
        Err(_) => latin1(b),
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Insider,
    Event,
    Holder,
}

pub const FEED_FORMS: &[&str] = &[
    "4",
    "4/A",
    "8-K",
    "8-K/A",
    "SCHEDULE 13D",
    "SCHEDULE 13D/A",
    "SCHEDULE 13G",
    "SCHEDULE 13G/A",
    "SC 13D",
    "SC 13D/A",
    "SC 13G",
    "SC 13G/A",
];

pub fn kind_of(form: &str) -> Option<Kind> {
    if !FEED_FORMS.contains(&form) {
        return None;
    }
    Some(match form {
        "4" | "4/A" => Kind::Insider,
        "8-K" | "8-K/A" => Kind::Event,
        _ => Kind::Holder,
    })
}

pub fn role_fits(kind: Kind, role: &str) -> bool {
    match kind {
        Kind::Insider => role == "Issuer",
        Kind::Holder => role == "Subject",
        Kind::Event => role != "Reporting" && role != "Filed by",
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Listed {
    pub accession: String,
    pub form: String,
    pub name: String,
    pub cik: u64,
    pub role: String,
    pub updated: DateTime<Utc>,
    pub items: Vec<String>,
}

pub fn title_parts(title: &str) -> Option<(String, u64, String)> {
    let t = title.trim().strip_suffix(')')?;
    let (rest, role) = t.rsplit_once('(')?;
    let rest = rest.trim_end().strip_suffix(')')?;
    let (rest, cik) = rest.rsplit_once('(')?;
    if cik.is_empty() || cik.len() > 10 || !cik.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let name = rest.split_once(" - ").map_or(rest, |x| x.1);
    Some((
        clean_text(name).chars().take(120).collect(),
        cik.parse().ok().filter(|c| *c > 0)?,
        clean_text(role).chars().take(20).collect(),
    ))
}

pub fn items_in(summary: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for (i, _) in summary.match_indices("Item ") {
        let n: String = summary[i + 5..]
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .take(6)
            .collect();
        let n = n.trim_end_matches('.').to_string();
        if n.contains('.') && n.starts_with(|c: char| c.is_ascii_digit()) && !out.contains(&n) {
            out.push(n);
        }
    }
    out
}

pub const XML_ELEMENTS_MAX: usize = 50_000;
pub const XML_DEPTH_MAX: usize = 32;
pub const XML_ATTRS_MAX: usize = 16;
pub const XML_NAMESPACES_MAX: usize = 8;
/// CDATA sections: none in the research's samples; the parser copies the
/// text before each one again, so many small ones are slow.
pub const XML_CDATA_MAX: usize = 100;
pub const XML_CDATA_BYTES_MAX: usize = 256 * 1024;
pub const XML_MARKS_MAX: usize = 120_000;

#[derive(Debug, Clone, Copy)]
pub struct XmlLimits {
    pub elements: usize,
    pub depth: usize,
    pub attrs: usize,
    pub namespaces: usize,
    pub cdata: usize,
    pub cdata_bytes: usize,
    pub marks: usize,
}

pub const SEC_XML: XmlLimits = XmlLimits {
    elements: XML_ELEMENTS_MAX,
    depth: XML_DEPTH_MAX,
    attrs: XML_ATTRS_MAX,
    namespaces: XML_NAMESPACES_MAX,
    cdata: XML_CDATA_MAX,
    cdata_bytes: XML_CDATA_BYTES_MAX,
    marks: XML_MARKS_MAX,
};

fn find(b: &[u8], from: usize, pat: &[u8]) -> Option<usize> {
    b.get(from..)?
        .windows(pat.len())
        .position(|w| w == pat)
        .map(|p| from + p)
}

pub fn xml_bounds_with(xml: &str, lim: &XmlLimits) -> Result<(), String> {
    let b = xml.as_bytes();
    let (mut i, mut depth, mut elements, mut spaces) = (0usize, 0usize, 0usize, 0usize);
    let mut cdata = (0usize, 0usize);
    let refused = |what: &str| Err(format!("the XML was refused: {what}"));
    while let Some(lt) = b.get(i..).and_then(|r| r.iter().position(|c| *c == b'<')) {
        i += lt + 1;
        match b.get(i) {
            Some(b'/') => {
                depth = depth.saturating_sub(1);
                i = find(b, i, b">").map_or(b.len(), |e| e + 1);
            }
            Some(b'?') => i = find(b, i, b"?>").map_or(b.len(), |e| e + 2),
            Some(b'!') if b[i..].starts_with(b"!--") => {
                i = find(b, i + 3, b"-->").map_or(b.len(), |e| e + 3)
            }
            Some(b'!') if b[i..].starts_with(b"![CDATA[") => {
                let end = find(b, i + 8, b"]]>").map_or(b.len(), |e| e + 3);
                cdata.0 += 1;
                cdata.1 += end - i;
                i = end;
                if cdata.0 > lim.cdata {
                    return refused(&format!("more than {} CDATA sections", lim.cdata));
                }
                if cdata.1 > lim.cdata_bytes {
                    return refused(&format!(
                        "more than {} KB in CDATA sections",
                        lim.cdata_bytes / 1024
                    ));
                }
            }
            Some(b'!') => return refused("a DOCTYPE or other declaration"),
            _ => {
                let (mut attrs, mut quote) = (0usize, None::<u8>);
                let (mut word, mut in_word) = ((i, i), false);
                let mut close = None;
                for (j, c) in b.iter().enumerate().skip(i) {
                    match (quote, *c) {
                        (Some(q), c) if c == q => quote = None,
                        (Some(_), _) => {}
                        (None, b'"' | b'\'') => {
                            quote = Some(*c);
                            in_word = false;
                        }
                        (None, b'>') => {
                            close = Some(j);
                            break;
                        }
                        (None, b'=') => {
                            in_word = false;
                            attrs += 1;
                            if b[word.0..word.1].starts_with(b"xmlns") {
                                spaces += 1;
                            }
                            word = (j, j);
                        }
                        (None, c) if c.is_ascii_whitespace() || c == b'/' => in_word = false,
                        _ => {
                            if !in_word {
                                word.0 = j;
                                in_word = true;
                            }
                            word.1 = j + 1;
                        }
                    }
                }
                let Some(end) = close else { break };
                elements += 1;
                if b[end - 1] != b'/' {
                    depth += 1;
                }
                i = end + 1;
                if elements > lim.elements {
                    return refused(&format!("more than {} elements", lim.elements));
                }
                if depth > lim.depth {
                    return refused(&format!("nested more than {} deep", lim.depth));
                }
                if attrs > lim.attrs {
                    return refused(&format!(
                        "more than {} attributes on one element",
                        lim.attrs
                    ));
                }
                if spaces > lim.namespaces {
                    return refused(&format!(
                        "more than {} namespace declarations",
                        lim.namespaces
                    ));
                }
            }
        }
    }
    if b.iter().filter(|c| matches!(c, b'<' | b'=')).count() > lim.marks {
        return refused(&format!(
            "more than {} of the signs < and = in all",
            lim.marks
        ));
    }
    Ok(())
}

pub fn xml_doc(xml: &str) -> Result<roxmltree::Document<'_>, String> {
    xml_doc_with(xml, &SEC_XML).map_err(|e| e.unwrap_or_else(|_| "it did not read as XML".into()))
}

pub fn xml_doc_with<'x>(
    xml: &'x str,
    lim: &XmlLimits,
) -> Result<roxmltree::Document<'x>, Result<String, roxmltree::Error>> {
    let xml = xml.trim_start_matches('\u{feff}');
    xml_bounds_with(xml, lim).map_err(Ok)?;
    let opt = roxmltree::ParsingOptions {
        nodes_limit: u32::try_from(lim.elements.saturating_mul(4)).unwrap_or(u32::MAX),
        ..roxmltree::ParsingOptions::default()
    };
    roxmltree::Document::parse_with_options(xml, opt).map_err(Err)
}

fn kid<'a, 'i>(n: roxmltree::Node<'a, 'i>, name: &str) -> Option<roxmltree::Node<'a, 'i>> {
    n.children()
        .find(|c| c.is_element() && c.tag_name().name() == name)
}

fn all_text(n: roxmltree::Node) -> String {
    n.descendants()
        .filter(|d| d.is_text())
        .filter_map(|d| d.text())
        .collect()
}

fn listed(e: roxmltree::Node) -> Option<Listed> {
    let title = all_text(kid(e, "title")?);
    let (name, cik, role) = title_parts(&title)?;
    let form = kid(e, "category")
        .and_then(|c| c.attribute("term"))
        .map(str::to_string)
        .or_else(|| title.split_once(" - ").map(|x| x.0.to_string()))?;
    let form = clean_text(&form).to_ascii_uppercase();
    if form.is_empty() || form.len() > 30 {
        return None;
    }
    let id = all_text(kid(e, "id")?);
    let acc = id.rsplit_once("accession-number=")?.1.trim().to_string();
    if !acc_ok(&acc) {
        return None;
    }
    let updated = DateTime::parse_from_rfc3339(all_text(kid(e, "updated")?).trim())
        .ok()?
        .with_timezone(&Utc);
    let items = kid(e, "summary")
        .map(|s| items_in(&all_text(s)))
        .unwrap_or_default();
    Some(Listed {
        accession: acc,
        form,
        name,
        cik,
        role,
        updated,
        items,
    })
}

pub fn parse_latest(xml: &str) -> Result<(Vec<Listed>, usize), String> {
    let doc = xml_doc(xml).map_err(|e| format!("the latest-filings feed: {e}"))?;
    let root = doc.root_element();
    if root.tag_name().name() != "feed" {
        return Err("the answer was not the latest-filings feed".into());
    }
    let (mut out, mut bad) = (vec![], 0);
    for e in root
        .children()
        .filter(|n| n.is_element() && n.tag_name().name() == "entry")
    {
        match listed(e) {
            Some(l) => out.push(l),
            None => bad += 1,
        }
    }
    Ok((out, bad))
}

pub fn age_words(filed: DateTime<Utc>, read: DateTime<Utc>) -> String {
    let ny = chrono_tz::America::New_York;
    let (f, r) = (filed.with_timezone(&ny), read.with_timezone(&ny));
    let t = |d: &DateTime<chrono_tz::Tz>| d.format("%-I:%M %p").to_string().to_lowercase();
    if f.date_naive() == r.date_naive() {
        format!("filed {}, read {}", t(&f), t(&r))
    } else {
        format!(
            "filed {} {}, read {} {}",
            f.format("%b %-d"),
            t(&f),
            r.format("%b %-d"),
            t(&r)
        )
    }
}

pub fn with_age(line: &str, age: &str) -> String {
    let room = crate::HEADLINE_MAX.saturating_sub(age.chars().count() + 4);
    let mut l = clean_text(line);
    if l.chars().count() > room {
        l = l.chars().take(room.saturating_sub(1)).collect::<String>() + "…";
    }
    format!("{l} · {}", clean_text(age))
}

pub fn event_line(tickers: &str, form: &str, items: &[String]) -> String {
    let word = if form.ends_with("/A") {
        "amended 8-K"
    } else {
        "8-K"
    };
    let it = crate::sec::items_words(&items.join(","));
    if it.is_empty() {
        format!("{tickers} filed an {word}")
    } else {
        format!("{tickers} {word}: {it}")
    }
}

pub fn insider_plain_line(tickers: &str, form: &str, why: &str) -> String {
    let word = if form.ends_with("/A") {
        "an amended Form 4 (insider trade)"
    } else {
        "a Form 4 (insider trade)"
    };
    format!("{tickers} filed {word}; {why}")
}

pub fn schedule_words(form: &str) -> String {
    let which = if form.contains("13D") { "13D" } else { "13G" };
    if form.ends_with("/A") {
        format!("an amended Schedule {which}")
    } else {
        format!("a Schedule {which}")
    }
}

pub const NOT_GIVEN: &str = "not given";

pub const CODES: &[(&str, &str, &str)] = &[
    (
        "P",
        "bought",
        "Open market or private purchase of non-derivative or derivative security",
    ),
    (
        "S",
        "sold",
        "Open market or private sale of non-derivative or derivative security",
    ),
    (
        "V",
        "reported early by choice",
        "Transaction voluntarily reported earlier than required",
    ),
    (
        "A",
        "grant or award",
        "Grant, award or other acquisition pursuant to Rule 16b-3(d)",
    ),
    (
        "D",
        "given back to the company",
        "Disposition to the issuer of issuer equity securities pursuant to Rule 16b-3(e)",
    ),
    (
        "F",
        "shares withheld for tax or exercise price",
        "Payment of exercise price or tax liability by delivering or withholding securities incident to the receipt, exercise or vesting of a security issued in accordance with Rule 16b-3",
    ),
    (
        "I",
        "discretionary plan trade",
        "Discretionary transaction in accordance with Rule 16b-3(f) resulting in acquisition or disposition of issuer securities",
    ),
    (
        "M",
        "option exercised or converted",
        "Exercise or conversion of derivative security exempted pursuant to Rule 16b-3",
    ),
    (
        "C",
        "derivative converted",
        "Conversion of derivative security",
    ),
    (
        "E",
        "short derivative expired",
        "Expiration of short derivative position",
    ),
    (
        "H",
        "long derivative expired or cancelled",
        "Expiration (or cancellation) of long derivative position with value received",
    ),
    (
        "O",
        "out-of-the-money exercise",
        "Exercise of out-of-the-money derivative security",
    ),
    (
        "X",
        "in-the-money exercise",
        "Exercise of in-the-money or at-the-money derivative security",
    ),
    ("G", "gift", "Bona fide gift"),
    (
        "L",
        "small acquisition",
        "Small acquisition under Rule 16a-6",
    ),
    (
        "W",
        "by will or inheritance",
        "Acquisition or disposition by will or the laws of descent and distribution",
    ),
    (
        "Z",
        "voting trust deposit or withdrawal",
        "Deposit into or withdrawal from voting trust",
    ),
    (
        "J",
        "other acquisition or disposition",
        "Other acquisition or disposition (describe transaction)",
    ),
    (
        "K",
        "equity swap",
        "Transaction in equity swap or instrument with similar characteristics",
    ),
    (
        "U",
        "tendered in a change of control",
        "Disposition pursuant to a tender of shares in a change of control transaction",
    ),
];

pub fn code_words(code: &str) -> String {
    let c = clean_text(code);
    match CODES.iter().find(|(k, _, _)| *k == c) {
        Some((_, w, _)) => (*w).to_string(),
        None if c.is_empty() => NOT_GIVEN.into(),
        None => format!("other (code {})", c.chars().take(4).collect::<String>()),
    }
}

pub fn code_text(code: &str) -> Option<&'static str> {
    CODES.iter().find(|(k, _, _)| *k == code).map(|x| x.2)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Owner {
    pub name: Option<String>,
    pub role: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Row {
    pub derivative: bool,
    pub holding: bool,
    pub security: Option<String>,
    pub date: Option<String>,
    pub code: Option<String>,
    pub swap: bool,
    pub shares: Option<f64>,
    pub value: Option<f64>,
    pub price: Option<f64>,
    pub acquired: Option<bool>,
    pub after_shares: Option<f64>,
    pub after_value: Option<f64>,
    pub direct: Option<bool>,
    pub nature: Option<String>,
    pub underlying: Option<String>,
    pub notes: Vec<String>,
    pub notes_filed: usize,
}

impl Row {
    pub fn total(&self) -> Option<i128> {
        if self.free() {
            return None;
        }
        let cents = match (self.value, self.shares, self.price) {
            (Some(v), _, _) => (units(v)? + 50) / 100,
            (None, Some(s), Some(p)) => {
                let raw = units(s)?.checked_mul(units(p)?)?;
                raw.checked_add(UNIT * UNIT / 200)? / (UNIT * UNIT / 100)
            }
            _ => return None,
        };
        (cents <= (FIGURE_MOST * 100.0) as i128).then_some(cents)
    }

    fn total_is_nothing(&self) -> bool {
        match self.value {
            Some(v) => units(v) == Some(0),
            None => self.shares.and_then(units) == Some(0),
        }
    }

    pub fn total_words(&self, cents: i128) -> String {
        if cents == 0 && self.total_is_nothing() {
            "$0".into()
        } else {
            cents_words(cents)
        }
    }

    pub fn free(&self) -> bool {
        (self.price == Some(0.0) && self.value.is_none()) || self.value == Some(0.0)
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Form4 {
    pub form: String,
    pub amended: bool,
    pub original: Option<String>,
    pub period: Option<String>,
    pub issuer: Option<String>,
    pub symbol: Option<String>,
    pub owners: Vec<Owner>,
    pub filed_owners: usize,
    pub plan: Option<bool>,
    pub rows: Vec<Row>,
    pub filed_rows: usize,
    pub filed_trades: usize,
    pub footnotes: Vec<(String, String)>,
    pub filed_footnotes: usize,
    pub remarks: Option<String>,
}

fn path<'a, 'i>(n: roxmltree::Node<'a, 'i>, names: &[&str]) -> Option<roxmltree::Node<'a, 'i>> {
    let mut at = n;
    for p in names {
        at = kid(at, p)?;
    }
    Some(at)
}

fn text_at(n: roxmltree::Node, names: &[&str]) -> Option<String> {
    let t = clean_text(&all_text(path(n, names)?));
    (!t.is_empty()).then_some(t)
}

fn value_of(n: roxmltree::Node, name: &str) -> Option<String> {
    text_at(n, &[name, "value"])
}

pub fn number(s: &str) -> Option<f64> {
    let t: String = s
        .trim()
        .chars()
        .filter(|c| *c != ',' && *c != '$')
        .collect();
    let ok = !t.is_empty()
        && t.chars().all(|c| c.is_ascii_digit() || c == '.')
        && t.chars().filter(|c| *c == '.').count() <= 1;
    ok.then(|| t.parse::<f64>().ok())
        .flatten()
        .filter(|f| f.is_finite())
}

pub fn flag(s: &str) -> Option<bool> {
    match s.trim().to_ascii_lowercase().as_str() {
        "true" | "1" => Some(true),
        "false" | "0" => Some(false),
        _ => None,
    }
}

fn notes_in(n: roxmltree::Node) -> (Vec<String>, usize) {
    let mut out: Vec<String> = vec![];
    let mut seen = std::collections::HashSet::new();
    for f in n
        .descendants()
        .filter(|d| d.is_element() && d.tag_name().name() == "footnoteId")
    {
        if let Some(id) = f.attribute("id") {
            let id = clean_text(id).chars().take(8).collect::<String>();
            if !id.is_empty() && seen.insert(id.clone()) && out.len() < ROW_NOTES_MAX {
                out.push(id);
            }
        }
    }
    (out, seen.len())
}

fn row_of(n: roxmltree::Node, derivative: bool, holding: bool) -> Row {
    let (notes, notes_filed) = notes_in(n);
    let amounts = kid(n, "transactionAmounts");
    let num = |p: Option<roxmltree::Node>, name: &str| {
        p.and_then(|p| value_of(p, name)).and_then(|v| number(&v))
    };
    let post = kid(n, "postTransactionAmounts");
    let nature = kid(n, "ownershipNature");
    Row {
        derivative,
        holding,
        security: value_of(n, "securityTitle"),
        date: value_of(n, "transactionDate"),
        code: text_at(n, &["transactionCoding", "transactionCode"]),
        swap: text_at(n, &["transactionCoding", "equitySwapInvolved"])
            .and_then(|v| flag(&v))
            .unwrap_or(false),
        shares: num(amounts, "transactionShares"),
        value: num(amounts, "transactionTotalValue"),
        price: num(amounts, "transactionPricePerShare"),
        acquired: amounts
            .and_then(|a| value_of(a, "transactionAcquiredDisposedCode"))
            .and_then(|v| match v.as_str() {
                "A" => Some(true),
                "D" => Some(false),
                _ => None,
            }),
        after_shares: num(post, "sharesOwnedFollowingTransaction"),
        after_value: num(post, "valueOwnedFollowingTransaction"),
        direct: nature
            .and_then(|o| value_of(o, "directOrIndirectOwnership"))
            .and_then(|v| match v.as_str() {
                "D" => Some(true),
                "I" => Some(false),
                _ => None,
            }),
        nature: nature.and_then(|o| value_of(o, "natureOfOwnership")),
        underlying: kid(n, "underlyingSecurity")
            .and_then(|u| value_of(u, "underlyingSecurityTitle")),
        notes,
        notes_filed,
    }
}

fn owner_of(n: roxmltree::Node) -> Owner {
    let rel = kid(n, "reportingOwnerRelationship");
    let yes = |name: &str| {
        rel.and_then(|r| text_at(r, &[name]))
            .and_then(|v| flag(&v))
            .unwrap_or(false)
    };
    let mut role: Vec<String> = vec![];
    if yes("isDirector") {
        role.push("director".into());
    }
    if yes("isOfficer") {
        role.push(
            rel.and_then(|r| text_at(r, &["officerTitle"]))
                .map(|t| t.chars().take(60).collect())
                .unwrap_or_else(|| "officer".into()),
        );
    }
    if yes("isTenPercentOwner") {
        role.push("10% owner".into());
    }
    if yes("isOther") {
        role.push(
            rel.and_then(|r| text_at(r, &["otherText"]))
                .map(|t| t.chars().take(60).collect())
                .unwrap_or_else(|| "other".into()),
        );
    }
    Owner {
        name: text_at(n, &["reportingOwnerId", "rptOwnerName"])
            .map(|t| t.chars().take(80).collect()),
        role: role.join(", "),
    }
}

pub const FORM4_ROWS_MAX: usize = 100;
pub const FORM4_OWNERS_MAX: usize = 20;
pub const FORM4_FOOTNOTES_MAX: usize = 100;
pub const ROW_NOTES_MAX: usize = 10;

impl Form4 {
    pub fn cut_words(&self) -> Option<String> {
        (self.filed_rows > FORM4_ROWS_MAX).then(|| {
            let shown = self.rows.iter().filter(|r| !r.holding).count();
            format!(
                "{} transactions, the first {shown} shown",
                self.filed_trades
            )
        })
    }
}

pub fn parse_form4(xml: &str) -> Result<Form4, String> {
    let doc = xml_doc(xml).map_err(|e| format!("the Form 4: {e}"))?;
    let root = doc.root_element();
    if root.tag_name().name() != "ownershipDocument" {
        return Err("the document was not a Form 4's XML".into());
    }
    let form = text_at(root, &["documentType"]).unwrap_or_else(|| "4".into());
    let (mut rows, mut filed_rows, mut filed_trades) = (vec![], 0, 0);
    for (table, derivative) in [("nonDerivativeTable", false), ("derivativeTable", true)] {
        let Some(t) = kid(root, table) else { continue };
        for n in t.children().filter(|c| c.is_element()) {
            let name = n.tag_name().name();
            let holding = if name.ends_with("Transaction") {
                filed_trades += 1;
                false
            } else if name.ends_with("Holding") {
                true
            } else {
                continue;
            };
            filed_rows += 1;
            if rows.len() < FORM4_ROWS_MAX {
                rows.push(row_of(n, derivative, holding));
            }
        }
    }
    let (mut footnotes, mut filed_footnotes) = (vec![], 0);
    for c in kid(root, "footnotes")
        .into_iter()
        .flat_map(|f| f.children())
        .filter(|c| c.is_element() && c.tag_name().name() == "footnote")
    {
        let Some(id) = c.attribute("id") else {
            continue;
        };
        filed_footnotes += 1;
        if footnotes.len() < FORM4_FOOTNOTES_MAX {
            footnotes.push((clean_text(id).chars().take(8).collect(), long_text(c)));
        }
    }
    let (mut owners, mut filed_owners) = (vec![], 0);
    for c in root
        .children()
        .filter(|c| c.is_element() && c.tag_name().name() == "reportingOwner")
    {
        filed_owners += 1;
        if owners.len() < FORM4_OWNERS_MAX {
            owners.push(owner_of(c));
        }
    }
    Ok(Form4 {
        amended: form.ends_with("/A"),
        form: form.chars().take(10).collect(),
        original: text_at(root, &["dateOfOriginalSubmission"]),
        period: text_at(root, &["periodOfReport"]),
        issuer: text_at(root, &["issuer", "issuerName"]),
        symbol: text_at(root, &["issuer", "issuerTradingSymbol"])
            .map(|s| s.chars().take(12).collect()),
        owners,
        filed_owners,
        plan: text_at(root, &["aff10b5One"]).and_then(|v| flag(&v)),
        rows,
        filed_rows,
        filed_trades,
        footnotes,
        filed_footnotes,
        remarks: kid(root, "remarks")
            .map(long_text)
            .filter(|t| !t.is_empty()),
    })
}

fn long_text(n: roxmltree::Node) -> String {
    crate::plain_text(&all_text(n), 2000)
}

pub fn shares_words(n: f64) -> String {
    units(n).map_or_else(|| NOT_GIVEN.into(), units_words)
}

pub const FIGURE_MOST: f64 = 1e12;
const UNIT: i128 = 10_000;

pub fn units(n: f64) -> Option<i128> {
    (n.is_finite() && (0.0..=FIGURE_MOST).contains(&n)).then(|| (n * UNIT as f64).round() as i128)
}

fn grouped(n: i128) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn units_words(u: i128) -> String {
    let frac = format!("{:04}", u % UNIT);
    let frac = frac.trim_end_matches('0');
    if frac.is_empty() {
        grouped(u / UNIT)
    } else {
        format!("{}.{frac}", grouped(u / UNIT))
    }
}

pub fn price_words(p: f64) -> String {
    match units(p) {
        None => NOT_GIVEN.into(),
        Some(0) if p == 0.0 => "no price".into(),
        Some(0) => "under a cent".into(),
        Some(u) if u % 100 == 0 => format!("${}.{:02}", grouped(u / UNIT), (u % UNIT) / 100),
        Some(u) if u < 100 => format!("under a cent (${})", units_words(u)),
        Some(u) => format!("${}", units_words(u)),
    }
}

pub fn cents_words(c: i128) -> String {
    if c >= 100 {
        format!("${}", grouped((c + 50) / 100))
    } else if c > 0 {
        format!("$0.{c:02}")
    } else {
        "under a cent".into()
    }
}

pub fn dollars_words(d: f64) -> String {
    match units(d) {
        None => NOT_GIVEN.into(),
        Some(0) if d == 0.0 => "$0".into(),
        Some(u) => cents_words((u + 50) / 100),
    }
}

fn opt(o: Option<String>) -> String {
    o.unwrap_or_else(|| NOT_GIVEN.into())
}

pub fn owners_words(owners: &[Owner], filed: usize) -> String {
    let one = |o: &Owner| {
        let name = o.name.clone().unwrap_or_else(|| "name not given".into());
        if o.role.is_empty() {
            name
        } else {
            format!("{name} ({})", o.role)
        }
    };
    let others = filed.max(owners.len()).saturating_sub(1);
    match owners.first() {
        None => "an insider (name not given)".into(),
        Some(o) if others == 0 => one(o),
        Some(o) => format!(
            "{} and {others} other{}",
            one(o),
            if others == 1 { "" } else { "s" }
        ),
    }
}

fn class_of(r: &Row) -> String {
    r.security
        .as_deref()
        .map(|s| s.chars().take(60).collect())
        .unwrap_or_else(|| format!("a class {NOT_GIVEN}"))
}

fn after_words(r: Option<&Row>) -> String {
    let Some(r) = r else {
        return format!("held after: {NOT_GIVEN}");
    };
    let how = if r.direct == Some(false) {
        ", indirectly"
    } else {
        ""
    };
    match (r.after_shares, r.after_value) {
        (Some(s), _) => format!(
            "holds {} shares of {} after{how}",
            shares_words(s),
            class_of(r)
        ),
        (None, Some(v)) => format!(
            "holds {} worth of {} after{how}",
            dollars_words(v),
            class_of(r)
        ),
        _ => format!("held after: {NOT_GIVEN}"),
    }
}

fn code_side(code: &str) -> Option<bool> {
    match code {
        "P" | "A" | "L" => Some(true),
        "S" | "D" | "F" | "U" => Some(false),
        _ => None,
    }
}

pub fn side_word(r: &Row) -> Option<String> {
    let code = r.code.as_deref().unwrap_or("");
    let side = |a: bool| if a { "acquired" } else { "disposed" };
    match (code_side(code), r.acquired) {
        (Some(s), Some(a)) if s == a => None,
        (Some(_), None) => None,
        (Some(_), Some(a)) => Some(format!("filed as {}", side(a))),
        (None, Some(a)) => Some(side(a).into()),
        (None, None) => Some(format!("acquired or disposed: {NOT_GIVEN}")),
    }
}

fn trade_words(r: &Row) -> String {
    let code = r.code.as_deref().unwrap_or("");
    let side = side_word(r).map(|s| format!(" ({s})")).unwrap_or_default();
    let verb = match code {
        "P" => format!("BOUGHT{side}"),
        "S" => format!("SOLD{side}"),
        _ => format!("{}{side}:", code_words(code)),
    };
    let size = match (r.shares, r.value) {
        (Some(s), _) => format!("{} shares", shares_words(s)),
        (None, Some(v)) => format!("{} worth (shares {NOT_GIVEN})", dollars_words(v)),
        _ => format!("shares {NOT_GIVEN}"),
    };
    let price = match r.price {
        _ if r.free() => " at no price".to_string(),
        Some(p) => format!(" at {}", price_words(p)),
        None if r.value.is_none() => format!(" at a price {NOT_GIVEN}"),
        None => String::new(),
    };
    let total = match (r.shares, r.total()) {
        (Some(_), Some(t)) => format!(" = {}", r.total_words(t)),
        _ => String::new(),
    };
    format!("{verb} {size}{price}{total}")
}

fn sum_words(verb: &str, rows: &[&Row], class: Option<&str>) -> String {
    let add = |a: Option<i128>, b: Option<i128>| a?.checked_add(b?);
    let shares = rows
        .iter()
        .map(|r| r.shares.and_then(units))
        .fold(Some(0), add);
    let free = rows.iter().filter(|r| r.free()).count();
    let priced: Vec<&&Row> = rows.iter().filter(|r| !r.free()).collect();
    let total = priced.iter().map(|r| r.total()).fold(Some(0), add);
    let of = class.map(|c| format!(" of {c}")).unwrap_or_default();
    let size = match shares {
        Some(s) => format!("{} shares{of}", units_words(s)),
        None => format!("(shares{of} {NOT_GIVEN} on every line)"),
    };
    let total = match total {
        _ if priced.is_empty() => " at no price".to_string(),
        Some(0) if priced.iter().all(|r| r.total_is_nothing()) => " = $0".to_string(),
        Some(t) => format!(" = {}", cents_words(t)),
        None => format!(", total {NOT_GIVEN}"),
    };
    let free = match free {
        0 => String::new(),
        _ if priced.is_empty() => String::new(),
        n => format!(" ({n} at no price)"),
    };
    let odd: Vec<String> = rows.iter().filter_map(|r| side_word(r)).collect();
    let odd = match odd.first() {
        Some(w) => format!(" ({} {w})", odd.len()),
        None => String::new(),
    };
    format!("{verb} {size}{total}{free}{odd}")
}

pub fn form4_headline(tickers: &str, f: &Form4) -> String {
    let who = owners_words(&f.owners, f.filed_owners);
    let head = if f.amended {
        format!("{tickers} insider (amended Form 4, lines added or changed):")
    } else {
        format!("{tickers} insider:")
    };
    let trades: Vec<&Row> = f
        .rows
        .iter()
        .filter(|r| !r.derivative && !r.holding)
        .collect();
    let deriv = f.rows.iter().filter(|r| r.derivative && !r.holding).count();
    let deriv_words = match deriv {
        0 => String::new(),
        1 => "; 1 option or other derivative trade".into(),
        n => format!("; {n} option or other derivative trades"),
    };
    let what = match trades.as_slice() {
        [] if deriv > 0 => format!(
            "made {deriv} option or other derivative trade{}",
            if deriv == 1 { "" } else { "s" }
        ),
        [] => "reports holdings only".into(),
        [r] => format!("{}; {}{deriv_words}", trade_words(r), after_words(Some(r))),
        many => {
            let mut classes: Vec<String> = vec![];
            for r in many {
                if !classes.contains(&class_of(r)) {
                    classes.push(class_of(r));
                }
            }
            let named = classes.len() > 1;
            let mut parts = vec![];
            let mut summed = 0;
            for (code, verb) in [("S", "SOLD"), ("P", "BOUGHT")] {
                for c in &classes {
                    let of: Vec<&Row> = many
                        .iter()
                        .copied()
                        .filter(|r| r.code.as_deref() == Some(code) && class_of(r) == *c)
                        .collect();
                    if !of.is_empty() {
                        summed += of.len();
                        parts.push(sum_words(verb, &of, named.then_some(c.as_str())));
                    }
                }
            }
            let other = many.len() - summed;
            if other > 0 {
                let mut codes: Vec<String> = many
                    .iter()
                    .filter(|r| !matches!(r.code.as_deref(), Some("P" | "S")))
                    .map(|r| {
                        let w = code_words(r.code.as_deref().unwrap_or(""));
                        match side_word(r) {
                            Some(s) => format!("{w}, {s}"),
                            None => w,
                        }
                    })
                    .collect();
                codes.dedup();
                parts.push(format!("{other} more: {}", codes.join(", ")));
            }
            let after: Vec<String> = classes
                .iter()
                .map(|c| after_words(many.iter().copied().rfind(|r| class_of(r) == *c)))
                .collect();
            format!(
                "made {}: {}; {}{deriv_words}",
                f.cut_words()
                    .unwrap_or_else(|| format!("{} transactions", many.len())),
                parts.join("; "),
                after.join("; ")
            )
        }
    };
    match f.cut_words() {
        Some(cut) if trades.len() < 2 => format!("{head} {who} {what}; {cut}"),
        _ => format!("{head} {who} {what}"),
    }
}

fn num_or(n: Option<f64>, f: fn(f64) -> String) -> String {
    n.map(f).unwrap_or_else(|| NOT_GIVEN.into())
}

pub fn form4_table(f: &Form4) -> serde_json::Value {
    let rows: Vec<serde_json::Value> = f
        .rows
        .iter()
        .map(|r| {
            let code = r.code.clone().unwrap_or_default();
            let what = if r.holding {
                "holding (no trade)".to_string()
            } else if code.is_empty() {
                NOT_GIVEN.to_string()
            } else {
                let mut w = match code_text(&code) {
                    Some(_) => format!("{} ({code})", code_words(&code)),
                    None => code_words(&code),
                };
                if r.swap {
                    w += ", equity swap";
                }
                w
            };
            let mut notes = r.notes.clone();
            if r.notes_filed > r.notes.len() {
                notes.push(format!("{} more", r.notes_filed - r.notes.len()));
            }
            serde_json::json!({
                "table": if r.derivative { "options and other derivatives" } else { "shares" },
                "security": opt(r.security.clone()),
                "underlying": r.underlying,
                "date": if r.holding { "".to_string() } else { opt(r.date.clone()) },
                "what": what,
                "code_text": code_text(&code),
                "side": match r.acquired { Some(true) => "acquired", Some(false) => "disposed", None => if r.holding { "" } else { NOT_GIVEN } },
                "shares": if r.holding { String::new() } else { match (r.shares, r.value) {
                    (Some(s), _) => shares_words(s),
                    (None, Some(_)) => format!("{NOT_GIVEN} (size given in dollars)"),
                    _ => NOT_GIVEN.into(),
                } },
                "price": if r.holding { String::new() } else if r.free() { "no price".into() } else { num_or(r.price, price_words) },
                "total": if r.holding { String::new() } else if r.free() { "none (no price)".into() } else { r.total().map_or_else(|| NOT_GIVEN.into(), |t| r.total_words(t)) },
                "after": match (r.after_shares, r.after_value) {
                    (Some(s), _) => shares_words(s),
                    (None, Some(v)) => format!("{} worth", dollars_words(v)),
                    _ => NOT_GIVEN.into(),
                },
                "direct": match r.direct {
                    Some(true) => "direct".to_string(),
                    Some(false) => match &r.nature { Some(n) => format!("indirect: {n}"), None => "indirect".into() },
                    None => NOT_GIVEN.into(),
                },
                "notes": notes,
            })
        })
        .collect();
    serde_json::json!({
        "form": f.form,
        "amended": f.amended,
        "amended_words": f.amended.then_some("An amendment: it gives only the lines added or changed, not the whole filing again."),
        "original": f.original,
        "period": opt(f.period.clone()),
        "issuer": opt(f.issuer.clone()),
        "symbol": opt(f.symbol.clone()),
        "owners": f.owners.iter().map(|o| serde_json::json!({
            "name": opt(o.name.clone()),
            "role": if o.role.is_empty() { NOT_GIVEN.to_string() } else { o.role.clone() },
        })).collect::<Vec<_>>(),
        "plan": f.plan.map(|p| if p { "yes" } else { "no" }).unwrap_or(NOT_GIVEN),
        "rows": rows,
        "cut_words": f.cut_words().map(|c| format!("{c}: the rest are in the filing at sec.gov.")),
        "owners_cut": (f.filed_owners > f.owners.len()).then(|| format!("{} people filed it, the first {} shown", f.filed_owners, f.owners.len())),
        "footnotes": f.footnotes.iter().map(|(id, t)| serde_json::json!({"id": id, "text": t})).collect::<Vec<_>>(),
        "footnotes_cut": (f.filed_footnotes > f.footnotes.len()).then(|| format!("{} footnotes, the first {} shown: the rest are in the filing at sec.gov.", f.filed_footnotes, f.footnotes.len())),
        "remarks": f.remarks,
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct Doc {
    pub seq: u32,
    pub kind: String,
    pub name: String,
    pub description: String,
}

impl Doc {
    pub fn is_ex99(&self) -> bool {
        let k = self.kind.to_ascii_uppercase();
        k == "EX-99" || k.strip_prefix("EX-99.").is_some_and(|r| !r.is_empty())
    }

    pub fn readable(&self) -> bool {
        let n = self.name.to_ascii_lowercase();
        n.ends_with(".htm") || n.ends_with(".html") || n.ends_with(".txt")
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Headers {
    pub form: Option<String>,
    pub items: Vec<String>,
    pub item_names: Vec<String>,
    pub docs: Vec<Doc>,
    pub unclosed: bool,
}

impl Headers {
    pub fn unread(&self) -> Option<&'static str> {
        if self.form.is_none() {
            Some("no form type on its header page")
        } else {
            self.docs_unread()
        }
    }

    pub fn docs_unread(&self) -> Option<&'static str> {
        if self.docs.is_empty() {
            Some("no document listed on its header page")
        } else if self.unclosed {
            Some("a document on its header page was not closed")
        } else {
            None
        }
    }
}

pub const DOCS_MAX: usize = 300;

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
}

fn after_tag<'a>(line: &'a str, tag: &str) -> Option<&'a str> {
    let i = line.find(tag)?;
    let rest = &line[i + tag.len()..];
    Some(rest.split('<').next().unwrap_or("").trim())
}

pub fn parse_headers(page: &str) -> Headers {
    let text = unescape(page);
    let mut h = Headers::default();
    let mut cur: Option<(Option<u32>, String, String, String)> = None;
    for line in text.lines() {
        let l = line.trim();
        if l.contains("<DOCUMENT>") {
            h.unclosed |= cur.is_some();
            cur = Some((None, String::new(), String::new(), String::new()));
        } else if l.contains("</DOCUMENT>") {
            if let Some((seq, kind, name, desc)) = cur.take()
                && name_ok(&name)
                && h.docs.len() < DOCS_MAX
            {
                h.docs.push(Doc {
                    seq: seq.unwrap_or(h.docs.len() as u32 + 1),
                    kind: clean_text(&kind).chars().take(30).collect(),
                    name,
                    description: clean_text(&desc).chars().take(120).collect(),
                });
            }
        } else if let Some(c) = cur.as_mut() {
            if let Some(v) = after_tag(l, "<TYPE>") {
                c.1 = v.to_string();
            } else if let Some(v) = after_tag(l, "<SEQUENCE>") {
                c.0 = v.parse().ok();
            } else if let Some(v) = after_tag(l, "<FILENAME>") {
                c.2 = v.to_string();
            } else if let Some(v) = after_tag(l, "<DESCRIPTION>") {
                c.3 = v.to_string();
            }
        } else if let Some(v) = l.strip_prefix("CONFORMED SUBMISSION TYPE:") {
            h.form
                .get_or_insert_with(|| clean_text(v).chars().take(30).collect());
        } else if let Some(v) = l.strip_prefix("ITEM INFORMATION:") {
            let v = clean_text(v);
            if !v.is_empty() && h.item_names.len() < 20 {
                h.item_names.push(v.chars().take(200).collect());
            }
        } else if let Some(v) = after_tag(l, "<ITEMS>") {
            let n = clean_text(v);
            if n.contains('.')
                && n.chars().all(|c| c.is_ascii_digit() || c == '.')
                && !h.items.contains(&n)
                && h.items.len() < 20
            {
                h.items.push(n);
            }
        }
    }
    h.unclosed |= cur.is_some();
    h
}

pub fn form_xml(h: &Headers, form: &str) -> Option<String> {
    let xml = |d: &&Doc| d.name.to_ascii_lowercase().ends_with(".xml");
    let base = form.trim_end_matches("/A");
    if let Some(d) = h
        .docs
        .iter()
        .filter(xml)
        .find(|d| d.kind.trim_end_matches("/A") == base)
    {
        return Some(d.name.clone());
    }
    let mut others = h.docs.iter().filter(xml).filter(|d| {
        let k = d.kind.to_ascii_uppercase();
        !k.starts_with("EX-")
    });
    match (others.next(), others.next()) {
        (Some(d), None) => Some(d.name.clone()),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Holder {
    pub name: Option<String>,
    pub shares: Option<f64>,
    pub percent: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Schedule {
    pub form: Option<String>,
    pub issuer: Option<String>,
    pub issuer_cik: Option<u64>,
    pub event: Option<String>,
    pub holders: Vec<Holder>,
}

fn first_named<'a, 'i>(
    n: roxmltree::Node<'a, 'i>,
    names: &[&str],
) -> Option<roxmltree::Node<'a, 'i>> {
    n.descendants()
        .find(|d| d.is_element() && names.contains(&d.tag_name().name()))
}

fn text_named(n: roxmltree::Node, names: &[&str]) -> Option<String> {
    let t = clean_text(&all_text(first_named(n, names)?));
    (!t.is_empty()).then_some(t)
}

pub fn parse_schedule13(xml: &str) -> Result<Schedule, String> {
    let doc = xml_doc(xml).map_err(|e| format!("the schedule: {e}"))?;
    let root = doc.root_element();
    if first_named(root, &["coverPageHeader", "headerData"]).is_none() {
        return Err("the document was not a Schedule 13D's or 13G's XML".into());
    }
    let people: Vec<roxmltree::Node> = root
        .descendants()
        .filter(|d| {
            d.is_element()
                && matches!(
                    d.tag_name().name(),
                    "coverPageHeaderReportingPersonDetails" | "reportingPersonInfo"
                )
        })
        .take(20)
        .collect();
    const SHARES: &[&str] = &[
        "reportingPersonBeneficiallyOwnedAggregateNumberOfShares",
        "aggregateAmountOwned",
    ];
    const PERCENT: &[&str] = &["classPercent", "percentOfClass"];
    let one = people.len() == 1;
    let num = |p: roxmltree::Node, names: &[&str]| {
        text_named(p, names)
            .or_else(|| if one { text_named(root, names) } else { None })
            .and_then(|v| number(&v))
    };
    let holders = people
        .iter()
        .map(|p| Holder {
            name: text_named(*p, &["reportingPersonName"]).map(|t| t.chars().take(100).collect()),
            shares: num(*p, SHARES),
            percent: num(*p, PERCENT),
        })
        .collect();
    Ok(Schedule {
        form: text_named(root, &["submissionType"]),
        issuer: text_named(root, &["issuerName"]).map(|t| t.chars().take(100).collect()),
        issuer_cik: text_named(root, &["issuerCik", "issuerCIK"]).and_then(|v| v.parse().ok()),
        event: text_named(
            root,
            &["eventDateRequiresFilingThisStatement", "dateOfEvent"],
        ),
        holders,
    })
}

fn percent_words(p: f64) -> String {
    let s = format!("{p:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

pub fn schedule_headline(tickers: &str, form: &str, s: &Schedule, filed_by: &[String]) -> String {
    let words = schedule_words(form);
    let Some(h) = s.holders.first() else {
        let who = filed_by.first().map_or("a holder", String::as_str);
        return format!("{tickers}: {who} filed {words}: see the filing");
    };
    let who = h
        .name
        .clone()
        .or_else(|| filed_by.first().cloned())
        .unwrap_or_else(|| "a holder (name not given)".into());
    let others = match s.holders.len() - 1 {
        0 => String::new(),
        1 => " (with 1 other)".into(),
        n => format!(" (with {n} others)"),
    };
    let pct = h
        .percent
        .map(|p| format!("{}% of the class", percent_words(p)))
        .unwrap_or_else(|| format!("percent of the class {NOT_GIVEN}"));
    let sh = h
        .shares
        .map(|n| format!("{} shares", shares_words(n)))
        .unwrap_or_else(|| format!("shares {NOT_GIVEN}"));
    format!("{tickers}: {who}{others} filed {words}: {pct}, {sh}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_address_is_built_from_checked_parts_only() {
        assert_eq!(
            latest_path(100),
            "/cgi-bin/browse-edgar?action=getcurrent&type=&company=&CIK=&owner=include&start=100&count=100&output=atom"
        );
        assert!(LATEST_COUNTS.contains(&LATEST_COUNT));
        let acc = "0001140361-26-046128";
        assert_eq!(
            headers_path(320193, acc).unwrap(),
            "/Archives/edgar/data/320193/000114036126046128/0001140361-26-046128-index-headers.html"
        );
        assert_eq!(
            doc_path(320193, acc, "xslF345X06/form4.xml").unwrap(),
            "/Archives/edgar/data/320193/000114036126046128/form4.xml"
        );
        assert_eq!(
            doc_link(320193, acc, "a8-kex991q4202609262026.htm").unwrap(),
            "https://www.sec.gov/Archives/edgar/data/320193/000114036126046128/a8-kex991q4202609262026.htm"
        );
        for bad in [
            "../x.htm",
            "a/b.htm",
            "x.htm?y=1",
            "x htm",
            "https://evil.example/x",
            ".hidden",
            "%2e%2e",
            "@x",
            "",
        ] {
            assert!(doc_path(320193, acc, bad).is_none(), "{bad}");
        }
        for bad in [
            "0001140361-26-04612",
            "000114036126046128",
            "0001140361/26/046128",
            "../../../../x",
        ] {
            assert!(headers_path(320193, bad).is_none(), "{bad}");
        }
        assert!(headers_path(0, acc).is_none());
    }

    pub(crate) fn fixture(f: &str) -> String {
        std::fs::read_to_string(format!("{}/tests/fixtures/{f}", env!("CARGO_MANIFEST_DIR")))
            .unwrap()
    }

    #[test]
    fn the_latest_filings_feed_reads_each_entry_and_its_role() {
        let (l, bad) = parse_latest(&fixture("sec_latest.xml")).unwrap();
        assert_eq!(bad, 1);
        assert_eq!(l.len(), 7);
        assert_eq!(l[0].form, "8-K");
        assert_eq!(l[0].cik, 320193);
        assert_eq!(l[0].role, "Filer");
        assert_eq!(l[0].accession, "0000320193-26-000130");
        assert_eq!(l[0].items, ["2.02", "9.01"]);
        assert_eq!(l[0].updated.to_rfc3339(), "2026-12-02T23:02:11+00:00");
        assert_eq!((l[1].role.as_str(), l[1].cik), ("Reporting", 2078476));
        assert_eq!((l[2].role.as_str(), l[2].cik), ("Issuer", 1552033));
        assert_eq!(l[2].name, "TransUnion");
        assert_eq!(l[4].form, "SCHEDULE 13D/A");
        assert_eq!((l[4].role.as_str(), l[4].cik), ("Subject", 1425287));
        assert_eq!(l[5].name, "Big (Holdings) Corp");
        assert_eq!(l[5].cik, 77777);
        assert_eq!(l[6].items, ["5.02"]);
        let fits: Vec<bool> = l
            .iter()
            .map(|x| kind_of(&x.form).is_some_and(|k| role_fits(k, &x.role)))
            .collect();
        assert_eq!(fits, [true, false, true, false, true, false, true]);
        for f in FEED_FORMS {
            assert!(kind_of(f).is_some(), "{f}");
        }
        assert_eq!(kind_of("SC 13G/A"), Some(Kind::Holder));
        assert_eq!(kind_of("10-Q"), None);
        assert!(parse_latest("<html><title>x</title></html>").is_err());
        assert!(parse_latest("not xml").is_err());
    }

    #[test]
    fn a_title_is_read_from_its_end() {
        assert_eq!(
            title_parts("4 - TransUnion (0001552033) (Issuer)"),
            Some(("TransUnion".into(), 1552033, "Issuer".into()))
        );
        assert_eq!(
            title_parts("SCHEDULE 13G - A (B) - C Fund (0000000042) (Filed by)"),
            Some(("A (B) - C Fund".into(), 42, "Filed by".into()))
        );
        for bad in [
            "4 - No Cik (Issuer)",
            "4 - Long (00000000001) (Issuer)",
            "4 - Zero (0000000000) (Issuer)",
            "",
        ] {
            assert_eq!(title_parts(bad), None, "{bad}");
        }
        assert_eq!(
            items_in("Item 7.01: x <br>Item 7.01: x Item 9.01."),
            ["7.01", "9.01"]
        );
        assert_eq!(items_in("Item <b>"), Vec::<String>::new());
    }

    #[test]
    fn a_line_says_when_it_was_filed_and_read() {
        let at = |s: &str| DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc);
        assert_eq!(
            age_words(
                at("2026-12-02T18:02:11-05:00"),
                at("2026-12-02T18:03:40-05:00")
            ),
            "filed 6:02 pm, read 6:03 pm"
        );
        assert_eq!(
            age_words(
                at("2026-12-01T21:59:00-05:00"),
                at("2026-12-02T06:01:00-05:00")
            ),
            "filed Dec 1 9:59 pm, read Dec 2 6:01 am"
        );
        let long = with_age(&"word ".repeat(100), "filed 6:02 pm, read 6:03 pm");
        assert!(long.ends_with(" · filed 6:02 pm, read 6:03 pm"), "{long}");
        assert!(long.chars().count() <= crate::HEADLINE_MAX);
        assert_eq!(
            event_line("AAPL", "8-K", &["2.02".into(), "9.01".into()]),
            "AAPL 8-K: Item 2.02, results of operations (earnings)"
        );
        assert_eq!(event_line("X", "8-K/A", &[]), "X filed an amended 8-K");
        assert_eq!(schedule_words("SCHEDULE 13D/A"), "an amended Schedule 13D");
        assert_eq!(schedule_words("SC 13G"), "a Schedule 13G");
    }

    #[test]
    fn a_form_4_reads_as_one_line_and_a_table() {
        let f = parse_form4(&fixture("sec_form4.xml")).unwrap();
        assert_eq!(
            form4_headline("NVDA", &f),
            "NVDA insider: Jane Doe (CFO) SOLD 10,000 shares at $141.20 = $1,412,000; holds 85,300 shares of Common Stock after"
        );
        let t = form4_table(&f);
        let rows = t["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["what"], "sold (S)");
        assert_eq!(rows[0]["date"], "2026-11-25");
        assert_eq!(rows[0]["shares"], "10,000");
        assert_eq!(rows[0]["price"], "$141.20");
        assert_eq!(rows[0]["total"], "$1,412,000");
        assert_eq!(rows[0]["after"], "85,300");
        assert_eq!(rows[0]["direct"], "direct");
        assert_eq!(rows[0]["notes"], serde_json::json!(["F1"]));
        assert_eq!(
            rows[0]["code_text"],
            "Open market or private sale of non-derivative or derivative security"
        );
        assert_eq!(rows[1]["what"], "holding (no trade)");
        assert_eq!(rows[1]["direct"], "indirect: By family trust");
        assert!(
            t["footnotes"][0]["text"]
                .as_str()
                .unwrap()
                .starts_with("The price reported is a weighted average price.")
        );
        assert_eq!(t["owners"][0]["role"], "CFO");
        assert_eq!(t["plan"], "no");
        let r = t["remarks"].as_str().unwrap();
        assert!(!r.contains('<') && !r.contains("alert"), "{r}");
        assert!(r.contains("Not markup"), "{r}");
    }

    #[test]
    fn a_total_of_exactly_nothing_is_0_dollars_and_one_that_rounds_to_it_under_a_cent() {
        let f = parse_form4(&fixture("sec_form4_odd.xml")).unwrap();
        let mut zero = f.rows[1].clone();
        zero.code = Some("S".into());
        zero.shares = Some(0.0);
        zero.price = Some(141.2);
        zero.value = None;
        assert_eq!(zero.total(), Some(0));
        let line = trade_words(&zero);
        assert!(line.ends_with("0 shares at $141.20 = $0"), "{line}");
        let mut h = f.clone();
        h.rows = vec![zero.clone()];
        assert_eq!(form4_table(&h)["rows"][0]["total"], "$0");
        assert!(form4_headline("TRU", &h).contains("= $0"));
        h.rows = vec![zero.clone(), zero.clone()];
        let both = form4_headline("TRU", &h);
        assert!(both.contains("0 shares = $0"), "{both}");
        let mut tiny = zero;
        tiny.shares = Some(1.0);
        tiny.price = Some(0.004);
        assert!(trade_words(&tiny).ends_with("= under a cent"));
        h.rows = vec![tiny];
        assert_eq!(form4_table(&h)["rows"][0]["total"], "under a cent");
    }

    #[test]
    fn a_form_4s_odd_shapes_are_read_and_never_guessed() {
        let f = parse_form4(&fixture("sec_form4_odd.xml")).unwrap();
        assert!(f.amended);
        assert_eq!(f.original.as_deref(), Some("2026-11-24"));
        assert_eq!(f.plan, Some(true));
        assert_eq!(f.owners.len(), 3);
        assert_eq!(f.owners[0].role, "director, 10% owner");
        assert_eq!(f.owners[2].name, None);
        assert_eq!(f.owners[2].role, "Member of a 13(d) group");
        assert_eq!(
            form4_headline("TRU", &f),
            "TRU insider (amended Form 4, lines added or changed): Big Holder LP (director, 10% owner) and 2 others made 4 transactions: SOLD (shares not given on every line), total not given; BOUGHT 1,000 shares at no price; 1 more: other (code Q), acquired; holds 1,005 shares of Common Stock after; 1 option or other derivative trade"
        );
        let t = form4_table(&f);
        let rows = t["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 5);
        assert_eq!(rows[0]["shares"], "not given (size given in dollars)");
        assert_eq!(rows[0]["price"], "not given");
        assert_eq!(rows[0]["total"], "$50,000");
        assert_eq!(rows[0]["after"], "$2,500,000 worth");
        assert_eq!(rows[1]["shares"], "42.9157");
        assert_eq!(rows[1]["price"], "not given");
        assert_eq!(rows[1]["total"], "not given");
        assert_eq!(rows[1]["after"], "not given");
        assert_eq!(rows[1]["direct"], "not given");
        assert_eq!(rows[1]["what"], "sold (S), equity swap");
        assert_eq!(rows[1]["notes"], serde_json::json!(["F2", "F3"]));
        assert_eq!(rows[2]["price"], "no price");
        assert_eq!(rows[2]["total"], "none (no price)");
        assert_eq!(rows[2]["direct"], "indirect");
        assert_eq!(rows[3]["what"], "other (code Q)");
        assert_eq!(rows[3]["code_text"], serde_json::Value::Null);
        assert_eq!(rows[3]["direct"], "not given");
        assert_eq!(rows[4]["table"], "options and other derivatives");
        assert_eq!(rows[4]["what"], "option exercised or converted (M)");
        assert_eq!(rows[4]["underlying"], "Common Stock");
        assert_eq!(t["owners"][2]["name"], "not given");
        assert!(
            t["amended_words"]
                .as_str()
                .unwrap()
                .contains("only the lines added or changed")
        );
        let mut g = f.clone();
        g.rows.retain(|r| r.derivative);
        assert!(
            form4_headline("TRU", &g)
                .ends_with("and 2 others made 1 option or other derivative trade")
        );
        g.rows.clear();
        assert!(form4_headline("TRU", &g).ends_with("reports holdings only"));
        let mut h = f.clone();
        h.rows = vec![f.rows[1].clone()];
        h.amended = false;
        assert_eq!(
            form4_headline("TRU", &h),
            "TRU insider: Big Holder LP (director, 10% owner) and 2 others SOLD 42.9157 shares at a price not given; held after: not given"
        );
        h.rows = vec![f.rows[0].clone()];
        assert!(form4_headline("TRU", &h).contains(
            "SOLD $50,000 worth (shares not given); holds $2,500,000 worth of Common Stock after"
        ));
        let mut grant = f.rows[2].clone();
        grant.code = Some("A".into());
        h.rows = vec![grant.clone()];
        let line = form4_headline("TRU", &h);
        assert!(
            line.contains(
                "grant or award: 1,000 shares at no price; holds 1,000 shares of Common Stock after, indirectly"
            ),
            "{line}"
        );
        assert!(!line.contains("$0"), "{line}");
        let mut buy = f.rows[2].clone();
        buy.price = Some(10.0);
        let mut free_buy = f.rows[2].clone();
        free_buy.price = Some(0.0);
        h.rows = vec![buy, free_buy];
        assert!(
            form4_headline("TRU", &h).contains("BOUGHT 2,000 shares = $10,000 (1 at no price)")
        );
        let mut gift = f.rows[2].clone();
        gift.code = Some("G".into());
        gift.acquired = Some(false);
        h.rows = vec![gift.clone()];
        assert!(form4_headline("TRU", &h).contains("gift (disposed): 1,000 shares at no price"));
        gift.acquired = None;
        h.rows = vec![gift];
        assert!(
            form4_headline("TRU", &h)
                .contains("gift (acquired or disposed: not given): 1,000 shares")
        );
        let mut odd_sale = f.rows[1].clone();
        odd_sale.acquired = Some(true);
        h.rows = vec![odd_sale.clone()];
        assert!(form4_headline("TRU", &h).contains("SOLD (filed as acquired) 42.9157 shares"));
        h.rows = vec![odd_sale, f.rows[1].clone()];
        assert!(
            form4_headline("TRU", &h)
                .contains("SOLD 85.8314 shares, total not given (1 filed as acquired)")
        );
        for (code, said) in [
            ("P", false),
            ("S", false),
            ("A", false),
            ("M", true),
            ("J", true),
        ] {
            let mut r = f.rows[2].clone();
            r.code = Some(code.into());
            r.acquired = Some(true);
            assert_eq!(side_word(&r).is_some(), said || code == "S", "{code}");
        }
        assert_eq!(code_words("G"), "gift");
        assert_eq!(code_words("XX"), "other (code XX)");
        assert_eq!(CODES.len(), 20);
        assert!(parse_form4("<html/>").is_err());
        assert!(parse_form4("<ownershipDocument").is_err());
        for (s, n) in [
            ("1,065,919", 1065919.0),
            ("42.9157", 42.9157),
            ("7.48", 7.48),
            ("$5", 5.0),
        ] {
            assert_eq!(number(s), Some(n));
        }
        for s in ["", "n/a", "1.2.3", "NaN", "inf"] {
            assert_eq!(number(s), None, "{s}");
        }
        assert_eq!(
            (flag("1"), flag("false"), flag("yes")),
            (Some(true), Some(false), None)
        );
        assert_eq!(price_words(349.38), "$349.38");
        assert_eq!(price_words(0.1234), "$0.1234");
        assert_eq!(dollars_words(19_219_900.4), "$19,219,900");
        assert_eq!(price_words(1.9999999996), "$2.00");
        assert_eq!(price_words(1.999), "$1.999");
        assert_eq!(price_words(0.004), "under a cent ($0.004)");
        assert_eq!(price_words(-1.5), "not given");
        assert_eq!(price_words(f64::INFINITY), "not given");
        assert_eq!(number("-5"), None);
        assert_eq!(number("-1.50"), None);
        assert_eq!(shares_words(-5.0), "not given");
        assert_eq!(shares_words(42.91574), "42.9157");
        assert_eq!(shares_words(1e13), "not given");
        assert_eq!(dollars_words(0.4), "$0.40");
        assert_eq!(dollars_words(0.004), "under a cent");
        assert_eq!(price_words(0.00001), "under a cent");
        assert_eq!(cents_words(0), "under a cent");
        for (price, words) in [
            (0.00001, "at under a cent = under a cent"),
            (0.004, "at under a cent ($0.004) = under a cent"),
        ] {
            let mut tiny = f.rows[1].clone();
            tiny.code = Some("S".into());
            tiny.shares = Some(1.0);
            tiny.price = Some(price);
            tiny.value = None;
            let line = trade_words(&tiny);
            assert!(line.contains(words), "{line}");
            assert!(!line.split_whitespace().any(|w| w == "$0.00"), "{line}");
            let mut g = h.clone();
            g.rows = vec![tiny];
            let t = form4_table(&g);
            assert_ne!(t["rows"][0]["price"], "$0.00");
            assert_eq!(t["rows"][0]["total"], "under a cent");
        }
        assert_eq!(cents_words(141_200_000), "$1,412,000");
        let mut huge = f.rows[1].clone();
        huge.shares = Some(FIGURE_MOST);
        huge.price = Some(FIGURE_MOST);
        assert_eq!(huge.total(), None);
        h.rows = vec![huge.clone(), huge];
        let line = form4_headline("TRU", &h);
        assert!(line.contains("total not given"), "{line}");
        assert!(!line.contains("inf"), "{line}");
        let mut cent = f.rows[1].clone();
        cent.shares = Some(3.0);
        cent.price = Some(0.13);
        assert_eq!(cent.total(), Some(39));
        h.rows = vec![cent];
        assert!(form4_headline("TRU", &h).contains("SOLD 3 shares at $0.13 = $0.39"));
        let class = |s: &str, n: f64, after: f64| {
            let mut r = f.rows[1].clone();
            (r.security, r.shares, r.price) = (Some(s.into()), Some(n), Some(10.0));
            (r.after_shares, r.direct) = (Some(after), Some(true));
            r
        };
        h.rows = vec![
            class("Class A Common Stock", 100.0, 900.0),
            class("Class B Common Stock", 50.0, 5.0),
            class("Class A Common Stock", 10.0, 890.0),
        ];
        assert!(form4_headline("TRU", &h).ends_with(
            "made 3 transactions: SOLD 110 shares of Class A Common Stock = $1,100; SOLD 50 shares of Class B Common Stock = $500; holds 890 shares of Class A Common Stock after; holds 5 shares of Class B Common Stock after"
        ));
    }

    #[test]
    fn a_header_page_names_the_form_the_items_and_the_documents() {
        let h = parse_headers(&fixture("sec_8k_headers.txt"));
        assert_eq!(h.unread(), None);
        let page = fixture("sec_8k_headers.txt");
        let no_form = page.replace("CONFORMED SUBMISSION TYPE:", "SUBMISSION:");
        assert_eq!(
            parse_headers(&no_form).unread(),
            Some("no form type on its header page")
        );
        let last = page.rfind("</DOCUMENT>").unwrap();
        let open = format!("{}{}", &page[..last], &page[last + "</DOCUMENT>".len()..]);
        let h2 = parse_headers(&open);
        assert_eq!(h2.docs.len(), 4);
        assert_eq!(
            h2.unread(),
            Some("a document on its header page was not closed")
        );
        let none = page.replace("</DOCUMENT>", "");
        assert_eq!(
            parse_headers(&none).unread(),
            Some("no document listed on its header page")
        );
        assert_eq!(h.form.as_deref(), Some("8-K"));
        assert_eq!(h.items, ["2.02", "9.01"]);
        assert_eq!(h.item_names.len(), 2);
        let names: Vec<&str> = h.docs.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "aapl-20261202.htm",
                "a8-kex991q4202609262026.htm",
                "a8-kex992slides.pdf",
                "logo.jpg",
                "aapl-20261202.xsd"
            ]
        );
        let ex: Vec<(u32, bool)> = h
            .docs
            .iter()
            .filter(|d| d.is_ex99())
            .map(|d| (d.seq, d.readable()))
            .collect();
        assert_eq!(ex, [(2, true), (3, false)]);
        assert_eq!(form_xml(&h, "8-K"), None);
        assert_eq!(
            cik_in_link(
                "https://www.sec.gov/Archives/edgar/data/320193/000032019326000130/0000320193-26-000130-index.htm"
            ),
            Some(320193)
        );
        for bad in [
            "https://evil.example/Archives/edgar/data/320193/x",
            "https://www.sec.gov/Archives/edgar/data//x",
            "https://www.sec.gov/Archives/edgar/data/12345678901/x",
        ] {
            assert_eq!(cik_in_link(bad), None, "{bad}");
        }
        let f = parse_headers(&fixture("sec_form4_headers.html"));
        assert_eq!(f.form.as_deref(), Some("4"));
        assert_eq!(f.docs.len(), 1);
        assert_eq!(form_xml(&f, "4/A"), Some("wk-form4_1796072780.xml".into()));
        assert_eq!(parse_headers("nothing here"), Headers::default());
    }

    #[test]
    fn a_schedule_13d_or_13g_names_the_holder_the_percent_and_the_shares() {
        let g = parse_schedule13(&fixture("sec_13g.xml")).unwrap();
        assert_eq!(g.issuer_cik, Some(1425287));
        assert_eq!(
            schedule_headline("WKHS", "SCHEDULE 13G", &g, &[]),
            "WKHS: Example Index Advisers LP filed a Schedule 13G: 7.48% of the class, 1,234,567 shares"
        );
        let d = parse_schedule13(&fixture("sec_13d.xml")).unwrap();
        assert_eq!(d.issuer_cik, Some(1425287));
        assert_eq!(d.event.as_deref(), Some("11/30/2026"));
        assert_eq!(
            schedule_headline("WKHS", "SCHEDULE 13D/A", &d, &[]),
            "WKHS: Motive GM Holdings II LLC (with 1 other) filed an amended Schedule 13D: 4.7% of the class, 2,500,000 shares"
        );
        assert_eq!(d.holders[1].percent, None);
        let none = Schedule::default();
        assert_eq!(
            schedule_headline("WKHS", "SC 13G", &none, &["A Fund".into()]),
            "WKHS: A Fund filed a Schedule 13G: see the filing"
        );
        assert!(parse_schedule13(&fixture("sec_form4.xml")).is_err());
    }

    #[test]
    fn bytes_read_as_the_feed_declares_or_as_utf8() {
        assert_eq!(latin1(b"Soci\xe9t\xe9"), "Société");
        assert_eq!(text_of("Société".as_bytes()), "Société");
        assert_eq!(text_of(b"caf\xe9"), "café");
    }
}
