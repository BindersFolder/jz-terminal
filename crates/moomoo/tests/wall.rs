//! The moomoo crate reads market data and nothing else: no trade path, no trade or write
//! scope, no account, order or watchlist code.

use std::path::Path;

fn sources() -> Vec<(String, String)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut out = vec![];
    for e in std::fs::read_dir(&dir).unwrap().flatten() {
        let p = e.path();
        if p.extension().is_some_and(|x| x == "rs") {
            out.push((
                p.file_name().unwrap().to_string_lossy().to_string(),
                std::fs::read_to_string(&p).unwrap(),
            ));
        }
    }
    assert!(out.len() >= 6, "the crate's files were not found");
    out
}

const NEVER: &[&str] = &[
    "trade:",
    "quote:write",
    "webapi-trade",
    "/trade",
    "trd_",
    "oauth",
    "account_id",
    "accounts",
    "/account",
    "acc_id",
    "watchlist",
    "place_order",
    "place-order",
    "placeorder",
    "/place",
    "cancel",
    "modify",
    "position",
    "unlock",
    "/order/",
    "orders",
    "sim-trade",
];

#[test]
fn no_trade_path_scope_or_order_code_exists_in_the_crate() {
    for (name, text) in sources() {
        let low = text.to_ascii_lowercase();
        for word in NEVER {
            assert!(!low.contains(word), "{name} contains {word}");
        }
    }
}

#[test]
fn every_path_the_crate_can_ask_is_a_quote_read() {
    for c in moomoo::Call::ALL {
        let t = c.tail();
        assert!(!t.contains("trade") && !t.contains("account"), "{t}");
        let path = format!("/api/v1.0/quote{}", t.replace("{symbol}", "US.AAPL"));
        assert_eq!(moomoo::gate(c.method(), &path, ""), Ok(c));
        if c.method() == "POST" {
            assert!(
                matches!(c, moomoo::Call::StockQuote | moomoo::Call::OrderBook),
                "{c:?}"
            );
        }
    }
    for p in [
        "/api/v1.0/trade/order",
        "/api/v1.0/trade/place-order",
        "/api/v1.0/quote/../trade/order",
        "/api/v1.0/account/list",
    ] {
        assert!(moomoo::gate("POST", p, "").is_err(), "{p}");
        assert!(moomoo::gate("GET", p, "").is_err(), "{p}");
    }
}

#[test]
fn the_real_hosts_are_only_the_quote_ones() {
    let hosts: Vec<String> = sources()
        .iter()
        .flat_map(|(_, t)| {
            t.match_indices("://")
                .map(|(i, _)| {
                    t[i + 3..]
                        .split(['/', '"'])
                        .next()
                        .unwrap_or("")
                        .to_string()
                })
                .collect::<Vec<_>>()
        })
        .filter(|h| h.ends_with(&["moomoo", ".com"].concat()))
        .collect();
    let mut hosts = hosts;
    hosts.sort();
    hosts.dedup();
    assert_eq!(
        hosts,
        vec![
            "ai-news-search.moomoo.com",
            "webapi-quote.moomoo.com",
            "webapi.moomoo.com"
        ]
    );
}

#[test]
fn the_news_search_is_one_get_path_with_five_plain_names() {
    use moomoo::news::{Kind, PATH, news_gate, query};
    assert_eq!(PATH, "/news_search");
    for k in Kind::ALL {
        let q = query("AAPL", k).unwrap();
        assert_eq!(news_gate("GET", PATH, &q), Ok(()));
        assert!(news_gate("POST", PATH, &q).is_err());
        for p in [
            "/api/v1.0/trade/place-order",
            "/api/v1.0/quote/stock-quote",
            "/news_search/x",
        ] {
            assert!(news_gate("GET", p, &q).is_err(), "{p}");
        }
    }
}
