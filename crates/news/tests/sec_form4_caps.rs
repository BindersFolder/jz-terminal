use std::time::{Duration, Instant};

use news::edgar::parse_form4;

#[test]
fn a_form_4s_people_footnotes_and_marks_are_capped_and_counted() {
    let one = include_str!("fixtures/sec_form4.xml");
    let owner = "<reportingOwner><reportingOwnerId><rptOwnerName>X</rptOwnerName></reportingOwnerId></reportingOwner>";
    let marks = (0..40_000)
        .map(|i| format!("<footnoteId id=\"F{i}\"/>"))
        .collect::<String>();
    let notes = (2..=150)
        .map(|i| format!("<footnote id=\"F{i}\">n</footnote>"))
        .collect::<String>();
    let xml = one
        .replacen(
            " </reportingOwner>",
            &format!(" </reportingOwner>{}", owner.repeat(29)),
            1,
        )
        .replacen(
            "<nonDerivativeTransaction>",
            &format!("<nonDerivativeTransaction>{marks}"),
            1,
        )
        .replacen("</footnotes>", &format!("{notes}</footnotes>"), 1);
    let t0 = Instant::now();
    let f = parse_form4(&xml).unwrap();
    let took = t0.elapsed();
    assert!(took < Duration::from_secs(2), "{took:?}");
    assert_eq!((f.owners.len(), f.filed_owners), (20, 30));
    assert_eq!((f.footnotes.len(), f.filed_footnotes), (100, 150));
    assert_eq!(f.rows[0].notes.len(), 10);
    assert!(f.rows[0].notes_filed >= 40_000);
    let line = news::edgar::form4_headline("NVDA", &f);
    assert!(line.contains("Jane Doe (CFO) and 29 others"), "{line}");
    let t = news::edgar::form4_table(&f);
    assert_eq!(t["owners"].as_array().unwrap().len(), 20);
    assert_eq!(t["owners_cut"], "30 people filed it, the first 20 shown");
    assert_eq!(t["footnotes"].as_array().unwrap().len(), 100);
    assert_eq!(
        t["footnotes_cut"],
        "150 footnotes, the first 100 shown: the rest are in the filing at sec.gov."
    );
    let n = t["rows"][0]["notes"].as_array().unwrap();
    assert_eq!(n.len(), 11);
    assert_eq!(n[10], format!("{} more", f.rows[0].notes_filed - 10));
}
