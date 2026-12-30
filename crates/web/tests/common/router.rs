//! The routes, as the router's own text has them, and the two it takes from crates/daytrade.

use std::path::{Path, PathBuf};

pub struct Route {
    pub path: String,
    pub reads: bool,
    pub writes: bool,
}

fn sources(d: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(d).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            sources(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// The text before the bracket that closes it, and the text after.
fn closed(text: &str) -> (&str, &str) {
    let mut open = 1;
    for (i, c) in text.char_indices() {
        match c {
            '(' => open += 1,
            ')' => open -= 1,
            _ => {}
        }
        if open == 0 {
            return (&text[..i], &text[i + 1..]);
        }
    }
    panic!("a route with no end");
}

fn route(path: &str, handlers: &str) -> Route {
    let (mut reads, mut writes) = (false, false);
    let (mut rest, _) = closed(handlers);
    while let Some((name, args)) = rest.split_once('(') {
        match name.trim_matches([',', '.', ' ', '\n']) {
            "get" => reads = true,
            "post" => writes = true,
            "layer" => {}
            other => panic!("{path}: {other} is not a method this reader knows"),
        }
        rest = closed(args).1;
    }
    assert!(reads || writes, "{path} answers no method");
    Route {
        path: path.into(),
        reads,
        writes,
    }
}

pub fn all() -> Vec<Route> {
    let mut files = vec![];
    sources(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut files,
    );
    let mut found = vec![];
    for f in files {
        let text = std::fs::read_to_string(&f).unwrap();
        for piece in text.split(".route(").skip(1) {
            let Some(rest) = piece.trim_start().strip_prefix('"') else {
                panic!("a route not named by a plain string in {}", f.display());
            };
            let (path, handlers) = rest.split_once('"').unwrap();
            found.push(route(path, handlers));
        }
        assert!(!text.contains(".nest("), "nested routes in {}", f.display());
        for piece in text.split(".merge(").skip(1) {
            let day = piece.starts_with("daytrade::routes(");
            assert!(day, "another crate's routes in {}", f.display());
            let day = |path: &str, writes| Route {
                path: path.into(),
                reads: true,
                writes,
            };
            found.extend([day(daytrade::SWITCH, true), day(daytrade::GATE, false)]);
        }
    }
    found
}

/// The writes whose path starts so.
pub fn writes(start: &str) -> Vec<String> {
    let all = all().into_iter().filter(|r| r.writes);
    all.map(|r| r.path)
        .filter(|p| p.starts_with(start))
        .collect()
}

pub fn is_write(path: &str) -> bool {
    writes(path).iter().any(|p| p == path)
}

/// The writes of IBKR's ticket that prepare, send, change or cancel an order.
pub const ORDER_ENDPOINTS: [&str; 8] = [
    "/api/ticket/preview",
    "/api/ticket/send",
    "/api/ticket/cancel",
    "/api/ticket/change/preview",
    "/api/ticket/change/confirm",
    "/api/ticket/option/preview",
    "/api/ticket/option/send",
    "/api/ticket/option/cancel",
];
