//! The trade crate reads and does nothing else yet: every request is a GET of its own mode's
//! reads, and no path that places, changes, confirms or ends an order, moves money or reads
//! quotes exists in it.

use std::path::Path;

use moomoo_trade::{Call, Mode, gate};

fn rust_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().to_string();
        if p.is_dir() {
            if name != "target" && !name.starts_with('.') {
                rust_files(&p, out);
            }
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// Every Rust file under the crate's src/, subfolders included, by its path inside src/.
fn sources() -> Vec<(String, String)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = vec![];
    rust_files(&dir, &mut files);
    let out: Vec<(String, String)> = files
        .into_iter()
        .map(|p| {
            (
                p.strip_prefix(&dir)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/"),
                std::fs::read_to_string(&p).unwrap(),
            )
        })
        .collect();
    assert!(out.len() >= 7, "the crate's files were not found");
    out
}

const NEVER: &[&str] = &[
    "order_confirm",
    "confirm_id",
    "jump_url",
    "/cancel",
    "/modify",
    "modify_order",
    "cancel_order",
    "place_order",
    "/quote",
    "transfer",
    "withdraw",
    "deposit",
    "journal",
    "algo",
    "\"post\"",
    "\"put\"",
    "\"delete\"",
    "\"patch\"",
    ".post(",
    ".put(",
    ".delete(",
    "send_string",
    "send_json",
    "send_bytes",
    "send_form",
    "ureq::get(",
    "ureq::post(",
    "ureq::put(",
    "ureq::delete(",
    "ureq::patch(",
    "ureq::head(",
    "ureq::request",
    "ureq::agent(",
    "agent::new(",
    "agent::from(",
    "ureq::builder",
    "agentbuilder::default",
];

#[test]
fn no_write_quote_or_money_path_exists_in_the_crate() {
    let short = ["SELL", "_SHORT"].concat();
    let back = ["BUY", "_BACK"].concat();
    for (name, text) in sources() {
        let low = text.to_ascii_lowercase();
        for word in NEVER {
            assert!(!low.contains(word), "{name} contains {word}");
        }
        assert!(!text.contains(&short), "{name} names a short sale");
        assert!(!text.contains(&back), "{name} names a buy back");
    }
}

#[test]
fn every_call_is_a_get_of_its_own_mode_and_passes_only_that_mode_s_gate() {
    for c in Call::ALL {
        assert_eq!(c.method(), "GET", "{c:?}");
        let tail = c.tail().replace("{acc}", "10000001").replace("{id}", "42");
        let path = format!("{}{tail}", c.mode().prefix());
        assert_eq!(gate(c.mode(), "GET", &path, ""), Ok(c), "{path}");
        let other = match c.mode() {
            Mode::Paper => Mode::Live,
            Mode::Live => Mode::Paper,
        };
        assert!(gate(other, "GET", &path, "").is_err(), "{path}");
        for m in ["POST", "PUT", "DELETE", "PATCH", "get"] {
            assert!(gate(c.mode(), m, &path, "").is_err(), "{m} {path}");
        }
    }
}

#[test]
fn a_planted_write_path_passes_neither_gate() {
    let planted = [
        "/api/v1.0/accounts/1/orders/2",
        "/api/v1.0/accounts/1/order_confirm",
        "/api/v1.0/accounts/1/orders/detail",
        "/api/v1.0/accounts/1/transfer",
        "/api/v1.0/accounts/1/fills_history",
        "/api/v1.0/sim-trade/1/orders/2/cancel",
        "/api/v1.0/sim-trade/1/orders/2/modify",
        "/api/v1.0/sim-trade/1/max-buy-sell",
        "/api/v1.0/sim-trade/1/orders/2",
        "/api/v1.0/quote/stock-quote",
        "/api/v1.0/quote/US.AAPL/rt-ticker",
        "/api/v1.0/accounts/../quote/stock-quote",
        "/api/v1.0/server-time",
    ];
    for p in planted {
        for mode in [Mode::Paper, Mode::Live] {
            for m in ["GET", "POST", "PUT", "DELETE"] {
                assert!(gate(mode, m, p, "").is_err(), "{mode:?} {m} {p}");
            }
        }
    }
    for p in [
        "/api/v1.0/accounts/1/orders",
        "/api/v1.0/sim-trade/1/orders",
    ] {
        for mode in [Mode::Paper, Mode::Live] {
            for m in ["POST", "PUT", "DELETE"] {
                assert!(gate(mode, m, p, "").is_err(), "{mode:?} {m} {p}");
            }
        }
    }
}

#[test]
fn the_transport_can_only_get() {
    let (_, lib) = sources().into_iter().find(|(n, _)| n == "lib.rs").unwrap();
    let start = lib.find("pub trait Transport").unwrap();
    let body = &lib[start..start + lib[start..].find('}').unwrap()];
    let fns: Vec<&str> = body.matches("fn ").collect();
    assert_eq!(fns.len(), 1, "{body}");
    assert!(body.contains("fn get("), "{body}");
    assert!(lib.contains("agent().get(&req.url())"));
    assert!(!lib.contains("agent().request("));
}

#[test]
fn the_one_real_host_is_moomoo_s_web_api() {
    let suffix = ["moomoo", ".com"].concat();
    let mut hosts: Vec<String> = sources()
        .iter()
        .flat_map(|(_, t)| {
            t.match_indices("://")
                .map(|(i, _)| {
                    t[i + 3..]
                        .split(['/', '"', ':'])
                        .next()
                        .unwrap_or("")
                        .to_string()
                })
                .collect::<Vec<_>>()
        })
        .filter(|h| h.ends_with(&suffix))
        .collect();
    hosts.sort();
    hosts.dedup();
    assert_eq!(hosts, [["webapi.", suffix.as_str()].concat()]);
}

#[test]
fn ureq_is_named_only_in_lib_and_every_agent_but_the_read_one_keeps_no_pooled_connection() {
    let files = sources();
    for (name, text) in &files {
        if name != "lib.rs" {
            assert!(!text.contains("ureq"), "{name} names ureq");
        }
    }
    let (_, lib) = files.iter().find(|(n, _)| n == "lib.rs").unwrap();
    let built = lib.matches("AgentBuilder").count();
    let news = lib.matches("AgentBuilder::new()").count();
    assert_eq!(
        built, news,
        "every agent is made by AgentBuilder::new(), where this wall counts it"
    );
    assert_eq!(
        lib.matches(".build()").count(),
        news,
        "every build is an agent this wall counts"
    );
    let mut read_agents = 0;
    for (at, _) in lib.match_indices("AgentBuilder::new()") {
        let before = &lib[..at];
        let f = before.rfind("fn ").expect("a builder inside a function");
        let name: String = before[f + 3..]
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        let end = lib[at..].find(".build()").expect("a builder that builds");
        let chain = &lib[at..at + end];
        if name == "agent" {
            read_agents += 1;
        } else {
            assert!(
                chain.contains(".max_idle_connections(0)"),
                "the agent in fn {name} keeps pooled connections, which ureq retries on by itself"
            );
        }
    }
    assert_eq!(read_agents, 1, "the one read agent, in fn agent");
}

fn has_ident(text: &str, want: &str) -> bool {
    text.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .any(|tok| tok == want)
}

#[test]
fn only_the_two_moomoo_crates_name_the_any_method_signer() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut files = vec![];
    rust_files(&crates, &mut files);
    let me = "moomoo_trade/tests/wall.rs";
    let mut seen = vec![];
    for p in files {
        let rel = p
            .strip_prefix(&crates)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let text = std::fs::read_to_string(&p).unwrap_or_default();
        if rel == me || !has_ident(&text, "signed_headers") {
            continue;
        }
        assert!(
            rel.starts_with("moomoo/") || rel.starts_with("moomoo_trade/"),
            "{rel} names signed_headers"
        );
        seen.push(rel);
    }
    for f in ["moomoo/src/sign.rs", "moomoo_trade/src/keys.rs"] {
        assert!(seen.iter().any(|s| s == f), "{f} not found in {seen:?}");
    }
}

#[test]
fn signer_wall_catches_aliases_and_function_values() {
    for hit in [
        "use moomoo::signed_headers as sign;\nsign(&id);",
        "use moomoo as m;\nm::signed_headers(&id);",
        "let f = moomoo::signed_headers;",
        "moomoo::signed_headers(&id, &key)",
    ] {
        assert!(has_ident(hit, "signed_headers"), "missed: {hit}");
    }
    assert!(!has_ident(
        "fn each_request_carries_the_signed_headers_and_a_token_only_when_given() {}",
        "signed_headers"
    ));
}

#[test]
fn the_data_crate_still_has_no_trade_code() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../moomoo/src");
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let text = std::fs::read_to_string(e.path()).unwrap();
        assert!(!text.contains("moomoo_trade"), "{:?}", e.path());
        assert!(!text.contains("sim-trade"), "{:?}", e.path());
    }
}
