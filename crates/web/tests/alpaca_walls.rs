use std::path::{Path, PathBuf};
use std::sync::OnceLock;

#[path = "common/walls.rs"]
#[allow(dead_code)]
mod walls;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

const FORMATS: [&str; 10] = [
    ".rs", ".sql", ".sh", ".py", ".ts", ".md", ".json", ".toml", ".yaml", ".yml",
];

const ROOTS: [&str; 6] = ["crates", "tools", "tests", "screen", "config", "docs"];

fn walk(d: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(d).unwrap().flatten() {
        let p = e.path();
        let name = p.file_name().unwrap().to_string_lossy().to_string();
        if p.is_dir() {
            if name != "target" && name != "node_modules" && !name.starts_with('.') {
                walk(&p, out);
            }
        } else if FORMATS.iter().any(|x| name.ends_with(x)) {
            out.push(p);
        }
    }
}

fn sources() -> Vec<(String, String)> {
    let mut files = vec![];
    for top in ROOTS {
        let d = repo().join(top);
        if d.is_dir() {
            walk(&d, &mut files);
        }
    }
    let root = repo().canonicalize().unwrap();
    files
        .into_iter()
        .map(|f| {
            let rel = f
                .canonicalize()
                .unwrap()
                .strip_prefix(&root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            (rel, std::fs::read_to_string(&f).unwrap_or_default())
        })
        .collect()
}

const TABLES: [&str; 11] = [
    "alpaca_orders",
    "alpaca_trading",
    "alpaca_live_orders",
    "alpaca_live_trading",
    "alpaca_exits",
    "alpaca_exit_buys",
    "alpaca_exit_sales",
    "alpaca_exit_others",
    "alpaca_exit_plans",
    "alpaca_exit_preset",
    "alpaca_exit_live",
];

/// The one place the router names the stops: their routes, as they are mounted.
const MOUNTS_THE_EXITS: [&str; 11] = [
    "pub mod alpaca_exits;",
    "get(alpaca_exits::live_exits::<P, M>).post(alpaca_exits::set_live_exits::<P, M>),",
    "post(alpaca_exits::exits_preview::<P, M>),",
    "post(alpaca_exits::exits_start::<P, M>),",
    "post(alpaca_exits::exits_move::<P, M>),",
    "post(alpaca_exits::exits_sell_now::<P, M>),",
    "post(alpaca_exits::exits_remove::<P, M>),",
    "post(alpaca_exits::exits_resume::<P, M>),",
    "post(alpaca_exits::exits_off_all::<P, M>),",
    "\"/api/alpaca/live/exits\",",
    "\"/api/setup/exit-preset\",",
];

/// Alpaca's first table of stops and its two modules of them share a name, and the usual stop is
/// kept in one of its tables for every broker: these files may say so, on these lines and no
/// others.
const NAMES_THE_EXITS: [(&str, &[&str]); 7] = [
    (
        "crates/store/src/lib.rs",
        &[
            "pub mod alpaca_exits;",
            "(61, include_str!(\"../migrations/0061_alpaca_exits.sql\")),",
        ],
    ),
    ("crates/web/src/lib.rs", &MOUNTS_THE_EXITS),
    (
        "crates/store/src/exits.rs",
        &["const PRESET: &str = \"alpaca_exit_preset\";"],
    ),
    (
        "crates/store/src/webull_exits.rs",
        &[".filter(|(n, _)| n.starts_with(\"alpaca_exit\") && n != \"alpaca_exit_preset\")"],
    ),
    (
        "crates/web/tests/webull/exits.rs",
        &["assert!(!web::exits::exits_live_on(&web::alpaca_exits::house("],
    ),
    (
        "crates/web/tests/common/walls.rs",
        &[
            "| \"crates/store/src/alpaca_exits.rs\"",
            "| \"crates/web/src/alpaca_exits.rs\"",
        ],
    ),
    (
        "crates/engine/src/exits.rs",
        &[
            "let text = |on: bool| live_switch_text(\"alpaca_exit_live\", on, by, at);",
            "assert_eq!(text(true), format!(\"alpaca_exit_live|true|{by}|{at}\"));",
        ],
    ),
];

/// The text less the lines a file may say the stops' name on.
fn past_the_exits(rel: &str, text: &str) -> String {
    let lines = NAMES_THE_EXITS.iter().find(|(f, _)| *f == rel);
    let lines = lines.map_or(&[][..], |(_, l)| l);
    let kept = text.lines().filter(|l| !lines.contains(&l.trim()));
    kept.collect::<Vec<_>>().join("\n")
}

const MAY_NAME_TABLES: [&str; 22] = [
    "crates/store/migrations/0029_alpaca.sql",
    "crates/store/migrations/0036_alpaca_live.sql",
    "crates/store/migrations/0037_order_sessions.sql",
    "crates/store/migrations/0050_orders_ended.sql",
    "crates/store/migrations/0051_alpaca_account_key.sql",
    "crates/store/migrations/0054_crypto_rows.sql",
    "crates/store/migrations/0055_crypto_switches.sql",
    "crates/store/migrations/0060_alpaca_live_session.sql",
    "crates/store/migrations/0061_alpaca_exits.sql",
    "crates/store/src/alpaca.rs",
    "crates/store/src/alpaca_exits.rs",
    "crates/web/src/alpaca_exits.rs",
    "crates/web/src/alpaca_ticket.rs",
    "crates/web/tests/alpaca.rs",
    "crates/web/tests/alpaca/exits.rs",
    "crates/web/tests/alpaca/hand.rs",
    "crates/web/tests/alpaca/routes.rs",
    "crates/web/tests/alpaca_walls.rs",
    "crates/web/tests/broker_walls.rs",
    "screen/tests/alpacaticket.test.ts",
    "screen/tests/toggle.test.ts",
    "docs/terminal.md",
];

fn names_alpaca_trading(text: &str) -> Option<String> {
    names_alpaca_trading_except(text, &[])
}

fn names_alpaca_trading_except(text: &str, allowed: &[&str]) -> Option<String> {
    let text = if allowed.is_empty() {
        text.to_string()
    } else {
        walls::without(text, allowed)
    };
    for t in TABLES {
        if walls::ident_containing(&text, t).is_some() {
            return Some(t.into());
        }
    }
    for w in [
        "apaper_",
        "alive_cap",
        "alive_lower_cap",
        "alive_raise_cap",
        "AlpacaOrderRow",
        "NewAlpacaOrder",
        "alpaca_ticket",
        "AlpacaLive",
        "alpaca_held",
    ] {
        if walls::ident_containing(&text, w).is_some() {
            return Some(w.into());
        }
    }
    if walls::names_crate_path(&text, "alpaca") {
        return Some("alpaca::".into());
    }
    None
}

#[test]
fn no_sql_outside_the_alpaca_module_names_its_tables() {
    let files = sources();
    assert!(files.len() > 100, "{}", files.len());
    let mut seen_migration = false;
    for (rel, text) in &files {
        if rel == MAY_NAME_TABLES[0] {
            seen_migration = true;
        }
        if MAY_NAME_TABLES.contains(&rel.as_str()) {
            continue;
        }
        let text = past_the_exits(rel, text);
        for t in TABLES {
            assert!(!text.contains(t), "{rel} names {t}");
        }
    }
    assert!(seen_migration, "the walk did not reach the migration");
}

fn reader(what: &str, paths: &[&str]) {
    let files = sources();
    let mut checked = 0;
    for (rel, text) in &files {
        let hit = paths
            .iter()
            .any(|p| rel == p || (p.ends_with('/') && rel.starts_with(p)));
        if !hit {
            continue;
        }
        checked += 1;
        assert_eq!(
            names_alpaca_trading(&past_the_exits(rel, text)),
            None,
            "{what}: {rel} reaches Alpaca's rows"
        );
    }
    assert!(checked > 0, "{what}: none of {paths:?} was found");
}

#[test]
fn the_evening_run_and_the_bots_never_see_alpaca_rows() {
    reader(
        "the evening run and bots",
        &["crates/host/", "crates/strategies/"],
    );
}

#[test]
fn the_engine_and_reconcile_never_see_alpaca_rows() {
    reader(
        "the engine and reconcile",
        &[
            "crates/engine/",
            "crates/broker/",
            "crates/web/src/reconcile.rs",
            "crates/store/src/reconcile.rs",
        ],
    );
}

#[test]
fn the_me_book_s_money_never_sees_alpaca_rows() {
    reader(
        "the me book's money",
        &[
            "crates/store/src/lib.rs",
            "crates/store/src/options.rs",
            "crates/web/src/workspace.rs",
            "crates/web/src/ownorders.rs",
            "crates/web/src/optionbook.rs",
            "crates/web/src/live.rs",
        ],
    );
}

#[test]
fn other_brokers_limits_and_order_paths_never_see_alpaca_rows() {
    reader(
        "other brokers' limits and order paths",
        &[
            "crates/web/src/schwab_ticket.rs",
            "crates/web/src/schwab_page.rs",
            "crates/web/src/kalshi_page.rs",
            "crates/web/src/optionlimits.rs",
            "crates/web/src/optionticket.rs",
            "crates/web/src/optionhand.rs",
            "crates/store/src/schwab.rs",
            "crates/store/src/kalshi.rs",
            "crates/schwab/",
            "crates/kalshi/",
        ],
    );
}

const DOOR: &str = "held_rows";

const ACCESSOR: &str = "alpaca_held";

const OPEN_READERS: [&str; 6] = [
    "crates/web/src/claude_tools.rs",
    "crates/web/src/pack.rs",
    "crates/web/src/watches.rs",
    "crates/web/src/scan.rs",
    "crates/web/src/screener.rs",
    "crates/web/src/research.rs",
];
const DOOR_FILE: &str = "crates/web/src/held.rs";
const FRESH_FILE: &str = "crates/web/src/askj_market.rs";
const HEARTH_FILE: &str = "crates/web/src/hearth.rs";

fn sends() -> &'static walls::Derived {
    static D: OnceLock<walls::Derived> = OnceLock::new();
    D.get_or_init(|| walls::derive(&sources()))
}

fn open_fault(text: &str) -> Option<String> {
    if let Some(w) = names_alpaca_trading(text) {
        return Some(w);
    }
    sends().fault(text)
}

fn open_readers(what: &str, paths: &[&str]) {
    let files = sources();
    for p in paths {
        assert!(
            OPEN_READERS.contains(p),
            "{what}: {p} is not an open reader"
        );
        let (_, text) = files
            .iter()
            .find(|(rel, _)| rel == p)
            .unwrap_or_else(|| panic!("{what}: {p} was not found"));
        assert_eq!(open_fault(text), None, "{what}: {p} reaches past the door");
    }
}

#[test]
fn askj_s_tools_and_pack_get_alpaca_rows_only_through_the_door() {
    open_readers(
        "ASKJ's tools and pack",
        &["crates/web/src/claude_tools.rs", "crates/web/src/pack.rs"],
    );
}

#[test]
fn askj_s_market_reader_reaches_alpaca_holdings_only_through_the_look_door() {
    let (_, text) = sources()
        .into_iter()
        .find(|(r, _)| r == FRESH_FILE)
        .unwrap();
    let code = text.split("#[cfg(test)]").next().unwrap();
    assert_eq!(names_alpaca_trading(code), None);
    assert_eq!(
        sends().fault_except(code, &["alpaca_look_read", "webull_look_read"]),
        None
    );
}

#[test]
fn watches_get_alpaca_rows_only_through_the_door() {
    open_readers("watches", &["crates/web/src/watches.rs"]);
}

#[test]
fn scans_and_the_screener_get_alpaca_rows_only_through_the_door() {
    open_readers(
        "scans",
        &["crates/web/src/scan.rs", "crates/web/src/screener.rs"],
    );
}

#[test]
fn research_gets_alpaca_rows_only_through_the_door() {
    open_readers("research", &["crates/web/src/research.rs"]);
}

#[test]
fn still_walled_ask_j_files_never_see_alpaca_rows() {
    reader(
        "ASKJ's chat, looks, Schwab tools and the Claude crates",
        &[
            "crates/web/src/schwab_tools.rs",
            "crates/web/src/chat.rs",
            "crates/web/src/looks.rs",
            "crates/claude/",
            "crates/mcp_client/",
        ],
    );
}

#[test]
fn still_walled_alerts_and_backtests_never_see_alpaca_rows() {
    reader(
        "the alerts crate, the backtester and research's store",
        &[
            "crates/alerts/",
            "crates/backtest/",
            "crates/store/src/research.rs",
        ],
    );
}

fn door_strays(files: &[(String, String)]) -> Vec<String> {
    files
        .iter()
        .filter(|(rel, text)| {
            rel.starts_with("crates/")
                && rel.ends_with(".rs")
                && !rel.starts_with("crates/web/tests/")
                && walls::has_ident(text, DOOR)
                && !(OPEN_READERS.contains(&rel.as_str()) || rel == HEARTH_FILE || rel == DOOR_FILE)
        })
        .map(|(rel, _)| rel.clone())
        .collect()
}

#[test]
fn only_the_open_readers_and_hearth_use_the_door() {
    let files = sources();
    assert_eq!(door_strays(&files), Vec::<String>::new());
    let users = files
        .iter()
        .filter(|(rel, text)| rel.ends_with(".rs") && walls::has_ident(text, DOOR))
        .count();
    assert!(users > 0, "the walk found no use of the door");
}

#[test]
fn a_spaced_call_a_path_call_and_an_import_of_the_door_are_caught() {
    for planted in [
        "fn f(a: &App) { a . held_rows ( ) }",
        "fn f(a: &App) {\n    a\n        .held_rows\n        ()\n}",
        "fn f(a: &App) { a.held_rows::<>() }",
        "fn f(a: &App) { Inner::held_rows(a) }",
        "use crate::held::Inner as I;\nlet g = I::held_rows;",
        "fn rows(a: &App) -> Held { a.held_rows() }\nfn g(a: &App) { rows(a); }",
    ] {
        let files = vec![("crates/web/src/stray.rs".to_string(), planted.to_string())];
        assert_eq!(
            door_strays(&files),
            ["crates/web/src/stray.rs"],
            "missed: {planted}"
        );
    }
    let ok = vec![(
        "crates/web/src/scan.rs".to_string(),
        "self . held_rows ()".to_string(),
    )];
    assert!(door_strays(&ok).is_empty());
}

#[test]
fn only_the_door_s_file_names_the_accessor() {
    for (rel, text) in sources() {
        if rel.ends_with(".rs")
            && rel != DOOR_FILE
            && rel != "crates/web/src/alpaca_ticket.rs"
            && !rel.starts_with("crates/web/tests/")
        {
            assert!(!text.contains(ACCESSOR), "{rel} names the accessor");
        }
    }
}

fn body_of<'a>(text: &'a str, name: &str) -> &'a str {
    let start = text
        .find(&format!("fn {name}("))
        .unwrap_or_else(|| panic!("no fn {name}"));
    let rest = &text[start..];
    let end = rest.find("\n    }\n").expect("end of the accessor");
    &rest[..end]
}

#[test]
fn the_accessor_reads_the_last_look_and_selects_and_nothing_else() {
    let (_, text) = sources()
        .into_iter()
        .find(|(r, _)| r == "crates/web/src/alpaca_ticket.rs")
        .unwrap();
    let held = body_of(&text, "alpaca_held");
    assert!(held.contains("self.alpaca_shown("), "{held}");
    let shown = body_of(&text, "alpaca_shown");
    assert!(shown.contains("apaper_shown("), "{shown}");
    let body = &format!("{held}\n{shown}");
    for bad in [
        "apaper_hold",
        "apaper_take",
        "apaper_spend",
        "apaper_answer",
        "apaper_read",
        "apaper_cancel_asked",
        "apaper_stopped_mid_send",
        "set_apaper_",
        "look(",
        "client",
        "off_task",
        "place",
        "cancel",
        ".account()",
        ".positions()",
        ".orders(",
        "settle_",
        "Keys",
        ".env",
        "preview_ref",
        "client_order_id",
        "account_id",
    ] {
        assert!(!body.contains(bad), "the accessor names {bad}");
    }
    assert_eq!(
        sends().fault_except(
            body,
            &[
                "alpaca_held",
                "alpaca_shown",
                "apaper_shown",
                "apaper_recent",
                "apaper_with",
                "apaper_on",
                "units",
                "units_text"
            ]
        ),
        None,
        "{body}"
    );
}

#[test]
fn the_door_s_file_reaches_only_the_accessors() {
    let (_, text) = sources().into_iter().find(|(r, _)| r == DOOR_FILE).unwrap();
    let code = text.split("#[cfg(test)]").next().unwrap();
    let accessors = ["alpaca_held", "webull_held"];
    assert_eq!(names_alpaca_trading_except(code, &accessors), None);
    assert_eq!(sends().fault(&walls::without(code, &accessors)), None);
    for bad in ["store", "Keys"] {
        assert!(
            !walls::has_call(code, bad) && !walls::has_ident(code, "Keys"),
            "the door's file names {bad}"
        );
    }
    assert!(!walls::has_call(code, "send") && !walls::has_member(code, "engine"));
}

#[test]
fn hearth_s_export_takes_live_positions_only() {
    let (_, text) = sources()
        .into_iter()
        .find(|(r, _)| r == HEARTH_FILE)
        .unwrap_or_else(|| panic!("{HEARTH_FILE} is not there"));
    let compact: String = text.split_whitespace().collect();
    assert!(compact.contains(".held_rows().hearth_json("), "{text}");
    assert_eq!(open_fault(&text), None);
    for bad in ["orders", "fills", "accounts", "positions", "json"] {
        assert!(!walls::has_member(&text, bad), "hearth.rs names .{bad}");
    }
}

#[test]
fn the_open_walls_own_marks_are_found() {
    assert_eq!(open_fault("let h = self.held_rows();\nh.json()"), None);
    assert_eq!(open_fault("let h = self . held_rows ( );"), None);
    let planted = ["self.host.engine.place", "_order(&s)"].concat();
    for bad in [
        "x.apaper_take(r)",
        "SELECT * FROM alpaca_orders",
        "crate::alpaca_ticket::send(&app)",
        "self.alpaca_held()",
        planted.as_str(),
        "app.store().set_apaper_trading(on)",
        "app . store ( ) . set_apaper_trading ( on )",
        "app\n    .store()\n    .set_apaper_trading::<bool>(on)",
        "crate :: alpaca :: Client :: new ( k )",
        "self.alpaca_held ()",
        "use crate::store::Store as S; S::apaper_hold(&s, o)",
        "fn rows(a: &App) -> Vec<Row> { a.store().apaper_recent(30).unwrap() }\nfn g(a: &App) { rows(a); }",
        "fn go(a: &App) { a.engine . send ( o ) }",
        "let f = alpaca_ticket :: send;",
    ] {
        assert!(open_fault(bad).is_some(), "missed: {bad}");
    }
}

#[test]
fn the_derived_list_holds_every_store_write_and_switch_of_both_modules() {
    let d = sends();
    for name in [
        "apaper_hold",
        "apaper_take",
        "apaper_spend",
        "apaper_answer",
        "apaper_read",
        "apaper_cancel_asked",
        "apaper_stopped_mid_send",
        "apaper_never_sent",
        "set_apaper_trading",
        "wpaper_hold",
        "wpaper_take",
        "wpaper_spend",
        "wpaper_answer",
        "wpaper_read",
        "wpaper_cancel_asked",
        "wpaper_stopped_mid_send",
        "set_wpaper_trading",
        "set_trading",
        "hold_sends",
        "use_client",
        "place_order",
    ] {
        assert!(d.anywhere.iter().any(|n| n == name), "{name} not derived");
    }
    for name in ["place", "cancel", "send", "preview"] {
        assert!(d.calls.iter().any(|n| n == name), "{name} not derived");
    }
}

#[test]
fn nothing_else_for_hearth_sees_alpaca_rows() {
    for (rel, text) in sources() {
        if rel.starts_with("crates/web/tests/")
            || MAY_NAME_TABLES.contains(&rel.as_str())
            || rel == HEARTH_FILE
            || rel == DOOR_FILE
            || rel == "crates/web/src/lib.rs"
        {
            continue;
        }
        if rel.to_lowercase().contains("hearth") || text.to_lowercase().contains("hearth") {
            assert_eq!(names_alpaca_trading(&text), None, "{rel}");
        }
    }
}

fn router_fault(lib: &str) -> Option<String> {
    for line in lib.lines() {
        let l = line.trim();
        if l.contains("alpaca_ticket") {
            let ok = l == "pub mod alpaca_ticket;"
                || l == "alpaca_ticket::start(&app);"
                || l.starts_with("pub alpaca: alpaca_ticket::AState")
                || l.starts_with("get(alpaca_ticket::")
                || l.starts_with("post(alpaca_ticket::")
                || l.starts_with(".post(alpaca_ticket::")
                || l.starts_with(".route(\"/api/alpaca/")
                || l.starts_with("alpaca_ticket::account_words(");
            if !ok {
                return Some(l.into());
            }
        } else if !MOUNTS_THE_EXITS.contains(&l) && names_alpaca_trading(l).is_some() {
            return Some(l.into());
        }
    }
    None
}

#[test]
fn the_router_wall_catches_a_planted_fault_anywhere_in_the_file() {
    assert_eq!(router_fault("pub mod alpaca_ticket;\nfn a() {}"), None);
    for bad in [
        "let r = app.store().apaper_take(x);",
        "\"SELECT * FROM alpaca_orders\"",
        "let n = alpaca_trading_on;",
        "use alpaca::Client;",
        "alpaca_ticket::send(&app);",
        "\"SELECT * FROM alpaca_live_orders\"",
        "let c = app.store().alive_cap();",
        "let k = vendors::AlpacaLive::from_env(&e);",
        "let l = alpaca_ticket::live_send(&app);",
        "alpaca_exits::sell_now(&app, 1, 1);",
        "alpaca_exits::exits_sell_now(&app, &h, b);",
        "post(alpaca_exits::sell_now::<P, M>),",
        "\"UPDATE alpaca_exits SET status = 'on'\"",
    ] {
        assert!(
            router_fault(&format!("fn f() {{\n{bad}\n}}")).is_some(),
            "{bad}"
        );
    }
}

#[test]
fn the_router_names_the_alpaca_module_only_to_mount_it() {
    let (_, lib) = sources()
        .into_iter()
        .find(|(r, _)| r == "crates/web/src/lib.rs")
        .unwrap();
    assert_eq!(router_fault(&lib), None);
    for (rel, text) in sources() {
        if rel.starts_with("crates/web/src/") && rel != "crates/web/src/lib.rs" {
            let ok = rel == "crates/web/src/alpaca_ticket.rs"
                || rel == EXITS_FILE
                || rel == "crates/web/src/vendors.rs"
                || rel == DOOR_FILE;
            if !ok {
                assert_eq!(names_alpaca_trading(&text), None, "{rel}");
            }
        }
    }
}

const EXITS_FILE: &str = "crates/web/src/alpaca_exits.rs";
/// The watcher and its routes, the same for every broker.
const SHARED_EXITS: &str = "crates/web/src/exits.rs";

/// The stops' watcher reads and moves its own rows. It holds, takes and sends no order of its
/// own, and turns no switch: a sale goes through the shared flow's one entry for it.
#[test]
fn the_stops_files_name_their_own_rows_and_place_nothing() {
    let files = sources();
    let code = |file: &str| {
        let (_, text) = files.iter().find(|(r, _)| r == file).unwrap();
        text.split("#[cfg(test)]").next().unwrap().to_string()
    };
    // The shared file names none at all: the test of the router's file above asks it.
    let may = [
        "apaper_by_client",
        "apaper_exit_sale",
        "apaper_exits",
        "apaper_never_sent",
        "apaper_with",
    ];
    let named: std::collections::BTreeSet<String> = walls::tokens(&code(EXITS_FILE))
        .into_iter()
        .filter(|t| t.contains("apaper_") || t.contains("alive_"))
        .collect();
    assert_eq!(named.into_iter().collect::<Vec<_>>(), may);
    for file in [EXITS_FILE, SHARED_EXITS] {
        let code = code(file);
        for bad in [
            "place",
            "place_once",
            "place_now",
            "cancel",
            "cancel_checked",
            "replace",
            "send",
        ] {
            assert!(!walls::has_call(&code, bad), "{file} calls {bad}");
        }
        // The ticket's own moves of an order, which its store hands out beside the two a read
        // of the broker makes.
        for bad in ["hold", "arm", "spend", "end", "exit_sale", "rebind_exit"] {
            assert!(!walls::has_method_call(&code, bad), "{file} calls .{bad}");
        }
        // An Option's own take() names nothing.
        let takes = |w: &[String]| w[0] == "." && w[1] == "take" && w[3] != ")";
        let t = walls::tokens(&code);
        assert!(!t.windows(4).any(takes), "{file} takes an order");
        for bad in ["engine", "NewOrder"] {
            assert!(!walls::has_member(&code, bad), "{file} names .{bad}");
        }
    }
    assert!(walls::has_ident(&code(SHARED_EXITS), "sell_for_exit"));
}

/// Only the shared flow has the entry, and only the stops' file calls it.
#[test]
fn only_the_stops_file_sells_for_an_exit() {
    let mut named: Vec<String> = sources()
        .into_iter()
        .filter(|(rel, text)| {
            rel.starts_with("crates/")
                && !rel.starts_with("crates/web/tests/")
                && rel.ends_with(".rs")
                && walls::has_ident(text, "sell_for_exit")
        })
        .map(|(rel, _)| rel)
        .collect();
    named.sort();
    assert_eq!(named, ["crates/web/src/broker.rs", SHARED_EXITS]);
}

/// Who may name the shared stops, and on which lines; the files that are the stops' own are free.
const NAMES_SHARED_EXITS: [(&str, &[&str]); 4] = [
    (
        "crates/store/src/alpaca.rs",
        &["pub use crate::exits::Book;"],
    ),
    (
        "crates/engine/src/exits.rs",
        &[
            "use store::exits::{ExitLeg, ExitPlan, ExitPrices, ExitSide, ONE, units, units_text};",
            "/// through `store::exits::average`; the average cost of shares held). `against`: what the",
            "/// `store::exits::Exits::exit_switch_name`) is its own, so no other switch's signature fits it.",
        ],
    ),
    (
        "crates/web/src/lib.rs",
        &[
            "pub(crate) exit_feeds: exits::Feeds,",
            "get(exits::exit_preset::<P, M>).post(exits::set_exit_preset::<P, M>),",
        ],
    ),
    (
        "crates/web/examples/sandbox.rs",
        &["use web::exits::Source;"],
    ),
];

/// The first path into the shared stops. The rules the engine has (`engine::exits`) are any
/// file's to use.
fn names_shared_exits(text: &str) -> Option<String> {
    let t = walls::tokens(text);
    let is = |i: usize, w: &str| t.get(i).is_some_and(|x| x == w);
    (0..t.len())
        .filter(|&i| is(i, "exits"))
        .filter(|&i| is(i + 1, "::") || (i > 0 && is(i - 1, "::")))
        .find(|&i| !(i > 1 && is(i - 1, "::") && is(i - 2, "engine")))
        .map(|i| t[i.saturating_sub(2)..(i + 3).min(t.len())].join(" "))
}

#[test]
fn only_the_brokers_with_stops_name_the_shared_stops() {
    let own = [
        "crates/store/src/exits.rs",
        "crates/store/src/alpaca_exits.rs",
        "crates/store/src/webull_exits.rs",
        SHARED_EXITS,
        EXITS_FILE,
        "crates/web/src/alpaca_ticket.rs",
        "crates/web/src/webull_exits.rs",
        "crates/web/src/webull_ticket.rs",
        "crates/web/tests/alpaca_walls.rs",
        "crates/web/tests/webull_walls.rs",
    ];
    let mut seen = 0;
    for (rel, text) in sources() {
        let stops_tests = rel.starts_with("crates/web/tests/alpaca/")
            || rel.starts_with("crates/web/tests/webull/");
        if !rel.ends_with(".rs") || own.contains(&rel.as_str()) || stops_tests {
            continue;
        }
        let lines = NAMES_SHARED_EXITS.iter().find(|(f, _)| *f == rel);
        let lines = lines.map_or(&[][..], |(_, l)| l);
        for l in lines {
            assert!(text.lines().any(|x| x.trim() == *l), "{rel} has no {l}");
            seen += 1;
        }
        let kept = text.lines().filter(|l| !lines.contains(&l.trim()));
        let kept = kept.collect::<Vec<_>>().join("\n");
        assert_eq!(names_shared_exits(&kept), None, "{rel}");
    }
    assert_eq!(seen, 7);
    for bad in [
        "crate::exits::sell_now(&h, 1, 1)",
        "use store::exits::Exits;",
        "use super::exits;",
        "web :: exits :: resume",
        "exits::stop_selling(&h, 1, 1)",
    ] {
        assert!(names_shared_exits(bad).is_some(), "missed: {bad}");
    }
    for ok in ["use engine::exits::SaleOrder;", "let exits = 1;", "a.exits"] {
        assert_eq!(names_shared_exits(ok), None, "{ok}");
    }
}

const SHARED_ROWS: &str = "crates/store/src/ticket_orders.rs";

#[test]
fn only_the_two_order_stores_reach_the_shared_rows() {
    let own = [
        SHARED_ROWS,
        "crates/store/src/alpaca.rs",
        "crates/store/src/webull.rs",
        "crates/web/tests/alpaca_walls.rs",
        "crates/web/tests/moomoo_walls.rs",
        "crates/web/tests/webull_walls.rs",
        "crates/web/tests/common/walls.rs",
    ];
    for (rel, text) in sources() {
        if rel == SHARED_ROWS {
            let text = text.to_lowercase();
            for name in ["alpaca", "apaper_", "alive_", "_trading"] {
                assert!(!text.contains(name), "{rel} names {name}");
            }
        } else if rel == "crates/store/src/lib.rs" {
            // Closed: nothing outside the store can name it.
            let named = text.lines().filter(|l| l.contains("ticket_orders"));
            assert_eq!(named.collect::<Vec<_>>(), ["mod ticket_orders;"], "{rel}");
        } else if rel.ends_with(".rs") && !own.contains(&rel.as_str()) {
            assert!(!walls::has_ident(&text, "ticket_orders"), "{rel}");
        }
    }
}

#[test]
fn ask_j_the_bots_the_alerts_and_the_scans_name_no_stop() {
    for name in [
        "apaper_exits",
        "apaper_exit_sale",
        "wpaper_exits",
        "wpaper_exit_sale",
        "exit_sell_now",
        "set_exit_switch",
        "exit_rows_json",
        "exit_last_price",
        "exits_live_on",
        "sell_now",
        "stop_selling",
        "exits_move",
        "exits_off_all",
        "exits_preview",
        "exits_remove",
        "exits_resume",
        "exits_sell_now",
        "exits_start",
        "set_exit_preset",
        "set_live_exits",
        "track_price_now",
    ] {
        assert!(
            sends().anywhere.iter().any(|n| n == name),
            "{name} not derived"
        );
    }
    let files = sources();
    let mut seen = 0;
    for (rel, text) in &files {
        let walled = OPEN_READERS.contains(&rel.as_str())
            || [
                "crates/web/src/chat.rs",
                "crates/web/src/looks.rs",
                "crates/web/src/alert_pack.rs",
                "crates/web/src/mcp_server.rs",
                FRESH_FILE,
                HEARTH_FILE,
                DOOR_FILE,
            ]
            .contains(&rel.as_str())
            || [
                "crates/claude/",
                "crates/mcp_client/",
                "crates/alerts/",
                "crates/strategies/",
                "crates/host/",
                "crates/backtest/",
            ]
            .iter()
            .any(|d| rel.starts_with(d));
        if !walled {
            continue;
        }
        seen += 1;
        for w in [
            "alpaca_exit",
            "apaper_exit",
            "webull_exit",
            "wpaper_exit",
            "sell_for_exit",
            "exit_rows",
        ] {
            assert_eq!(walls::ident_containing(text, w), None, "{rel} names {w}");
        }
        for w in [
            "/api/alpaca/exits",
            "/api/alpaca/live/exits",
            "/api/webull/exits",
            "/api/webull/live/exits",
            "exit-preset",
        ] {
            assert!(!text.contains(w), "{rel} names {w}");
        }
    }
    assert!(seen > 10, "{seen}");
}

#[test]
fn the_wall_s_own_marks_are_found() {
    assert!(names_alpaca_trading("SELECT * FROM alpaca_exits").is_some());
    assert!(names_alpaca_trading("UPDATE alpaca_exit_live SET x").is_some());
    assert!(names_alpaca_trading("crate::alpaca_exits::resume(&app, 1, 1)").is_some());
    let line = "SELECT * FROM alpaca_exits";
    assert_eq!(past_the_exits("crates/engine/src/exits.rs", line), line);
    assert!(names_alpaca_trading("x.apaper_take(r)").is_some());
    assert!(names_alpaca_trading("SELECT * FROM alpaca_orders").is_some());
    assert!(names_alpaca_trading("use alpaca::Client;").is_some());
    assert!(names_alpaca_trading("crate::alpaca_ticket::view").is_some());
    assert!(names_alpaca_trading("SELECT * FROM alpaca_live_orders").is_some());
    assert!(names_alpaca_trading("UPDATE alpaca_live_trading SET x").is_some());
    assert!(names_alpaca_trading("s.alive_cap()").is_some());
    assert!(names_alpaca_trading("vendors::AlpacaLive::from_env(&e)").is_some());
    assert!(names_alpaca_trading("alpaca::Mode::Live").is_some());
    assert!(names_alpaca_trading("self.alpaca_held()").is_some());
    assert!(names_alpaca_trading("news::alpaca::SOURCE").is_none());
    assert!(names_alpaca_trading("app.alpaca_rows_go_if_unused()").is_none());
}

#[test]
fn the_scan_reaches_every_text_format() {
    let files = sources();
    for f in FORMATS {
        assert!(
            files.iter().any(|(rel, _)| rel.ends_with(f)),
            "the scan reached no {f} file"
        );
    }
}

#[test]
fn an_exported_word_that_other_code_defines_too_is_still_refused_as_a_method_call() {
    let files = vec![
        (
            "crates/alpaca/src/lib.rs".to_string(),
            "pub fn write(&self) {}".to_string(),
        ),
        (
            "crates/web/src/other.rs".to_string(),
            "fn write(&self) {}".to_string(),
        ),
    ];
    let d = walls::derive(&files);
    assert!(d.methods.iter().any(|m| m == "write"), "{d:?}");
    for planted in [
        "let x = a.write();",
        "a\n  .write\n  ::<T>(1);",
        "a . write ( )",
    ] {
        assert_eq!(d.fault(planted), Some("write".to_string()), "{planted}");
    }
    assert_eq!(d.fault("fn write(&self) {}"), None);
    assert_eq!(d.fault("let write = 1;"), None);
}
