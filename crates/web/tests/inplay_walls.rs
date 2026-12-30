//! AskJ's list: nothing but a signed-in tap changes it, AskJ is asked about it from three places
//! only, and its files name no way to an order.

use std::path::Path;
use std::sync::OnceLock;

#[path = "common/walls.rs"]
#[allow(dead_code)]
mod walls;

fn walk(d: &Path, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(d).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            if p.file_name().is_some_and(|n| n != "target") {
                walk(&p, out);
            }
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// Every Rust file of the crates, by its path from the top.
fn sources() -> &'static [(String, String)] {
    static S: OnceLock<Vec<(String, String)>> = OnceLock::new();
    S.get_or_init(|| {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let root = root.canonicalize().unwrap();
        let mut files = vec![];
        walk(&root.join("crates"), &mut files);
        let rel = |f: &Path| f.strip_prefix(&root).unwrap().to_string_lossy().to_string();
        let text = |f: &Path| std::fs::read_to_string(f).unwrap();
        files.sort();
        files.iter().map(|f| (rel(f), text(f))).collect()
    })
}

const LIST: &str = "crates/web/src/inplay.rs";
const PARTS: &str = "crates/web/src/inplay/";
const WORDS: &str = "crates/web/src/inplay/words.rs";
const STUDIO: &str = "crates/web/src/askj_studio.rs";
const ROUTER: &str = "crates/web/src/lib.rs";
const LOOP: &str = "crates/web/src/bots.rs";
const FEED: &str = "crates/web/src/newsfeed.rs";

/// The code of a file, without its unit tests.
fn code(rel: &str) -> &'static str {
    let found = sources().iter().find(|(r, _)| r == rel);
    let text = &found.unwrap_or_else(|| panic!("{rel} was not found")).1;
    text.split("#[cfg(test)]").next().unwrap()
}

fn ours() -> Vec<&'static str> {
    let all: Vec<_> = (sources().iter())
        .map(|(r, _)| r.as_str())
        .filter(|r| *r == LIST || r.starts_with(PARTS))
        .collect();
    assert_eq!(all.len(), 4, "{all:?}");
    all
}

fn count(text: &str, name: &str) -> usize {
    let t = walls::tokens(text);
    t.iter().filter(|w| *w == name).count()
}

/// One function's text, from its name to the end of its body.
fn body_of<'a>(text: &'a str, start: &str) -> &'a str {
    let rest = text
        .split(start)
        .nth(1)
        .unwrap_or_else(|| panic!("{start}"));
    let mut open = 0;
    for (i, c) in rest.char_indices() {
        match c {
            '{' => open += 1,
            '}' if open == 1 => return &rest[..=i],
            '}' => open -= 1,
            _ => {}
        }
    }
    panic!("{start} has no end");
}

/// Ways to change the list in memory, before it is kept.
const CHANGES: [&str; 6] = [
    ".list.push(",
    ".list.retain(",
    ".list.remove(",
    ".list.clear(",
    ".list.insert(",
    ".list[",
];

fn changes(text: &str) -> usize {
    CHANGES.iter().map(|c| text.matches(c).count()).sum()
}

#[test]
fn nothing_but_the_signed_in_tap_changes_the_list() {
    let list = code(LIST);
    let tap = body_of(list, "pub async fn inplay_set<");
    let tidy = body_of(list, "fn tidy(");
    assert_eq!((changes(tap), changes(tidy)), (3, 1));
    let all: usize = ours().into_iter().map(|f| changes(code(f))).sum();
    assert_eq!(all, 4, "the list is changed in one more place");
    let first = tap
        .split_once("app.require(&headers)?;")
        .expect("the login");
    assert_eq!(changes(first.0), 0);
    // The row it is kept in is written in one place, and the tap has one caller: the router.
    let kept: usize = ours().into_iter().map(|f| count(code(f), "set_mark")).sum();
    assert_eq!((kept, count(list, "KEPT")), (1, 4));
    assert_eq!(count(code(ROUTER), "inplay_set"), 1);
    // AskJ's tools, the replies from Telegram, the bots and everything else name nothing of it:
    // the loop has two words of it, for prices.
    for (rel, text) in sources() {
        let fine = ours().contains(&rel.as_str()) || rel == ROUTER || rel.contains("/tests/");
        if fine || rel.ends_with("/examples/sandbox.rs") {
            continue;
        }
        let mut text = text.to_string();
        if rel == LOOP {
            for word in ["crate::inplay::turn(app)", "crate::inplay::saw(app, "] {
                assert_eq!(text.matches(word).count(), 1, "{word}");
                text = text.replace(word, "");
            }
        }
        // One word of the live connection's own.
        let text = text.replace("\"inplay\"\n", "");
        assert_eq!(walls::ident_containing(&text, "inplay"), None, "{rel}");
    }
}

#[test]
fn askj_is_asked_about_the_list_from_three_places() {
    let words = code(WORDS);
    // The function itself, and its three callers.
    assert_eq!(count(words, "ask"), 4);
    for (caller, about) in [
        ("fn added<", "\"added\""),
        ("fn news_came<", "\"news\""),
        ("pub async fn inplay_read<", "\"read\""),
    ] {
        let b = body_of(words, caller);
        assert_eq!(
            (count(b, "ask"), b.matches(about).count()),
            (1, 1),
            "{caller}"
        );
    }
    // Each caller is called once: by the tap, by the loop, by the router.
    let list = code(LIST);
    for (from, call) in [
        ("pub async fn inplay_set<", "words::added("),
        ("fn turn<", "words::news_came("),
    ] {
        assert!(body_of(list, from).contains(call), "{call}");
        assert_eq!(list.matches(call).count(), 1, "{call}");
    }
    assert_eq!(count(code(ROUTER), "inplay_read"), 1);
    // The short answer has one more caller, and no other way to a model is named.
    for (rel, text) in sources().iter().filter(|(r, _)| r.contains("/src/")) {
        let n = match rel.as_str() {
            WORDS => 1,
            STUDIO => 2,
            _ => 0,
        };
        assert_eq!(count(text, "short_answer"), n, "{rel}");
    }
    for f in ours() {
        for way in ["call", "ChatModel", "reqwest", "ureq", "claude"] {
            assert_eq!(count(code(f), way), 0, "{f} names {way}");
        }
    }
}

#[test]
fn only_read_it_sees_the_book_and_nobody_the_money() {
    let words = code(WORDS);
    let read = body_of(words, "pub async fn inplay_read<");
    assert_eq!(count(read, "microstructure_for_ai"), 1);
    assert_eq!(count(words, "microstructure_for_ai"), 1);
    // The page's headlines, those no AI may be given among them, have the page alone.
    let named: Vec<_> = (sources().iter())
        .filter(|(r, t)| r.contains("/src/") && count(t, "page_headlines") > 0)
        .map(|(r, _)| r.as_str())
        .collect();
    assert_eq!(named, ["crates/web/src/inplay/stock.rs", FEED]);
    for own in [
        "news_screen",
        "page_headlines",
        "live_book",
        "recent_ticks",
        "last_minute",
        "stock_accounts",
        "inplay_yours",
        "inplay_price",
        "exit_rows",
        "askj_memory",
        "chat_messages",
    ] {
        assert_eq!(count(words, own), 0, "{own}");
    }
}

/// What the page reads of the accounts: the looks the order column has, and the open stops.
const READS: [&str; 4] = [
    "alpaca_look_read",
    "webull_look_again",
    "open_alpaca_stops",
    "open_webull_stops",
];

#[test]
fn the_lists_files_name_no_way_to_an_order() {
    let sends = walls::derive(sources());
    for f in ours() {
        // The word to the open windows is no order.
        let text = code(f).replace("self.news_live.tx.send(", "");
        assert_eq!(sends.fault_except(&text, &READS), None, "{f}");
        for part in [
            "_ticket",
            "preview",
            "Preview",
            "exit",
            "optionhand",
            "chart_quote",
            "stock_looks",
        ] {
            assert_eq!(walls::ident_containing(&text, part), None, "{f}");
        }
    }
    for bad in ["port.place(&order)", "broker.cancel(id)"] {
        assert!(sends.fault_except(bad, &READS).is_some(), "{bad}");
    }
}
