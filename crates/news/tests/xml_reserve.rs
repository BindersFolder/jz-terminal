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

fn feed(code: &str) -> &'static news::Feed {
    news::FEEDS.iter().find(|f| f.code == code).unwrap()
}

#[test]
fn a_document_stuffed_with_signs_is_refused_before_the_parser_reserves_room() {
    let mb = 1_000_000;
    let stuffed = [
        (
            "= in text",
            format!("<ownershipDocument>{}</ownershipDocument>", "=".repeat(mb)),
        ),
        (
            "< in a comment",
            format!(
                "<ownershipDocument><!--{}--></ownershipDocument>",
                "<".repeat(mb)
            ),
        ),
        (
            "< in CDATA",
            format!(
                "<ownershipDocument><a><![CDATA[{}]]></a></ownershipDocument>",
                "<".repeat(200_000)
            ),
        ),
        (
            "= in a value",
            format!(
                "<ownershipDocument><a b=\"{}\"/></ownershipDocument>",
                "=".repeat(mb)
            ),
        ),
    ];
    for (name, xml) in &stuffed {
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
                e.contains("more than 120000 of the signs < and = in all"),
                "{name} as {what}: {e}"
            );
            assert!(bytes < 64 * 1024, "{name} as {what}: {bytes} bytes");
            assert!(took < Duration::from_secs(2), "{name} as {what}: {took:?}");
        }
    }
    for (code, most) in [
        ("FRB", 120_000),
        ("ECB", 120_000),
        ("NASDAQ-HALTS", 600_000),
    ] {
        let xml = format!(
            "<rss><channel><item><title>{}</title></item></channel></rss>",
            "=".repeat(most + 1)
        );
        let (r, bytes, took) = measured(|| news::parse_feed(feed(code), &xml, &[]));
        let e = r.unwrap_err().to_string();
        assert!(
            e.contains(&format!("more than {most} of the signs")),
            "{code}: {e}"
        );
        assert!(bytes < 64 * 1024, "{code}: {bytes} bytes");
        assert!(took < Duration::from_secs(2), "{code}: {took:?}");
    }
    let fx = |f: &str| {
        std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures")
                .join(f),
        )
        .unwrap()
    };
    assert!(parse_form4(&fx("sec_form4.xml")).is_ok());
    assert!(parse_schedule13(&fx("sec_13d.xml")).is_ok());
    assert!(parse_latest(&fx("sec_latest.xml")).is_ok());
    for (code, f) in [
        ("FRB", "fed_press_all.xml"),
        ("ECB", "ecb_press.xml"),
        ("NASDAQ-HALTS", "nasdaq_halts.xml"),
    ] {
        assert!(news::parse_feed(feed(code), &fx(f), &[]).is_ok(), "{code}");
    }
}
