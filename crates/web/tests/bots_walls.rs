//! The typed bots watch and send nothing: their files name no way to an order, nothing but the
//! user's own words makes a rule, and nothing but the user's own tap moves a bot.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

#[path = "common/router.rs"]
#[allow(dead_code)]
mod router;
#[path = "common/walls.rs"]
#[allow(dead_code)]
mod walls;

fn walk(d: &Path, out: &mut Vec<PathBuf>) {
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
        files.iter().map(|f| (rel(f), text(f))).collect()
    })
}

const RULES: &str = "crates/strategies/src/typed.rs";
const SETUPS: &str = "crates/strategies/src/setups.rs";
const STORE: &str = "crates/store/src/bots.rs";
const WORDS: &str = "crates/web/src/bot_rule.rs";
const LOOP: &str = "crates/web/src/bots.rs";
const LOOP_PARTS: &str = "crates/web/src/bots/";
const CHAT: &str = "crates/web/src/chat.rs";
const TOOLS: &str = "crates/web/src/claude_tools.rs";
const ROUTER: &str = "crates/web/src/lib.rs";

fn is_a_bots_file(rel: &str) -> bool {
    [RULES, SETUPS, STORE, WORDS, LOOP].contains(&rel) || rel.starts_with(LOOP_PARTS)
}

fn text_of(rel: &str) -> &'static str {
    let found = sources().iter().find(|(r, _)| r == rel);
    &found.unwrap_or_else(|| panic!("{rel} was not found")).1
}

fn bots_files() -> Vec<(&'static str, &'static str)> {
    let all: Vec<_> = (sources().iter())
        .filter(|(r, _)| is_a_bots_file(r))
        .map(|(r, t)| (r.as_str(), t.as_str()))
        .collect();
    assert!(all.len() >= 6, "{}", all.len());
    all
}

/// What a file may name that has the same name as something of the order modules: the one neutral
/// look at prices.
const NEUTRAL: [&str; 1] = ["stock_looks"];

/// The crates a bots file may name.
const CRATES: [&str; 6] = ["alerts", "engine", "host", "news", "store", "strategies"];

fn other_crates() -> &'static [&'static str] {
    static C: OnceLock<Vec<&str>> = OnceLock::new();
    C.get_or_init(|| {
        let of = |r: &'static str| r.strip_prefix("crates/")?.split('/').next();
        let mut all: Vec<_> = sources().iter().filter_map(|(r, _)| of(r)).collect();
        all.dedup();
        all.retain(|c| !CRATES.contains(c));
        assert!(
            all.contains(&"broker") && all.contains(&"alpaca"),
            "{all:?}"
        );
        all
    })
}

/// A way to an order, or to what only an order needs.
fn order_fault(text: &str) -> Option<String> {
    static D: OnceLock<walls::Derived> = OnceLock::new();
    let sends = D.get_or_init(|| walls::derive(sources()));
    if let Some(w) = sends.fault_except(text, &NEUTRAL) {
        return Some(w);
    }
    for part in [
        "_ticket",
        "optionhand",
        "apaper",
        "alive_",
        "wpaper",
        "wlive",
        "mlive_",
        "sell_now",
        "exit_",
        "alpaca",
        "webull_",
        "moomoo_",
        "schwab",
        "kalshi",
        "Preview",
        "preview",
    ] {
        if let Some(w) = walls::ident_containing(text, part) {
            return Some(w);
        }
    }
    if let Some(c) = other_crates().iter().find(|c| walls::has_ident(text, c)) {
        return Some(c.to_string());
    }
    // The engine holds the order port: only its calendar and the port's type name are used, and of
    // the host only its clock and its message to the user.
    let t = walls::tokens(text);
    let next = |i: usize| t.get(i + 1).map_or("", String::as_str);
    for (i, w) in t.iter().enumerate() {
        let after = t.get(i + 2).map_or("", String::as_str);
        let before = i.checked_sub(1).map_or("", |j| t[j].as_str());
        let bad = match w.as_str() {
            "engine" => next(i) != "::" || !["calendar", "OrderPort"].contains(&after),
            "host" if before == "." => next(i) != "." || !["now", "notify"].contains(&after),
            _ => false,
        };
        if bad {
            return Some(format!("{w}{}{after}", next(i)));
        }
    }
    None
}

#[test]
fn the_bots_files_name_no_way_to_an_order() {
    for (rel, text) in bots_files() {
        assert_eq!(order_fault(text), None, "{rel} reaches an order");
    }
}

#[test]
fn a_planted_way_to_an_order_is_found() {
    for bad in [
        "app.host.engine.place(o)",
        "self.host.engine",
        "use engine::orders::Order;",
        "port.place(&order)",
        "crate::alpaca_ticket::send(app)",
        "app.schwab.client()",
        "st.apaper_exits()",
        "self.sell_now(row)",
        "broker.cancel(id)",
        "app.exit_start(row)",
    ] {
        assert!(order_fault(bad).is_some(), "{bad}");
    }
    for fine in [
        "app.stock_looks(&syms)",
        "app.host.now()",
        "use engine::calendar::{self, Phase};",
    ] {
        assert_eq!(order_fault(fine), None, "{fine}");
    }
}

/// The caller hands the setups the time and all that was seen.
#[test]
fn the_setups_have_no_clock_and_read_nothing() {
    let fault = |text: &str| {
        let crates = ["alerts", "engine", "host", "news", "store"];
        let names = [
            "Utc",
            "Local",
            "Instant",
            "SystemTime",
            "fs",
            "env",
            "net",
            "process",
        ];
        crates.iter().any(|c| walls::names_crate_path(text, c))
            || names.iter().any(|n| walls::has_ident(text, n))
            || walls::has_call(text, "now")
    };
    assert!(!fault(text_of(SETUPS)));
    for bad in [
        "Utc::now()",
        "clock.now()",
        "std::fs::read(p)",
        "store::Store",
    ] {
        assert!(fault(bad), "{bad}");
    }
}

/// The store's functions about bots that only read.
const READS: [&str; 9] = [
    "bot_asking",
    "bot",
    "bots",
    "bots_watched",
    "bot_numbers",
    "bot_signals",
    "bot_trades",
    "bot_trades_since",
    "bot_day_hit",
];

fn public_fns(text: &str) -> Vec<String> {
    let t = walls::tokens(text);
    let mut out = vec![];
    for (i, w) in t.iter().enumerate() {
        let from = i.saturating_sub(5);
        if w == "fn" && t[from..i].iter().any(|w| w == "pub") {
            out.push(t[i + 1].clone());
        }
    }
    out
}

/// Every name that makes, changes, starts, stops or settles a bot.
fn moves() -> Vec<String> {
    let mut all = public_fns(text_of(STORE));
    all.retain(|n| !READS.contains(&n.as_str()));
    assert!(all.len() >= 14, "{all:?}");
    for (rel, text) in bots_files() {
        if rel.starts_with("crates/web/") {
            all.extend(public_fns(text));
        }
    }
    // Words that only read, and names too plain to look for.
    let plain = [
        "to_a_bot",
        "still_asked",
        "bots_told",
        "day_for",
        "lines",
        "notes",
        "name_of",
        "end_words",
        "rule_words_system",
        "check_words",
    ];
    all.retain(|n| !plain.contains(&n.as_str()));
    for want in [
        "bot_start",
        "set_bot_numbers",
        "typed_words",
        "bot_move",
        "made_of",
    ] {
        assert!(all.iter().any(|n| n == want), "{want}");
    }
    all
}

/// The first move of a bot that a text names, `start` and `look` only by their module.
fn move_fault(text: &str, allowed: &[&str]) -> Option<String> {
    if text.contains("/api/bots") {
        return Some("/api/bots".into());
    }
    let t = walls::tokens(text);
    let of_bots = |i: usize| i >= 2 && t[i - 1] == "::" && t[i - 2] == "bots";
    moves().into_iter().find(|n| {
        let plain = !n.contains('_');
        let named = |(i, w): (usize, &String)| w == n && (!plain || of_bots(i));
        !allowed.contains(&n.as_str()) && t.iter().enumerate().any(named)
    })
}

#[test]
fn nothing_but_the_page_moves_a_bot() {
    for (rel, text) in sources() {
        let ours = is_a_bots_file(rel) || rel == ROUTER || rel.contains("/tests/");
        if ours || rel.ends_with("/examples/sandbox.rs") {
            continue;
        }
        // The user's own message, and nothing else of the chat, becomes a rule.
        let allowed: &[&str] = if rel == CHAT { &["made_of"] } else { &[] };
        assert_eq!(move_fault(text, allowed), None, "{rel} moves a bot");
        if rel != CHAT {
            assert!(!walls::has_ident(text, "bot_rule"), "{rel} names bot_rule");
        }
    }
    for bad in [
        "st.bot_start(1, 1, at)",
        "crate::bots::bot_move(app)",
        "crate::bots::start(&app)",
        "app.post(\"/api/bots/1/move\")",
    ] {
        assert!(move_fault(bad, &[]).is_some(), "{bad}");
    }
}

#[test]
fn only_the_users_own_message_becomes_a_rule() {
    let count = |text: &str, name: &str| {
        let t = walls::tokens(text);
        t.iter().filter(|w| *w == name).count()
    };
    let chat = text_of(CHAT);
    // Once called, in the reply to the user; and that once called, by the send of their message.
    assert_eq!(count(chat, "made_of"), 1);
    assert_eq!(count(chat, "bot_reply"), 2);
    let send = chat.split("pub async fn send<").nth(1).unwrap();
    let send = send.split("\npub async fn ").next().unwrap();
    assert!(walls::has_method_call(send, "bot_reply"));
    // AskJ's tools read the bots by one name.
    let tools = text_of(TOOLS);
    assert_eq!(count(tools, "bots_told"), 1);
    let router = text_of(ROUTER);
    assert_eq!(count(router, "bot_rule"), 1);
}

#[test]
fn no_text_of_others_reaches_a_rule() {
    for (rel, text) in bots_files() {
        for part in [
            "headline",
            "newsfeed",
            "NewsRow",
            "playbook",
            "askj_memory",
            "chat_messages",
            "filing",
            "drawing",
            "notes_for",
            "moomoo_news",
            "news_archive",
        ] {
            assert_eq!(
                walls::ident_containing(text, part),
                None,
                "{rel} names {part}"
            );
        }
    }
}

#[test]
fn every_bots_route_asks_for_the_login_first() {
    let routes = router::all();
    let ours: Vec<_> = routes
        .iter()
        .filter(|r| r.path.starts_with("/api/bots"))
        .collect();
    assert_eq!(ours.len(), 6);
    let lib = text_of(ROUTER);
    let page = text_of("crates/web/src/bots/page.rs");
    let handlers: Vec<&str> = page.split("\npub async fn ").skip(1).collect();
    assert_eq!(handlers.len(), 6);
    for h in handlers {
        let name = h.split('<').next().unwrap();
        assert!(
            lib.contains(&format!("bots::{name}::<P, M>")),
            "{name} is no route"
        );
        let body = h.split(") -> Answer {").nth(1).unwrap().trim_start();
        assert!(body.starts_with("app.require(&headers)?;"), "{name}");
    }
}
