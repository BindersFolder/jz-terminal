use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::time::{Duration, Instant};

use news::edgar::{parse_form4, parse_latest, parse_schedule13};

struct Counted;

static NOW: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counted {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(l) };
        if !p.is_null() {
            let n = NOW.fetch_add(l.size(), SeqCst) + l.size();
            PEAK.fetch_max(n, SeqCst);
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) };
        NOW.fetch_sub(l.size(), SeqCst);
    }
}

#[global_allocator]
static A: Counted = Counted;

fn measured<T>(f: impl FnOnce() -> T) -> (T, usize, Duration) {
    let base = NOW.load(SeqCst);
    PEAK.store(base, SeqCst);
    let t = Instant::now();
    let out = f();
    (out, PEAK.load(SeqCst) - base, t.elapsed())
}

fn refused(name: &str, xml: &str, why: &str) {
    for (parse, what) in [
        (
            (|x: &str| parse_form4(x).map(|_| ())) as fn(&str) -> Result<(), String>,
            "Form 4",
        ),
        (|x: &str| parse_schedule13(x).map(|_| ()), "13D/G"),
        (|x: &str| parse_latest(x).map(|_| ()), "feed"),
    ] {
        let (r, bytes, took) = measured(|| parse(xml));
        let e = r.expect_err(name);
        assert!(
            e.contains("the XML was refused") && e.contains(why),
            "{name} as {what}: {e}"
        );
        assert!(bytes < 64 * 1024, "{name} as {what}: {bytes} bytes");
        assert!(took < Duration::from_secs(2), "{name} as {what}: {took:?}");
    }
}

#[test]
fn hostile_xml_is_refused_fast_and_small_and_a_long_form_4_still_reads() {
    let n = 100_000;
    let deep = format!(
        "<ownershipDocument>{}{}</ownershipDocument>",
        "<a>".repeat(n),
        "</a>".repeat(n)
    );
    refused("deep nesting", &deep, "nested more than 32 deep");

    let spaces = format!(
        "<ownershipDocument>{}{}</ownershipDocument>",
        (0..20_000)
            .map(|i| format!("<a xmlns:p{i}=\"u\">"))
            .collect::<String>(),
        "</a>".repeat(20_000)
    );
    refused(
        "nested namespace declarations",
        &spaces,
        "more than 8 namespace declarations",
    );
    let flat = format!(
        "<ownershipDocument>{}</ownershipDocument>",
        (0..20_000)
            .map(|i| format!("<a xmlns:p{i}=\"u\"/>"))
            .collect::<String>()
    );
    refused(
        "namespace declarations side by side",
        &flat,
        "more than 8 namespace declarations",
    );

    let forms = [
        "xmlns:p{i} =\"u\"",
        "xmlns:p{i}= 'u'",
        "xmlns:p{i}\t=\t\"u\"",
        "xmlns:p{i}\n=\r\n'u'",
        "xmlns  =  \"u\"",
    ];
    let spaced = |i: usize| forms[i % forms.len()].replace("{i}", &i.to_string());
    let mut flat = String::from("<ownershipDocument>");
    let mut i = 0;
    while flat.len() < 1 << 20 {
        flat += &format!("<a {}/>", spaced(i));
        i += 1;
    }
    flat += "</ownershipDocument>";
    refused(
        "a megabyte of spaced namespace declarations",
        &flat,
        "more than 8 namespace declarations",
    );
    let nested = format!(
        "<ownershipDocument>{}{}</ownershipDocument>",
        (0..20)
            .map(|i| format!("<a {}>", spaced(i)))
            .collect::<String>(),
        "</a>".repeat(20)
    );
    refused(
        "spaced namespace declarations nested",
        &nested,
        "more than 8 namespace declarations",
    );

    let many_cdata = format!(
        "<ownershipDocument><remarks>{}</remarks></ownershipDocument>",
        "<![CDATA[x]]>".repeat(80_000)
    );
    refused(
        "many small CDATA sections",
        &many_cdata,
        "more than 100 CDATA sections",
    );
    let big_cdata = format!(
        "<ownershipDocument><remarks><![CDATA[{}]]></remarks></ownershipDocument>",
        "x".repeat(300 * 1024)
    );
    refused(
        "one large CDATA section",
        &big_cdata,
        "more than 256 KB in CDATA sections",
    );

    let attrs = format!(
        "<ownershipDocument {}/>",
        (0..100_000)
            .map(|i| format!("a{i}=\"1\" "))
            .collect::<String>()
    );
    refused(
        "thousands of attributes",
        &attrs,
        "more than 16 attributes on one element",
    );

    let tiny = format!("<feed>{}</feed>", "<a/>".repeat(1_000_000));
    refused("a million tiny nodes", &tiny, "more than 50000 elements");

    let laughs = "<?xml version=\"1.0\"?><!DOCTYPE x [<!ENTITY a \"aaaa\"><!ENTITY b \"&a;&a;&a;&a;\">]><ownershipDocument>&b;</ownershipDocument>";
    refused("a DOCTYPE", laughs, "a DOCTYPE");

    let one = include_str!("fixtures/sec_form4.xml");
    let (a, b) = (
        one.find("<nonDerivativeTransaction>").unwrap(),
        one.find("</nonDerivativeTransaction>").unwrap() + "</nonDerivativeTransaction>".len(),
    );
    let long = format!("{}{}{}", &one[..a], one[a..b].repeat(200), &one[b..]);
    let (r, bytes, took) = measured(|| parse_form4(&long));
    let f = r.unwrap();
    assert_eq!(f.filed_trades, 200);
    assert_eq!(f.rows.len(), news::edgar::FORM4_ROWS_MAX);
    let line = news::edgar::form4_headline("NVDA", &f);
    assert!(
        line.contains(&format!(
            "made {} transactions, the first 100 shown: SOLD",
            f.filed_trades
        )),
        "{line}"
    );
    let table = news::edgar::form4_table(&f);
    assert_eq!(table["rows"].as_array().unwrap().len(), 100);
    assert_eq!(
        table["cut_words"],
        format!(
            "{} transactions, the first 100 shown: the rest are in the filing at sec.gov.",
            f.filed_trades
        )
    );
    assert!(bytes < 32 * 1024 * 1024, "{bytes} bytes");
    assert!(took < Duration::from_secs(2), "{took:?}");

    let noisy = one.replace(
        "The price reported is",
        &format!(
            "{} xmlns=\"x\" 'a'=\"b\" The price reported is",
            "a=b ".repeat(40)
        ),
    );
    assert_ne!(noisy, one);
    assert!(parse_form4(&noisy).is_ok());
}
