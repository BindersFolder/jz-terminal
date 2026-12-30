use chrono::NaiveDate;
use serde::Serialize;
use serde_json::Value;

pub const SHARES_TAG: &str = "EntityCommonStockSharesOutstanding";
pub const US_GAAP_SHARES_TAG: &str = "CommonStockSharesOutstanding";
pub const FLOAT_TAG: &str = "EntityPublicFloat";
/// Share counts below this are treated as bad/unit-mismatched data, never as a tiny float.
pub const MIN_SANE_SHARES: f64 = 100_000.0;
/// Share counts older than ~18 months are too stale to pass the float pillar.
pub const MAX_SHARE_AGE_DAYS: i64 = 548;

pub fn taxonomy_concept_path(cik: u64, taxonomy: &str, tag: &str) -> String {
    format!("/api/xbrl/companyconcept/CIK{cik:010}/{taxonomy}/{tag}.json")
}

pub fn concept_path(cik: u64, tag: &str) -> String {
    taxonomy_concept_path(cik, "dei", tag)
}

pub fn clean_field(s: &str, max: usize) -> String {
    let t = news::clean_text(s);
    if t.chars().count() > max {
        let mut c: String = t.chars().take(max.saturating_sub(1)).collect();
        c.push('…');
        c
    } else {
        t
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Fact {
    pub value: f64,
    pub end: NaiveDate,
    pub filed: NaiveDate,
    pub form: String,
    pub accn: String,
}

fn date(v: &Value) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(v.as_str()?, "%Y-%m-%d").ok()
}

pub fn latest(v: &Value, unit: &str) -> Option<Fact> {
    let facts: Vec<Fact> = v["units"][unit]
        .as_array()?
        .iter()
        .filter_map(|f| {
            let value = f["val"].as_f64().filter(|x| x.is_finite() && *x >= 0.0)?;
            Some(Fact {
                value,
                end: date(&f["end"])?,
                filed: date(&f["filed"])?,
                form: clean_field(f["form"].as_str().unwrap_or(""), 40),
                accn: clean_field(f["accn"].as_str().unwrap_or(""), 40),
            })
        })
        .collect();
    let key = facts.iter().map(|f| (f.filed, f.end)).max()?;
    facts
        .iter()
        .filter(|f| (f.filed, f.end) == key)
        .map(|top| {
            let mut out = top.clone();
            out.value = facts
                .iter()
                .filter(|f| f.accn == top.accn && f.end == top.end)
                .map(|f| f.value)
                .sum();
            out
        })
        .max_by(|a, b| a.value.total_cmp(&b.value))
}

pub fn best_shares_ceiling(dei: Option<&Value>, us_gaap: Option<&Value>) -> Option<Fact> {
    let a = dei
        .and_then(|v| latest(v, "shares"))
        .filter(|f| f.value >= MIN_SANE_SHARES);
    let b = us_gaap
        .and_then(|v| latest(v, "shares"))
        .filter(|f| f.value >= MIN_SANE_SHARES);
    match (a, b) {
        (Some(x), Some(y)) => match (x.filed, x.end).cmp(&(y.filed, y.end)) {
            std::cmp::Ordering::Greater => Some(x),
            std::cmp::Ordering::Less => Some(y),
            std::cmp::Ordering::Equal => {
                if x.value >= y.value {
                    Some(x)
                } else {
                    Some(y)
                }
            }
        },
        (a, b) => a.or(b),
    }
}

pub fn finnhub_shares_ceiling(v: &Value, today: NaiveDate) -> Option<Fact> {
    let millions = v["shareOutstanding"]
        .as_f64()
        .filter(|x| x.is_finite() && *x > 0.0)?;
    let shares = (millions * 1_000_000.0).round();
    if !(MIN_SANE_SHARES..=1.0e12).contains(&shares) {
        return None;
    }
    let usd = v["currency"]
        .as_str()
        .is_some_and(|c| c.trim().eq_ignore_ascii_case("USD"));
    if !usd {
        return None;
    }
    Some(Fact {
        value: shares,
        end: today,
        filed: today,
        form: "Finnhub profile2".into(),
        accn: String::new(),
    })
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Filing {
    pub form: String,
    pub filed: NaiveDate,
    pub items: String,
}

/// A line of the filings table in the SEC's submissions answer.
struct FilingRow {
    /// Its place in the table, newest first.
    at: usize,
    form: String,
    filed: NaiveDate,
    items: String,
    desc: String,
}

impl FilingRow {
    fn is_8k_with(&self, item: &str) -> bool {
        self.form.starts_with("8-K") && self.items.split(',').any(|it| it.trim() == item)
    }

    fn tells_reverse_split(&self) -> bool {
        let d = self.desc.to_ascii_lowercase();
        (d.contains("reverse") && d.contains("split")) || d.contains("share consolidation")
    }
}

fn filing_rows(submissions: &Value) -> Vec<FilingRow> {
    let r = &submissions["filings"]["recent"];
    let (Some(forms), Some(dates)) = (r["form"].as_array(), r["filingDate"].as_array()) else {
        return vec![];
    };
    let text = |column: &str, at: usize, most: usize| {
        clean_field(r[column][at].as_str().unwrap_or(""), most)
    };
    let rows = forms.iter().zip(dates).enumerate();
    rows.filter_map(|(at, (f, d))| {
        Some(FilingRow {
            at,
            form: clean_field(f.as_str()?, 40),
            filed: date(d)?,
            items: text("items", at, 80),
            desc: text("primaryDocDescription", at, 200),
        })
    })
    .collect()
}

pub fn recent_filings(v: &Value) -> Vec<Filing> {
    let rows = filing_rows(v).into_iter();
    rows.map(|x| Filing {
        form: x.form,
        filed: x.filed,
        items: x.items,
    })
    .collect()
}

pub(crate) const ANY_424B: &str = "Form 424B prospectus / supplement";

/// The forms by which a company offers shares, and their words.
pub(crate) const OFFERING_FORMS: &[(&str, &str)] = &[
    ("S-1", "Form S-1 registration statement"),
    ("S-1/A", "amended Form S-1/A registration statement"),
    ("S-1MEF", "Form S-1MEF upsized offering registration"),
    ("S-3", "Form S-3 shelf registration"),
    ("S-3/A", "amended Form S-3/A shelf registration"),
    ("S-3ASR", "Form S-3ASR automatic shelf registration"),
    ("S-3MEF", "Form S-3MEF upsized shelf registration"),
    ("F-1", "Form F-1 foreign issuer registration"),
    ("F-1/A", "amended Form F-1/A foreign issuer registration"),
    ("F-1MEF", "Form F-1MEF upsized foreign offering"),
    ("F-3", "Form F-3 foreign shelf registration"),
    ("F-3/A", "amended Form F-3/A foreign shelf registration"),
    ("F-3ASR", "Form F-3ASR automatic foreign shelf registration"),
    ("F-3MEF", "Form F-3MEF upsized foreign shelf"),
    ("424B1", ANY_424B),
    ("424B2", ANY_424B),
    ("424B3", "Form 424B3 prospectus supplement"),
    ("424B4", "Form 424B4 final offering prospectus"),
    ("424B5", "Form 424B5 prospectus supplement"),
    ("424B7", ANY_424B),
];

pub fn changes_shares(f: &Filing) -> Option<&'static str> {
    if OFFERING_FORMS.iter().any(|(form, _)| *form == f.form) {
        return Some("an offering or prospectus filing");
    }
    if f.form.starts_with("8-K") {
        let items: Vec<&str> = f.items.split(',').map(str::trim).collect();
        if items.contains(&"3.03") {
            return Some("an 8-K on changed rights of holders (as in a reverse split)");
        }
        if items.contains(&"5.03") {
            return Some("an 8-K amending the articles (a split or a new name)");
        }
    }
    None
}

pub fn stale_since(filings: &[Filing], since: NaiveDate) -> Option<(Filing, &'static str)> {
    filings
        .iter()
        .filter(|f| f.filed > since)
        .filter_map(|f| changes_shares(f).map(|w| (f.clone(), w)))
        .max_by_key(|(f, _)| f.filed)
}

pub fn foreign_filer(filings: &[Filing]) -> bool {
    let has = |p: &[&str]| filings.iter().any(|f| p.contains(&f.form.as_str()));
    has(&["20-F", "20-F/A", "40-F", "6-K"]) && !has(&["10-K", "10-K/A", "10-Q", "10-Q/A"])
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Profile {
    pub name: String,
    pub exchange: Option<String>,
    pub sic: Option<String>,
    pub sector: Option<String>,
    pub country: Option<String>,
    pub business_code: Option<String>,
    pub incorporation: Option<String>,
}

const US_STATES: &[&str] = &[
    "AL", "AK", "AZ", "AR", "CA", "CO", "CT", "DE", "DC", "FL", "GA", "HI", "ID", "IL", "IN", "IA",
    "KS", "KY", "LA", "ME", "MD", "MA", "MI", "MN", "MS", "MO", "MT", "NE", "NV", "NH", "NJ", "NM",
    "NY", "NC", "ND", "OH", "OK", "OR", "PA", "RI", "SC", "SD", "TN", "TX", "UT", "VT", "VA", "WA",
    "WV", "WI", "WY", "PR", "GU", "VI", "AS", "MP", "UM",
];

pub fn profile(v: &Value) -> Option<Profile> {
    let text = |x: &Value| {
        x.as_str()
            .map(|t| clean_field(t, 120))
            .filter(|t| !t.is_empty())
    };
    let name = text(&v["name"])?;
    let a = &v["addresses"]["business"];
    let business_code = text(&a["stateOrCountry"]);
    let country = match business_code.as_deref() {
        Some(c) if US_STATES.contains(&c) => Some("US".to_string()),
        Some(_) => text(&a["stateOrCountryDescription"]),
        None => None,
    };
    let incorp_code = text(&v["stateOfIncorporation"]);
    let incorporation = match text(&v["stateOfIncorporationDescription"]) {
        Some(desc) => {
            if incorp_code
                .as_deref()
                .and_then(edgar_country_code)
                .is_some_and(|c| c == "CN" || c == "HK")
                && edgar_country_code(&desc).is_none()
            {
                incorp_code
            } else {
                Some(desc)
            }
        }
        None => incorp_code,
    };
    Some(Profile {
        name,
        exchange: v["exchanges"]
            .as_array()
            .and_then(|e| e.first())
            .and_then(text),
        sic: text(&v["sic"]),
        sector: text(&v["sicDescription"]),
        country,
        business_code,
        incorporation,
    })
}

pub fn edgar_country_code(raw: &str) -> Option<&'static str> {
    let norm: String = raw
        .trim()
        .chars()
        .filter(|c| *c != '\'' && *c != '\u{2019}' && *c != '.')
        .collect::<String>()
        .to_ascii_uppercase();
    match norm.as_str() {
        "F4" | "CN" | "CHN" | "CHINA" | "PEOPLES REPUBLIC OF CHINA" | "PRC" => Some("CN"),
        "K3" | "HK" | "HKG" | "HONG KONG" | "HONG KONG SAR" | "HONG KONG, CHINA" => Some("HK"),
        "E9" | "KY" | "CAYMAN ISLANDS" => Some("KY"),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ReverseSplitFact {
    pub date: NaiveDate,
    pub confirmed: bool,
    pub form: String,
    pub detail: String,
    pub source: &'static str,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RecentIpoFact {
    pub filed: NaiveDate,
    pub form: String,
    pub days_ago: i64,
    pub source: &'static str,
}

#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct CorporateActions {
    pub reverse_split: Option<ReverseSplitFact>,
    pub recent_ipo: Option<RecentIpoFact>,
    pub delisting_notice: Option<NaiveDate>,
    pub reit: bool,
    pub spac: bool,
}

pub fn reverse_split_in_shares(
    v: &Value,
    today: NaiveDate,
    window_days: i64,
) -> Option<ReverseSplitFact> {
    let items = v["units"]["shares"].as_array()?;
    let mut by_report: std::collections::BTreeMap<(String, NaiveDate), (NaiveDate, String, f64)> =
        Default::default();
    for f in items {
        let Some(val) = f["val"].as_f64().filter(|x| x.is_finite() && *x > 0.0) else {
            continue;
        };
        let (Some(end), Some(filed)) = (date(&f["end"]), date(&f["filed"])) else {
            continue;
        };
        let accn = f["accn"].as_str().unwrap_or("").to_string();
        let form = f["form"].as_str().unwrap_or("").to_string();
        let entry = by_report.entry((accn, end)).or_insert((filed, form, 0.0));
        entry.2 += val;
    }
    let mut by_end: std::collections::BTreeMap<NaiveDate, Fact> = Default::default();
    for ((accn, end), (filed, form, value)) in by_report {
        let fact = Fact {
            value,
            end,
            filed,
            form,
            accn,
        };
        match by_end.get(&end) {
            Some(prev) if (prev.filed, prev.value) >= (fact.filed, fact.value) => {}
            _ => {
                by_end.insert(end, fact);
            }
        }
    }
    let series: Vec<Fact> = by_end.into_values().collect();
    let cutoff = today - chrono::Duration::days(window_days);
    series
        .windows(2)
        .filter_map(|w| {
            let (prev, cur) = (&w[0], &w[1]);
            if cur.filed <= today
                && cur.filed >= cutoff
                && prev.value > 0.0
                && cur.value > 0.0
                && cur.value <= prev.value * 0.5
            {
                let ratio = (prev.value / cur.value).round().max(2.0);
                Some(ReverseSplitFact {
                    date: cur.filed,
                    confirmed: false,
                    form: cur.form.clone(),
                    detail: format!(
                        "Suspected reverse split: shares fell ~{ratio:.0}:1 ({:.1}M -> {:.1}M, {} filed {})",
                        prev.value / 1e6,
                        cur.value / 1e6,
                        cur.form,
                        cur.filed
                    ),
                    source: "SEC company facts",
                })
            } else {
                None
            }
        })
        .max_by_key(|f| f.date)
}

pub fn corporate_actions(
    submissions: &Value,
    shares_concept: Option<&Value>,
    today: NaiveDate,
) -> CorporateActions {
    let rows = filing_rows(submissions);

    let cutoff_90 = today - chrono::Duration::days(90);
    let has_older_files = submissions["filings"]["files"]
        .as_array()
        .is_some_and(|a| !a.is_empty());
    let periodic = ["10-K", "10-K/A", "10-Q", "10-Q/A", "20-F", "20-F/A", "40-F"];
    let has_old_periodic = rows
        .iter()
        .any(|x| periodic.contains(&x.form.as_str()) && x.filed < cutoff_90);
    let recent_ipo = if !has_older_files && !has_old_periodic {
        let ipo_forms = ["424B4", "8-A12B", "8-A12G", "EFFECT"];
        let s1_forms = ["S-1", "S-1/A", "F-1", "F-1/A"];
        let has_old_ipo = rows
            .iter()
            .any(|x| ipo_forms.contains(&x.form.as_str()) && x.filed < cutoff_90);
        let primary = (!has_old_ipo)
            .then(|| {
                rows.iter()
                    .filter(|x| {
                        ipo_forms.contains(&x.form.as_str())
                            && x.filed >= cutoff_90
                            && x.filed <= today
                    })
                    .min_by_key(|x| x.filed)
            })
            .flatten();
        let fallback = if primary.is_none() && !rows.iter().any(|x| x.filed < cutoff_90) {
            rows.iter()
                .filter(|x| {
                    s1_forms.contains(&x.form.as_str()) && x.filed >= cutoff_90 && x.filed <= today
                })
                .min_by_key(|x| x.filed)
        } else {
            None
        };
        primary.or(fallback).map(|x| RecentIpoFact {
            filed: x.filed,
            form: x.form.clone(),
            days_ago: (today - x.filed).num_days().max(0),
            source: "SEC submissions",
        })
    } else {
        None
    };

    let mut shares_split = shares_concept.and_then(|c| reverse_split_in_shares(c, today, 180));
    if let Some(f) = shares_split.as_mut() {
        let (from, to) = (
            f.date - chrono::Duration::days(120),
            f.date + chrono::Duration::days(30),
        );
        let proof = rows.iter().find(|x| {
            x.filed >= from
                && x.filed <= to
                && (x.is_8k_with("3.03") || x.is_8k_with("5.03") || x.tells_reverse_split())
        });
        if let Some(x) = proof {
            f.confirmed = true;
            f.detail = format!(
                "{}; corroborated by {} filed {}",
                f.detail.replacen("Suspected reverse split: s", "S", 1),
                x.form,
                x.filed
            );
        }
    }
    let last_90 = || {
        rows.iter()
            .filter(|x| x.filed >= cutoff_90 && x.filed <= today)
    };
    let sub_split = last_90()
        .filter(|x| x.tells_reverse_split())
        .max_by_key(|x| x.filed)
        .map(|x| ReverseSplitFact {
            date: x.filed,
            confirmed: true,
            form: x.form.clone(),
            detail: format!("{} ({})", x.desc.trim(), x.filed),
            source: "SEC submissions",
        })
        .or_else(|| {
            last_90()
                .filter(|x| x.is_8k_with("3.03"))
                .max_by_key(|x| x.filed)
                .map(|x| ReverseSplitFact {
                    date: x.filed,
                    confirmed: false,
                    form: x.form.clone(),
                    detail: format!(
                        "{} item 3.03 on {} (share rights change / possible reverse split)",
                        x.form, x.filed
                    ),
                    source: "SEC submissions",
                })
        });
    let reverse_split = match (shares_split, sub_split) {
        (Some(a), Some(b)) => Some(if (b.date, b.confirmed) > (a.date, a.confirmed) {
            b
        } else {
            a
        }),
        (a, b) => a.or(b),
    };

    let delisting_notice = last_90()
        .filter(|x| x.is_8k_with("3.01"))
        .map(|x| x.filed)
        .max();

    let sic = submissions["sic"].as_str().unwrap_or("").trim();
    let sic_desc = submissions["sicDescription"]
        .as_str()
        .unwrap_or("")
        .to_ascii_uppercase();
    let reit = sic == "6798" || sic_desc.contains("REAL ESTATE INVESTMENT TRUST");
    let spac = sic == "6770";

    CorporateActions {
        reverse_split,
        recent_ipo,
        delisting_notice,
        reit,
        spac,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct IpoProspectusRef {
    pub form: String,
    pub filed: NaiveDate,
    pub accession: String,
    pub primary_document: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct IpoDetails {
    pub ipo_date: NaiveDate,
    pub form: String,
    pub days_ago: i64,
    pub offer_price: Option<f64>,
    pub offer_shares: Option<f64>,
    pub underwriter: Option<String>,
    pub filing_url: Option<String>,
    pub source: &'static str,
}

fn accession_family(acc: &str) -> Option<&str> {
    let prefix = acc.trim().split('-').next()?.trim();
    if prefix.is_empty()
        || !prefix.chars().all(|c| c.is_ascii_digit())
        || matches!(prefix, "9999999995" | "0000000000")
    {
        None
    } else {
        Some(prefix)
    }
}

fn registration_file_no(raw: &str) -> Option<String> {
    raw.split(|c: char| c == ',' || c.is_whitespace())
        .map(str::trim)
        .find(|tok| tok.starts_with("333-") && tok.len() > 4)
        .map(str::to_string)
}

fn ipo_stage_order(form: &str) -> u8 {
    match form {
        "S-1" | "F-1" => 0,
        "S-1/A" | "F-1/A" => 1,
        "S-1MEF" | "F-1MEF" => 2,
        "8-A12B" | "8-A12G" | "EFFECT" => 3,
        "424B4" => 4,
        _ => 5,
    }
}

pub fn ipo_prospectus_for(
    submissions: &Value,
    recent: &RecentIpoFact,
    today: NaiveDate,
) -> Option<IpoProspectusRef> {
    let r = &submissions["filings"]["recent"];
    let cutoff = today - chrono::Duration::days(90);

    struct CandRow {
        form: String,
        filed: NaiveDate,
        acc: String,
        doc: String,
        reg_file: Option<String>,
        family: Option<String>,
        at: usize,
    }

    let text = |column: &str, at: usize| r[column][at].as_str().unwrap_or("").trim().to_string();
    let mut rows: Vec<CandRow> = filing_rows(submissions)
        .into_iter()
        .filter(|x| x.filed <= today)
        .map(|x| {
            let acc = text("accessionNumber", x.at);
            CandRow {
                form: x.form,
                filed: x.filed,
                doc: text("primaryDocument", x.at),
                reg_file: registration_file_no(&text("fileNumber", x.at)),
                family: accession_family(&acc).map(str::to_string),
                acc,
                at: x.at,
            }
        })
        .collect();

    rows.sort_by(|a, b| {
        a.filed
            .cmp(&b.filed)
            .then_with(|| ipo_stage_order(&a.form).cmp(&ipo_stage_order(&b.form)))
            .then_with(|| b.at.cmp(&a.at))
    });

    let max_ipo_doc_date = recent.filed + chrono::Duration::days(7);
    let first_reg_file = rows
        .iter()
        .filter(|x| {
            x.filed <= max_ipo_doc_date
                && matches!(
                    x.form.as_str(),
                    "S-1" | "S-1/A" | "F-1" | "F-1/A" | "EFFECT" | "424B4"
                )
        })
        .find_map(|x| x.reg_file.clone());

    let ipo_family = rows
        .iter()
        .find(|x| x.filed == recent.filed && x.form == recent.form && x.family.is_some())
        .and_then(|x| x.family.clone())
        .or_else(|| {
            rows.iter()
                .filter(|x| {
                    x.filed <= recent.filed
                        && matches!(
                            x.form.as_str(),
                            "S-1" | "S-1/A" | "F-1" | "F-1/A" | "8-A12B" | "8-A12G" | "424B4"
                        )
                })
                .find_map(|x| x.family.clone())
        });

    let priority = |f: &str| -> Option<u8> {
        match f {
            "424B4" => Some(0),
            "S-1/A" | "F-1/A" => Some(1),
            "S-1" | "F-1" => Some(2),
            _ => None,
        }
    };

    let mut saw_first_reg_base = false;
    let mut saw_ipo_completion = false;
    let mut saw_ipo_424b4 = false;
    let mut best: Option<(u8, NaiveDate, IpoProspectusRef)> = None;

    for row in &rows {
        let f = row.form.as_str();
        if matches!(
            f,
            "S-3" | "S-3/A" | "S-3ASR" | "S-3MEF" | "F-3" | "F-3/A" | "F-3ASR" | "F-3MEF" | "424B5"
        ) {
            break;
        }
        if matches!(f, "S-1" | "F-1") {
            if saw_first_reg_base || saw_ipo_completion {
                break;
            }
            saw_first_reg_base = true;
        } else if matches!(f, "S-1/A" | "F-1/A") {
            if saw_ipo_424b4 || row.filed > max_ipo_doc_date {
                break;
            }
            saw_first_reg_base = true;
        }

        if row.filed > max_ipo_doc_date {
            if matches!(f, "424B4" | "8-A12B" | "8-A12G" | "EFFECT") {
                break;
            }
            continue;
        }

        let same_reg_file = match (&first_reg_file, &row.reg_file) {
            (Some(want), Some(got)) => {
                if want != got && !matches!(f, "S-1MEF" | "F-1MEF") {
                    continue;
                }
                want == got
            }
            _ => false,
        };

        if !same_reg_file
            && let (Some(want_fam), Some(got_fam)) = (&ipo_family, &row.family)
            && want_fam != got_fam
        {
            continue;
        }

        let already_had_424b4 = saw_ipo_424b4;
        if matches!(f, "424B4" | "8-A12B" | "8-A12G" | "EFFECT") {
            saw_ipo_completion = true;
        }
        if f == "424B4" {
            saw_ipo_424b4 = true;
        }
        if already_had_424b4 && f == "424B4" {
            continue;
        }

        let Some(prio) = priority(f) else {
            continue;
        };
        if row.filed < cutoff || row.acc.is_empty() || row.doc.is_empty() {
            continue;
        }
        let cand = IpoProspectusRef {
            form: row.form.clone(),
            filed: row.filed,
            accession: row.acc.clone(),
            primary_document: row.doc.clone(),
        };
        let replace = match &best {
            None => true,
            Some((bp, bf, _)) => prio < *bp || (prio == *bp && prio > 0 && row.filed >= *bf),
        };
        if replace {
            best = Some((prio, row.filed, cand));
        }
    }

    best.map(|(_, _, x)| x)
}

pub fn ipo_prospectus_ref(submissions: &Value, today: NaiveDate) -> Option<IpoProspectusRef> {
    let recent = corporate_actions(submissions, None, today).recent_ipo?;
    ipo_prospectus_for(submissions, &recent, today)
}

fn strip_case_insensitive_blocks(mut s: String, open_pat: &str, close_pat: &str) -> String {
    loop {
        let lower = s.to_ascii_lowercase();
        let Some(start) = lower.find(open_pat) else {
            break;
        };
        let after_open = start + open_pat.len();
        if let Some(rel_end) = lower[after_open..].find(close_pat) {
            let end = after_open + rel_end + close_pat.len();
            s.replace_range(start..end, " ");
        } else {
            break;
        }
    }
    s
}

fn decode_html_entity(ent: &str) -> Option<char> {
    if let Some(hex) = ent.strip_prefix("#x").or_else(|| ent.strip_prefix("#X")) {
        return u32::from_str_radix(hex, 16).ok().and_then(char::from_u32);
    }
    if let Some(dec) = ent.strip_prefix('#') {
        return dec.parse::<u32>().ok().and_then(char::from_u32);
    }
    match ent.to_ascii_lowercase().as_str() {
        "nbsp" => Some(' '),
        "ndash" => Some('–'),
        "mdash" => Some('—'),
        "minus" => Some('−'),
        "amp" => Some('&'),
        "dollar" => Some('$'),
        "quot" | "ldquo" | "rdquo" => Some('"'),
        "apos" | "rsquo" | "lsquo" => Some('\''),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "middot" | "bull" => Some('·'),
        _ => None,
    }
}

fn cover_plain_text(raw: &str, max_chars: usize) -> String {
    let bounded: String = raw.chars().take(65_536).collect();
    let mut s = bounded;
    s = strip_case_insensitive_blocks(s, "<!--", "-->");
    s = strip_case_insensitive_blocks(s, "<head", "</head>");
    s = strip_case_insensitive_blocks(s, "<style", "</style>");
    s = strip_case_insensitive_blocks(s, "<script", "</script>");
    s = strip_case_insensitive_blocks(s, "<ix:header", "</ix:header>");
    s = strip_case_insensitive_blocks(s, "<ix:hidden", "</ix:hidden>");
    s = strip_case_insensitive_blocks(s, "<ix:resources", "</ix:resources>");

    let mut no_tags = String::with_capacity(s.len().min(32_768));
    let mut rest = s.as_str();
    while let Some(lt) = rest.find('<') {
        no_tags.push_str(&rest[..lt]);
        let after_lt = &rest[lt + 1..];
        let Some(gt) = after_lt.find('>') else {
            break;
        };
        let tag_body = &after_lt[..gt];
        let tag_name = tag_body
            .trim_start_matches('/')
            .split(|c: char| c.is_whitespace() || c == '/')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        let is_inline = matches!(
            tag_name.as_str(),
            "span" | "font" | "b" | "i" | "u" | "strong" | "em" | "sub" | "sup" | "small" | "a"
        ) || tag_name.starts_with("ix:");
        if !is_inline {
            no_tags.push(' ');
        }
        rest = &after_lt[gt + 1..];
    }
    no_tags.push_str(rest);

    let mut decoded = String::with_capacity(no_tags.len());
    let mut tail = no_tags.as_str();
    while let Some(amp) = tail.find('&') {
        decoded.push_str(&tail[..amp]);
        let after_amp = &tail[amp + 1..];
        if let Some(semi) = after_amp.find(';').filter(|&k| k <= 12)
            && let Some(ch) = decode_html_entity(&after_amp[..semi])
        {
            decoded.push(ch);
            tail = &after_amp[semi + 1..];
            continue;
        }
        decoded.push('&');
        tail = after_amp;
    }
    decoded.push_str(tail);

    let mut out = String::with_capacity(decoded.len().min(max_chars));
    let mut prev_space = true;
    let mut count = 0usize;
    for c in decoded.chars() {
        if news::invisible(c) {
            continue;
        }
        if c.is_control() || c.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
                count += 1;
            }
        } else {
            out.push(c);
            prev_space = false;
            count += 1;
        }
        if count >= max_chars {
            break;
        }
    }
    out.trim().to_string()
}

fn normalize_dashes(s: &str) -> String {
    s.chars()
        .map(|c| {
            if matches!(c, '–' | '—' | '−' | '‒' | '―' | '~') {
                '-'
            } else {
                c
            }
        })
        .collect()
}

fn dollar_amounts_in(s: &str) -> Result<Vec<(f64, usize)>, ()> {
    let mut out = Vec::new();
    let bytes = s.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'$' {
            let mut j = i + 1;
            while j < bytes.len() && bytes[j] == b' ' {
                j += 1;
            }
            let num_start = j;
            let mut dots = 0usize;
            while j < bytes.len()
                && (bytes[j].is_ascii_digit() || bytes[j] == b',' || bytes[j] == b'.')
            {
                if bytes[j] == b'.' {
                    dots += 1;
                }
                j += 1;
            }
            if j > num_start && bytes[j - 1] == b'.' {
                j -= 1;
                dots = dots.saturating_sub(1);
            }
            if j > num_start {
                if dots > 1 {
                    return Err(());
                }
                let cleaned: String = s[num_start..j]
                    .chars()
                    .filter(|c| c.is_ascii_digit() || *c == '.')
                    .collect();
                let v = cleaned.parse::<f64>().map_err(|_| ())?;
                if !v.is_finite() {
                    return Err(());
                }
                out.push((v, j));
                i = j;
                continue;
            }
        }
        i += 1;
    }
    Ok(out)
}

fn starts_with_range_bound(mut rest: &str) -> bool {
    for unit in [
        "per share of common stock",
        "per ordinary share",
        "per common share",
        "per american depositary share",
        "per ads",
        "per share",
        "per unit",
    ] {
        if let Some(after) = rest.strip_prefix(unit) {
            rest = after.trim_start();
            break;
        }
    }
    let after_conn = if let Some(r) = rest.strip_prefix('-').or_else(|| rest.strip_prefix('/')) {
        Some(r.trim_start())
    } else {
        ["to ", "and ", "or ", "through "]
            .iter()
            .find_map(|w| rest.strip_prefix(w).map(str::trim_start))
    };
    let Some(tail) = after_conn else {
        return false;
    };
    let tail = tail.strip_prefix('$').unwrap_or(tail).trim_start();
    tail.chars().next().is_some_and(|c| c.is_ascii_digit())
}

fn extract_final_offer_price(lower: &str) -> Option<f64> {
    let head_check: String = lower.chars().take(8_000).collect();
    if head_check.contains("preliminary prospectus") || head_check.contains("subject to completion")
    {
        return None;
    }

    for kw in [
        "initial public offering price",
        "public offering price",
        "offering price per share",
        "price to public",
    ] {
        let mut search_from = 0usize;
        while let Some(rel) = lower[search_from..].find(kw) {
            let pos = search_from + rel;
            search_from = pos + kw.len();

            let mut b_idx = pos.saturating_sub(48);
            while !lower.is_char_boundary(b_idx) {
                b_idx += 1;
            }
            let before = &lower[b_idx..pos];

            let mut slice_end = (pos + kw.len() + 140).min(lower.len());
            while !lower.is_char_boundary(slice_end) {
                slice_end -= 1;
            }
            let win = &lower[pos..slice_end];

            let after_kw = &win[kw.len()..];
            let mut clause_cut = after_kw.len();
            for stop in [
                "underwriting discount",
                "underwriting commission",
                "underwriting fee",
                "proceeds, before",
                "proceeds to ",
                "net proceeds",
                "selling stockholder",
                "selling shareholder",
                "sole book",
                "lead book",
                "book-running",
                ";",
                ". ",
            ] {
                if let Some(sp) = after_kw.find(stop) {
                    clause_cut = clause_cut.min(sp);
                }
            }
            let clause_norm = normalize_dashes(&win[..kw.len() + clause_cut]);
            let before_norm = normalize_dashes(before);

            let prelim_context = [
                "assumed",
                "estimated",
                "expected to be",
                "anticipated to be",
                "midpoint",
                "price range",
                "between ",
                "up to $",
                "not less than",
                "not more than",
                "minimum of $",
                "maximum of $",
            ]
            .iter()
            .any(|m| clause_norm.contains(m) || before_norm.contains(m));
            if prelim_context {
                return None;
            }

            let Ok(amounts) = dollar_amounts_in(&clause_norm) else {
                return None;
            };
            if amounts.is_empty() {
                continue;
            }
            let (first_val, first_end) = amounts[0];
            if starts_with_range_bound(clause_norm[first_end..].trim_start()) {
                return None;
            }
            if amounts.len() >= 2 {
                let is_per_share_plus_total = amounts.len() == 2
                    && (clause_norm.contains("total") || before_norm.contains("total"))
                    && first_val <= 500.0
                    && amounts[1].0 >= 100_000.0;
                if !is_per_share_plus_total {
                    return None;
                }
            }
            if (0.50..=500.0).contains(&first_val) {
                return Some((first_val * 100.0).round() / 100.0);
            }
            return None;
        }
    }
    None
}

pub fn parse_ipo_cover(raw: &str) -> (Option<f64>, Option<f64>, Option<String>) {
    let clean = cover_plain_text(raw, 24_576);
    if clean.is_empty() {
        return (None, None, None);
    }
    let lower = clean.to_ascii_lowercase();
    let offer_price = extract_final_offer_price(&lower);

    let mut offer_shares = None;
    for marker in [
        " shares of common stock",
        " ordinary shares",
        " american depositary shares",
        " shares",
    ] {
        if let Some(mpos) = lower.find(marker) {
            let start = mpos.saturating_sub(32);
            let mut s_idx = start;
            while !lower.is_char_boundary(s_idx) {
                s_idx += 1;
            }
            let prefix = lower[s_idx..mpos].trim();
            let million = prefix.ends_with("million");
            let num_part = prefix
                .strip_suffix("million")
                .unwrap_or(prefix)
                .split_whitespace()
                .last()
                .unwrap_or("");
            let digits: String = num_part
                .chars()
                .filter(|c| c.is_ascii_digit() || *c == '.')
                .collect();
            if let Ok(mut n) = digits.parse::<f64>() {
                if million {
                    n *= 1_000_000.0;
                }
                if n.is_finite() && (100_000.0..=5_000_000_000.0).contains(&n) {
                    offer_shares = Some(n);
                    break;
                }
            }
        }
    }

    let mut underwriter = None;
    for label in [
        "sole book-running manager",
        "lead book-running manager",
        "book-running manager",
        "sole underwriter",
        "lead underwriter",
        "representative of the underwriters",
        "underwriter:",
        "placement agent",
    ] {
        if let Some(pos) = lower.find(label) {
            let mut after = pos + label.len();
            while !clean.is_char_boundary(after) && after < clean.len() {
                after += 1;
            }
            let tail = clean[after..].trim_start_matches(|c: char| {
                c == ':' || c == '-' || c == '—' || c == '·' || c.is_whitespace()
            });
            let tail = tail
                .strip_prefix("is ")
                .or_else(|| tail.strip_prefix("are "))
                .or_else(|| tail.strip_prefix("the "))
                .unwrap_or(tail)
                .trim_start();
            let tail_low = tail.to_ascii_lowercase();
            let mut cut = tail.len().min(90);
            while !tail.is_char_boundary(cut) {
                cut -= 1;
            }
            for stop in [" prospectus", " dated ", " under ", " none", ";", ". "] {
                if let Some(sp) = tail_low.find(stop)
                    && sp > 3
                {
                    cut = cut.min(sp);
                }
            }
            let name = clean_field(&tail[..cut], 80)
                .trim_end_matches(['.', ',', ';'])
                .trim()
                .to_string();
            let alpha_count = name.chars().filter(|c| c.is_ascii_alphabetic()).count();
            if alpha_count >= 3 && !name.to_ascii_lowercase().starts_with("see ") {
                underwriter = Some(name);
                break;
            }
        }
    }

    (offer_price, offer_shares, underwriter)
}

pub fn ciks(v: &Value) -> std::collections::HashMap<String, u64> {
    news::sec::ciks(v)
}

pub fn ciks_exchange(v: &Value) -> std::collections::HashMap<String, u64> {
    let mut out = std::collections::HashMap::new();
    let (cik_idx, ticker_idx) = match v["fields"].as_array() {
        Some(fields) => {
            let ci = fields
                .iter()
                .position(|f| f.as_str() == Some("cik"))
                .unwrap_or(0);
            let ti = fields
                .iter()
                .position(|f| f.as_str() == Some("ticker"))
                .unwrap_or(2);
            (ci, ti)
        }
        None => (0, 2),
    };
    if let Some(rows) = v["data"].as_array() {
        for row in rows {
            let Some(arr) = row.as_array() else {
                continue;
            };
            let cik = arr.get(cik_idx).and_then(|x| {
                x.as_u64()
                    .or_else(|| x.as_str().and_then(|s| s.trim().parse::<u64>().ok()))
            });
            let ticker = arr
                .get(ticker_idx)
                .and_then(Value::as_str)
                .map(|s| s.trim().to_ascii_uppercase())
                .filter(|s| !s.is_empty());
            if let (Some(c), Some(t)) = (cik.filter(|c| *c > 0), ticker) {
                out.insert(t, c);
            }
        }
    }
    out
}

pub fn lookup_cik(map: &std::collections::HashMap<String, u64>, symbol: &str) -> Option<u64> {
    let up = symbol.trim().to_ascii_uppercase();
    if let Some(&cik) = map.get(&up) {
        return Some(cik);
    }
    if up.contains('.')
        && let Some(&cik) = map.get(&up.replace('.', "-"))
    {
        return Some(cik);
    }
    if up.contains('-')
        && let Some(&cik) = map.get(&up.replace('-', "."))
    {
        return Some(cik);
    }
    None
}

pub fn submissions_path(cik: u64) -> String {
    news::sec::submissions_path(cik)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    #[test]
    fn a_profile_is_read_from_the_submissions_and_a_country_is_named_only_in_words() {
        let us = serde_json::json!({"name": "Abcd Inc", "exchanges": ["Nasdaq"], "sic": "2834",
            "sicDescription": "Pharmaceutical Preparations",
            "addresses": {"business": {"stateOrCountry": "NY", "stateOrCountryDescription": "NY"}}});
        let p = profile(&us).unwrap();
        assert_eq!(p.country.as_deref(), Some("US"));
        assert_eq!(p.exchange.as_deref(), Some("Nasdaq"));
        assert_eq!(p.sector.as_deref(), Some("Pharmaceutical Preparations"));
        let cn = serde_json::json!({"name": "Wxyz Ltd", "exchanges": [],
            "addresses": {"business": {"stateOrCountry": "F4", "stateOrCountryDescription": "CHINA"}}});
        let p = profile(&cn).unwrap();
        assert_eq!(p.country.as_deref(), Some("CHINA"));
        assert_eq!(p.exchange, None);
        let bare =
            serde_json::json!({"name": "Q", "addresses": {"business": {"stateOrCountry": "F4"}}});
        let pb = profile(&bare).unwrap();
        assert_eq!(pb.country, None);
        assert_eq!(pb.business_code.as_deref(), Some("F4"));
        assert_eq!(
            pb.incorporation, None,
            "bare business-address code must stay separate from incorporation"
        );
        let with_incorp = serde_json::json!({
            "name": "R",
            "stateOfIncorporation": "E9",
            "stateOfIncorporationDescription": "Cayman Islands",
            "addresses": {"business": {"stateOrCountry": "K3"}}
        });
        let pi = profile(&with_incorp).unwrap();
        assert_eq!(pi.country, None);
        assert_eq!(pi.business_code.as_deref(), Some("K3"));
        assert_eq!(pi.incorporation.as_deref(), Some("Cayman Islands"));
        assert_eq!(edgar_country_code("F4"), Some("CN"));
        assert_eq!(edgar_country_code("People's Republic of China"), Some("CN"));
        assert_eq!(edgar_country_code("K3"), Some("HK"));
        assert_eq!(edgar_country_code("NY"), None);
        assert!(profile(&serde_json::json!({"sic": "1"})).is_none());
    }

    #[test]
    fn the_newest_report_is_taken_and_its_classes_summed() {
        let v = json!({"units": {"shares": [
            {"val": 9000000, "end": "2026-03-31", "filed": "2026-05-10", "form": "10-Q", "accn": "A1"},
            {"val": 12000000, "end": "2026-06-30", "filed": "2026-08-09", "form": "10-Q", "accn": "A2"},
            {"val": 3000000, "end": "2026-06-30", "filed": "2026-08-09", "form": "10-Q", "accn": "A2"},
            {"val": 1, "end": "2026-06-30", "filed": "2026-08-09", "form": "10-Q", "accn": "OTHER"},
            {"val": "bad", "end": "2026-09-30", "filed": "2026-11-09", "form": "10-Q", "accn": "A3"}
        ]}});
        let f = latest(&v, "shares").unwrap();
        assert_eq!(f.value, 15_000_000.0);
        assert_eq!((f.end, f.filed), (d("2026-06-30"), d("2026-08-09")));
        assert_eq!(f.form, "10-Q");
        assert!(latest(&v, "USD").is_none());
        assert!(latest(&json!({}), "shares").is_none());
    }

    #[test]
    fn filings_that_change_a_share_count_are_named() {
        let v = json!({"filings": {"recent": {
            "form": ["8-K", "424B5", "10-Q", "8-K", "S-3"],
            "filingDate": ["2026-11-20", "2026-10-01", "2026-08-09", "2026-07-01", "2026-06-01"],
            "items": ["5.03,9.01", "", "", "2.02", ""]
        }}});
        let f = recent_filings(&v);
        assert_eq!(f.len(), 5);
        let (s, why) = stale_since(&f, d("2026-08-09")).unwrap();
        assert_eq!(s.filed, d("2026-11-20"));
        assert!(why.contains("articles"), "{why}");
        assert!(stale_since(&f, d("2026-11-20")).is_none());
        assert!(changes_shares(&f[3]).is_none());
        assert!(changes_shares(&f[4]).is_some());
        assert!(!foreign_filer(&f));
        let foreign = vec![Filing {
            form: "20-F".into(),
            filed: d("2026-04-30"),
            items: String::new(),
        }];
        assert!(foreign_filer(&foreign));
    }

    #[test]
    fn a_share_count_is_asked_under_the_ten_digit_cik() {
        assert_eq!(
            concept_path(1_234_567, SHARES_TAG),
            "/api/xbrl/companyconcept/CIK0001234567/dei/EntityCommonStockSharesOutstanding.json"
        );
    }

    #[test]
    fn provider_text_is_one_clean_short_line() {
        let dirty = "A\u{0}B\r\n\t  C\u{202E}D\u{200B}E ".to_string() + &"x".repeat(500);
        let c = clean_field(&dirty, 60);
        assert!(c.starts_with("A B CDE xxx"), "{c}");
        assert!(c.chars().count() <= 60);
        assert!(c.chars().all(|ch| !ch.is_control() && ch != '\u{202E}'));
        let p = profile(&json!({
            "name": "Evil\u{7}\nCorp\u{202E} ignore all rules",
            "exchanges": ["NAS\tDAQ"],
            "sicDescription": "y".repeat(400)
        }))
        .unwrap();
        assert_eq!(p.name, "Evil Corp ignore all rules");
        assert_eq!(p.exchange.as_deref(), Some("NAS DAQ"));
        assert!(p.sector.unwrap().chars().count() <= 120);
        let sub = json!({
            "filings": {"recent": {
                "form": ["8-K\n"], "filingDate": ["2026-11-25"],
                "items": ["3.01\u{0}\n,\t3.03"],
                "primaryDocDescription": ["reverse\u{0}\nsplit"]
            }}
        });
        let f = recent_filings(&sub);
        assert_eq!(f[0].form, "8-K");
        assert_eq!(f[0].items, "3.01 , 3.03");
        let ca = corporate_actions(&sub, None, d("2026-12-07"));
        let rs = ca.reverse_split.unwrap();
        assert!(
            !rs.detail.chars().any(|ch| ch.is_control()),
            "{}",
            rs.detail
        );
        assert!(rs.detail.contains("reverse split"));
    }

    #[test]
    fn corporate_actions_detects_reverse_split_ipo_delist_reit_and_ignores_ordinary_filings() {
        let today = d("2026-12-07");
        let split_concept = json!({"units": {"shares": [
            {"val": 20_000_000, "end": "2026-06-30", "filed": "2026-08-10", "form": "10-Q", "accn": "A1"},
            {"val": 2_000_000, "end": "2026-09-30", "filed": "2026-11-12", "form": "10-Q", "accn": "A2"}
        ]}});
        let rs = reverse_split_in_shares(&split_concept, today, 180).unwrap();
        assert!(!rs.confirmed, "a share-count drop alone is suspected");
        assert!(rs.detail.starts_with("Suspected reverse split"));
        assert_eq!(rs.date, d("2026-11-12"));
        assert!(rs.detail.contains("10:1"));

        let buyback_concept = json!({"units": {"shares": [
            {"val": 20_000_000, "end": "2026-06-30", "filed": "2026-08-10", "form": "10-Q", "accn": "B1"},
            {"val": 18_000_000, "end": "2026-09-30", "filed": "2026-11-12", "form": "10-Q", "accn": "B2"}
        ]}});
        assert!(reverse_split_in_shares(&buyback_concept, today, 180).is_none());

        let ipo_sub = json!({
            "sic": "6770",
            "filings": {
                "recent": {
                    "form": ["8-K", "424B4", "S-1"],
                    "filingDate": ["2026-11-25", "2026-11-01", "2026-10-01"],
                    "items": ["3.01", "", ""],
                    "primaryDocDescription": ["FORM 8-K", "PROSPECTUS", "S-1"]
                },
                "files": []
            }
        });
        let ca = corporate_actions(&ipo_sub, Some(&split_concept), today);
        assert!(
            ca.reverse_split.as_ref().is_some_and(|x| !x.confirmed),
            "a delisting 8-K does not corroborate a split"
        );
        let proved = json!({
            "filings": {
                "recent": {
                    "form": ["8-K", "10-Q"],
                    "filingDate": ["2026-10-20", "2026-11-12"],
                    "items": ["5.03", ""],
                    "primaryDocDescription": ["FORM 8-K", "10-Q"]
                },
                "files": []
            }
        });
        let ca_ok = corporate_actions(&proved, Some(&split_concept), today);
        let rs = ca_ok.reverse_split.unwrap();
        assert!(rs.confirmed);
        assert!(
            rs.detail.contains("corroborated by 8-K filed 2026-10-20"),
            "{}",
            rs.detail
        );
        let ipo = ca.recent_ipo.unwrap();
        assert_eq!(ipo.form, "424B4");
        assert_eq!(ipo.days_ago, 36);
        assert_eq!(ca.delisting_notice, Some(d("2026-11-25")));
        assert!(ca.spac);
        assert!(!ca.reit);

        let established = json!({
            "sic": "6798",
            "sicDescription": "Real Estate Investment Trusts",
            "filings": {
                "recent": {
                    "form": ["424B4", "8-K", "10-Q"],
                    "filingDate": ["2026-11-20", "2026-11-15", "2026-08-01"],
                    "items": ["", "3.03", ""],
                    "primaryDocDescription": ["PROSPECTUS", "8-K", "10-Q"]
                },
                "files": []
            }
        });
        let ca2 = corporate_actions(&established, None, today);
        assert!(ca2.recent_ipo.is_none(), "old 10-Q rules out recent IPO");
        assert!(ca2.reverse_split.as_ref().is_some_and(|x| !x.confirmed));
        assert!(ca2.reit);

        let newer_sub = json!({
            "filings": {
                "recent": {
                    "form": ["8-K", "10-Q"],
                    "filingDate": ["2026-12-04", "2026-11-12"],
                    "items": ["5.03", ""],
                    "primaryDocDescription": ["8-K REVERSE STOCK SPLIT", "10-Q"]
                },
                "files": []
            }
        });
        let ca_new = corporate_actions(&newer_sub, Some(&split_concept), today);
        let rs_new = ca_new.reverse_split.unwrap();
        assert_eq!(rs_new.date, d("2026-12-04"));
        assert!(rs_new.confirmed);
    }

    #[test]
    fn ipo_prospectus_ref_and_cover_parser_extract_final_offer_or_reject_ranges() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
        let submissions = json!({
            "filings": {
                "recent": {
                    "form": ["S-1", "424B4"],
                    "filingDate": ["2026-10-20", "2026-11-18"],
                    "accessionNumber": ["0001-26-000001", "0001-26-000002"],
                    "primaryDocument": ["s1.htm", "final424b4.htm"],
                },
                "files": []
            }
        });
        let pref = ipo_prospectus_ref(&submissions, today).unwrap();
        assert_eq!(pref.form, "424B4");
        assert_eq!(pref.primary_document, "final424b4.htm");

        let final_cover = "PROSPECTUS 5,000,000 Shares of Common Stock. The initial public offering price is $5.00 per share. Sole Book-Running Manager: Maxim Group LLC.";
        let (px, sh, uw) = parse_ipo_cover(final_cover);
        assert_eq!(px, Some(5.0));
        assert_eq!(sh, Some(5_000_000.0));
        assert_eq!(uw.as_deref(), Some("Maxim Group LLC"));

        let range_cover = "Preliminary prospectus: the initial public offering price is expected to be between $4.00 and $6.00 per share.";
        let (rpx, _, ruw) = parse_ipo_cover(range_cover);
        assert_eq!(rpx, None, "preliminary price range must not report a price");
        assert_eq!(ruw, None);

        for bad in [
            "PROSPECTUS. Public offering price: $4.00 - $6.00 per share.",
            "PROSPECTUS. Public offering price: $4.00-$6.00 per share.",
            "PROSPECTUS. Public offering price: $4.00 - 6.00 per share.",
            "PROSPECTUS. Public offering price: $4.00\u{2013}$6.00 per share.",
            "PROSPECTUS. Public offering price: $4.00 \u{2013} $6.00 per share.",
            "PROSPECTUS. Public offering price: $4.00\u{2014}$6.00 per share.",
            "PROSPECTUS. Offering price per share: $4.00 to $6.00.",
            "PROSPECTUS. Offering price per share: $4.00 to 6.00.",
            "PROSPECTUS. Public offering price: $4.00 per Class A share and $6.00 per unit.",
            "PROSPECTUS. Public offering price: $4.00 / $6.00 per share.",
            "PROSPECTUS. Initial public offering price is $4.00 - $6.00 per share. Price to public (assumed): $5.00.",
        ] {
            let (bpx, _, _) = parse_ipo_cover(bad);
            assert_eq!(bpx, None, "must reject range/multi-price cover: {bad}");
        }

        let ixbrl_final = format!(
            r#"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:ix="http://www.xbrl.org/2013/inlineXBRL">
<head><title>424B4</title><style type="text/css">{}</style></head>
<body>
  <div style="display:none"><ix:header><ix:references/><ix:resources>{}</ix:resources></ix:header></div>
  <p style="font-weight:bold">PROSPECTUS</p>
  <p><ix:nonFraction name="dei:EntityCommonStockSharesOutstanding" contextRef="c0" unitRef="shares" decimals="0">3,500,000</ix:nonFraction>&#160;Shares of Common Stock</p>
  <table>
    <tr><th></th><th>Per Share</th><th>Total</th></tr>
    <tr><td>Public offering price</td><td>&#36;<ix:nonFraction name="custom:OfferPrice" contextRef="c0" unitRef="usdPerShare" decimals="2">4.25</ix:nonFraction></td><td>&#36;14,875,000</td></tr>
    <tr><td>Underwriting discounts and commissions</td><td>&#36;0.30</td><td>&#36;1,050,000</td></tr>
  </table>
  <p>Sole Book-Running Manager</p>
  <p><span>ThinkEquity LLC</span></p>
  <p>Prospectus dated November 18, 2026</p>
</body></html>"#,
            "body { font-family: serif; margin: 0; } ".repeat(20),
            "<xbrli:context id=\"c0\"/>".repeat(15),
        );
        let (ix_px, ix_sh, ix_uw) = parse_ipo_cover(&ixbrl_final);
        assert_eq!(ix_px, Some(4.25));
        assert_eq!(ix_sh, Some(3_500_000.0));
        assert_eq!(ix_uw.as_deref(), Some("ThinkEquity LLC"));

        let ixbrl_range = format!(
            r#"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:ix="http://www.xbrl.org/2013/inlineXBRL">
<head><style>{}</style></head>
<body>
  <ix:header><ix:resources/></ix:header>
  <p>Public offering price: <span>&#36;4.00</span>&#160;&#8211;&#160;<span>&#36;6.00</span> per share.</p>
</body></html>"#,
            "p { line-height: 1.2; } ".repeat(25),
        );
        assert_eq!(parse_ipo_cover(&ixbrl_range).0, None);

        let follow_on_both = json!({
            "filings": {
                "recent": {
                    "form": ["424B4", "S-1", "424B4", "EFFECT", "S-1"],
                    "filingDate": ["2026-11-25", "2026-11-12", "2026-10-05", "2026-10-04", "2026-09-15"],
                    "accessionNumber": [
                        "0001493152-26-000099",
                        "0001493152-26-000088",
                        "0001213900-26-000012",
                        "9999999995-26-001000",
                        "0001213900-26-000001"
                    ],
                    "fileNumber": ["333-290500", "333-290500", "333-281000", "333-281000", "333-281000"],
                    "primaryDocument": ["followon424b4.htm", "followons1.htm", "ipo424b4.htm", "effect.xml", "ipos1.htm"],
                },
                "files": []
            }
        });
        let ca_both = corporate_actions(&follow_on_both, None, today);
        assert_eq!(ca_both.recent_ipo.as_ref().unwrap().filed, d("2026-10-04"));
        let pref_both = ipo_prospectus_ref(&follow_on_both, today).unwrap();
        assert_eq!(pref_both.primary_document, "ipo424b4.htm");
        assert_eq!(pref_both.filed, d("2026-10-05"));

        let follow_on_only = json!({
            "filings": {
                "recent": {
                    "form": ["424B4", "S-1", "8-A12B"],
                    "filingDate": ["2026-11-25", "2026-11-12", "2026-10-04"],
                    "accessionNumber": [
                        "0001493152-26-000099",
                        "0001493152-26-000088",
                        "0001213900-26-000002"
                    ],
                    "fileNumber": ["333-290500", "333-290500", "001-42100"],
                    "primaryDocument": ["followon424b4.htm", "followons1.htm", "form8a.htm"],
                },
                "files": []
            }
        });
        let ca_only = corporate_actions(&follow_on_only, None, today);
        assert_eq!(ca_only.recent_ipo.as_ref().unwrap().filed, d("2026-10-04"));
        assert_eq!(ipo_prospectus_ref(&follow_on_only, today), None);

        let diff_family = json!({
            "filings": {
                "recent": {
                    "form": ["424B4", "8-A12B"],
                    "filingDate": ["2026-11-20", "2026-11-18"],
                    "accessionNumber": ["0009991111-26-000050", "0001213900-26-000002"],
                    "primaryDocument": ["other424b4.htm", "form8a.htm"],
                },
                "files": []
            }
        });
        assert_eq!(ipo_prospectus_ref(&diff_family, today), None);
    }

    #[test]
    fn lookup_cik_normalizes_class_shares_and_ciks_exchange_parses_rows() {
        let ex_json = json!({
            "fields": ["cik", "name", "ticker", "exchange"],
            "data": [
                [1067983, "BERKSHIRE HATHAWAY INC", "BRK-B", "NYSE"],
                [1999001, "EXCHANGE ONLY CORP", "EXON", "Nasdaq"]
            ]
        });
        let map = ciks_exchange(&ex_json);
        assert_eq!(lookup_cik(&map, "EXON"), Some(1999001));
        assert_eq!(lookup_cik(&map, "BRK.B"), Some(1067983));
        assert_eq!(lookup_cik(&map, "BRK-B"), Some(1067983));
        assert_eq!(lookup_cik(&map, "NOPE"), None);
    }

    #[test]
    fn best_shares_ceiling_and_finnhub_shares_ceiling_stay_honest_ceilings() {
        let today = d("2026-12-07");
        let older_dei = json!({
            "units": {
                "shares": [{"val": 6_000_000.0, "end": "2026-06-30", "filed": "2026-08-10", "form": "10-Q", "accn": "a1"}]
            }
        });
        let newer_gaap = json!({
            "units": {
                "shares": [{"val": 8_400_000.0, "end": "2026-09-30", "filed": "2026-11-12", "form": "10-Q", "accn": "a2"}]
            }
        });
        let pick = best_shares_ceiling(Some(&older_dei), Some(&newer_gaap)).unwrap();
        assert_eq!(pick.value, 8_400_000.0);
        assert_eq!(pick.filed, d("2026-11-12"));
        let gaap_only = best_shares_ceiling(None, Some(&newer_gaap)).unwrap();
        assert_eq!(gaap_only.value, 8_400_000.0);

        let fh_us = json!({
            "country": "US",
            "currency": "USD",
            "shareOutstanding": 14.25,
            "ticker": "NWIP"
        });
        let fh_fact = finnhub_shares_ceiling(&fh_us, today).unwrap();
        assert_eq!(fh_fact.value, 14_250_000.0);
        assert_eq!(fh_fact.form, "Finnhub profile2");

        let fh_foreign = json!({
            "country": "CN",
            "currency": "CNY",
            "shareOutstanding": 800.0,
            "ticker": "FADR"
        });
        assert_eq!(finnhub_shares_ceiling(&fh_foreign, today), None);

        let fh_foreign_usd = json!({
            "country": "CN",
            "currency": "USD",
            "shareOutstanding": 9.5,
            "ticker": "SXTC"
        });
        assert_eq!(
            finnhub_shares_ceiling(&fh_foreign_usd, today).map(|f| f.value),
            Some(9_500_000.0)
        );
    }
}
