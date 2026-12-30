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
    "webull_orders",
    "webull_trading",
    "webull_live_orders",
    "webull_live_trading",
    "webull_live_token",
    "webull_exits",
    "webull_exit_buys",
    "webull_exit_sales",
    "webull_exit_others",
    "webull_exit_plans",
    "webull_exit_live",
];

/// The one place the router names the stops: their routes, as they are mounted.
const MOUNTS_THE_EXITS: [&str; 10] = [
    "pub mod webull_exits;",
    "get(webull_exits::live_exits::<P, M>).post(webull_exits::set_live_exits::<P, M>),",
    "post(webull_exits::exits_preview::<P, M>),",
    "post(webull_exits::exits_start::<P, M>),",
    "post(webull_exits::exits_move::<P, M>),",
    "post(webull_exits::exits_sell_now::<P, M>),",
    "post(webull_exits::exits_remove::<P, M>),",
    "post(webull_exits::exits_resume::<P, M>),",
    "post(webull_exits::exits_off_all::<P, M>),",
    "\"/api/webull/live/exits\",",
];

/// Webull's first table of stops and its two modules of them share a name: these files may say
/// so, on these lines and no others.
const NAMES_THE_EXITS: [(&str, &[&str]); 4] = [
    (
        "crates/store/src/lib.rs",
        &[
            "pub mod webull_exits;",
            "(63, include_str!(\"../migrations/0063_webull_exits.sql\")),",
        ],
    ),
    ("crates/web/src/lib.rs", &MOUNTS_THE_EXITS),
    (
        "crates/web/tests/common/walls.rs",
        &[
            "| \"crates/store/src/webull_exits.rs\"",
            "| \"crates/web/src/webull_exits.rs\"",
        ],
    ),
    (
        "crates/web/tests/alpaca_walls.rs",
        &[
            "\"crates/store/src/webull_exits.rs\",",
            "\"crates/web/src/webull_exits.rs\",",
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

const MAY_NAME_TABLES: [&str; 20] = [
    "crates/store/migrations/0033_webull.sql",
    "crates/store/migrations/0037_order_sessions.sql",
    "crates/store/migrations/0042_webull_live.sql",
    "crates/store/migrations/0050_orders_ended.sql",
    "crates/store/migrations/0053_webull_quote_time.sql",
    "crates/store/migrations/0054_crypto_rows.sql",
    "crates/store/migrations/0063_webull_exits.sql",
    "crates/store/src/webull.rs",
    "crates/store/src/webull_exits.rs",
    "crates/web/src/webull_exits.rs",
    "crates/web/src/webull_ticket.rs",
    "crates/web/src/webull_market.rs",
    "crates/web/tests/broker_walls.rs",
    "crates/web/tests/webull.rs",
    "crates/web/tests/webull/exits.rs",
    "crates/web/tests/webull/routes.rs",
    "crates/web/tests/webull_live.rs",
    "crates/web/tests/webull_walls.rs",
    "screen/tests/webullticket.test.ts",
    "docs/terminal.md",
];

fn names_webull_trading(text: &str) -> Option<String> {
    names_webull_trading_except(text, &[])
}

fn names_webull_trading_except(text: &str, allowed: &[&str]) -> Option<String> {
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
        "wpaper_",
        "WebullOrderRow",
        "NewWebullOrder",
        "webull_ticket",
        "webull_market",
        "webull_held",
        "wlive_",
    ] {
        if walls::ident_containing(&text, w).is_some() {
            return Some(w.into());
        }
    }
    let krate = env!("CARGO_CRATE_NAME").trim_end_matches("_walls");
    if walls::names_crate_path(&text, krate) {
        return Some("webull::".into());
    }
    None
}

#[test]
fn no_sql_outside_the_webull_module_names_its_tables() {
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
            names_webull_trading(&past_the_exits(rel, text)),
            None,
            "{what}: {rel} reaches Webull's rows"
        );
    }
    assert!(checked > 0, "{what}: none of {paths:?} was found");
}

#[test]
fn the_evening_run_and_the_bots_never_see_webull_rows() {
    reader(
        "the evening run and bots",
        &["crates/host/", "crates/strategies/"],
    );
}

#[test]
fn the_engine_and_reconcile_never_see_webull_rows() {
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
fn the_me_book_s_money_never_sees_webull_rows() {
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
fn other_brokers_limits_and_order_paths_never_see_webull_rows() {
    let ap_ticket = ["crates/web/src/alpaca", "_ticket.rs"].concat();
    reader(
        "other brokers' limits and order paths",
        &[
            "crates/web/src/schwab_ticket.rs",
            "crates/web/src/schwab_page.rs",
            "crates/web/src/kalshi_page.rs",
            ap_ticket.as_str(),
            "crates/web/src/optionlimits.rs",
            "crates/web/src/optionticket.rs",
            "crates/web/src/optionhand.rs",
            "crates/store/src/schwab.rs",
            "crates/store/src/kalshi.rs",
            "crates/store/src/alpaca.rs",
            "crates/store/src/ticket_orders.rs",
            "crates/schwab/",
            "crates/kalshi/",
            "crates/alpaca/",
        ],
    );
}

const DOOR: &str = "held_rows";

const ACCESSOR: &str = "webull_held";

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
    if let Some(w) = names_webull_trading(text) {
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
fn askj_s_tools_and_pack_get_webull_rows_only_through_the_door() {
    open_readers(
        "ASKJ's tools and pack",
        &["crates/web/src/claude_tools.rs", "crates/web/src/pack.rs"],
    );
}

#[test]
fn askj_s_market_reader_reaches_webull_holdings_only_through_the_look_door() {
    let (_, text) = sources()
        .into_iter()
        .find(|(r, _)| r == FRESH_FILE)
        .unwrap();
    let code = text.split("#[cfg(test)]").next().unwrap();
    let krate = env!("CARGO_CRATE_NAME").trim_end_matches("_walls");
    assert_eq!(names_webull_trading_except(code, &[krate]), None);
    assert_eq!(
        sends().fault_except(code, &["alpaca_look_read", "webull_look_read"]),
        None
    );
}

#[test]
fn watches_get_webull_rows_only_through_the_door() {
    open_readers("watches", &["crates/web/src/watches.rs"]);
}

#[test]
fn scans_and_the_screener_get_webull_rows_only_through_the_door() {
    open_readers(
        "scans",
        &["crates/web/src/scan.rs", "crates/web/src/screener.rs"],
    );
}

#[test]
fn research_gets_webull_rows_only_through_the_door() {
    open_readers("research", &["crates/web/src/research.rs"]);
}

#[test]
fn still_walled_ask_j_files_never_see_webull_rows() {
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
fn still_walled_alerts_and_backtests_never_see_webull_rows() {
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
            && rel != "crates/web/src/webull_ticket.rs"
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
        .find(|(r, _)| r == "crates/web/src/webull_ticket.rs")
        .unwrap();
    let held = body_of(&text, "webull_held");
    assert!(held.contains("self.webull_shown("), "{held}");
    let shown = body_of(&text, "webull_shown");
    assert!(shown.contains("wpaper_shown("), "{shown}");
    let body = &format!("{held}\n{shown}");
    for bad in [
        "wpaper_hold",
        "wpaper_take",
        "wpaper_spend",
        "wpaper_answer",
        "wpaper_read",
        "wpaper_cancel_asked",
        "wpaper_stopped_mid_send",
        "set_wpaper_",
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
                "webull_held",
                "webull_shown",
                "wpaper_shown",
                "wpaper_recent",
                "wpaper_with",
                "wpaper_on",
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
    assert_eq!(names_webull_trading_except(code, &accessors), None);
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
        "x.wpaper_take(r)",
        "SELECT * FROM webull_orders",
        "crate::webull_ticket::send(&app)",
        "self.webull_held()",
        planted.as_str(),
        "app.store().set_wpaper_trading(on)",
        "app . store ( ) . set_wpaper_trading ( on )",
        "app\n    .store()\n    .set_wpaper_trading::<bool>(on)",
        "crate :: webull :: Client :: new ( k )",
        "self.webull_held ()",
        "use crate::store::Store as S; S::wpaper_hold(&s, o)",
        "fn rows(a: &App) -> Vec<Row> { a.store().wpaper_recent(30).unwrap() }\nfn g(a: &App) { rows(a); }",
        "fn go(a: &App) { a.engine . send ( o ) }",
        "let f = webull_ticket :: send;",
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
fn nothing_else_for_hearth_sees_webull_rows() {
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
            assert_eq!(names_webull_trading(&text), None, "{rel}");
        }
    }
}

fn router_fault(lib: &str) -> Option<String> {
    for line in lib.lines() {
        if names_webull_trading(line).is_none() {
            continue;
        }
        let l = line.trim();
        let ok = l == "pub mod webull_ticket;"
            || MOUNTS_THE_EXITS.contains(&l)
            || l == "pub mod webull_market;"
            || l == "webull_ticket::start(&app);"
            || l.starts_with("pub webull: webull_ticket::WState")
            || l.starts_with("get(webull_ticket::")
            || l.starts_with("get(webull_market::")
            || l.starts_with("post(webull_ticket::")
            || l.starts_with("post(webull_market::")
            || l.starts_with(".post(webull_ticket::")
            || l.starts_with(".route(\"/api/webull/")
            || l.starts_with("\"webull_last_day\": webull_market::last_day(&app),");
        if !ok {
            return Some(l.into());
        }
    }
    None
}

#[test]
fn the_router_wall_catches_a_planted_fault_anywhere_in_the_file() {
    assert_eq!(router_fault("pub mod webull_ticket;\nfn a() {}"), None);
    for bad in [
        "let r = app.store().wpaper_take(x);",
        "\"SELECT * FROM webull_orders\"",
        "use webull::Client;",
        "webull_ticket::send(&app);",
        "webull_exits::sell_now(&app, 1, 1);",
        "webull_exits::exits_sell_now(&app, &h, b);",
        "post(webull_exits::sell_now::<P, M>),",
        "\"UPDATE webull_exits SET status = 'on'\"",
    ] {
        assert!(
            router_fault(&format!("fn f() {{\n{bad}\n}}")).is_some(),
            "{bad}"
        );
    }
}

#[test]
fn the_router_names_the_webull_module_only_to_mount_it() {
    let (_, lib) = sources()
        .into_iter()
        .find(|(r, _)| r == "crates/web/src/lib.rs")
        .unwrap();
    assert_eq!(router_fault(&lib), None);
    for (rel, text) in sources() {
        if rel.starts_with("crates/web/src/") && rel != "crates/web/src/lib.rs" {
            let ok = rel == "crates/web/src/webull_ticket.rs"
                || rel == EXITS_FILE
                || rel == "crates/web/src/webull_market.rs"
                || rel == "crates/web/src/vendors.rs"
                || rel == FRESH_FILE
                || rel == DOOR_FILE;
            let text = if rel == "crates/web/src/data_budget.rs" {
                text.replace("webull::data_budget()", "")
                    .replace("webull::DATA_PER_MINUTE", "")
            } else {
                text
            };
            if !ok {
                assert_eq!(names_webull_trading(&text), None, "{rel}");
            }
        }
    }
}

const EXITS_FILE: &str = "crates/web/src/webull_exits.rs";

/// Who may reach this file is held in alpaca_walls.rs.
#[test]
fn the_rows_shared_with_alpaca_name_nothing_of_webull() {
    let file = repo().join("crates/store/src/ticket_orders.rs");
    let text = std::fs::read_to_string(file).unwrap().to_lowercase();
    for name in ["webull_", "wpaper_", "wlive_"] {
        assert!(!text.contains(name), "{name}");
    }
}

/// Webull's half of the stops, as `alpaca_walls` has it for Alpaca's: it reads and moves its own
/// rows, places nothing and turns no switch.
#[test]
fn the_stops_file_names_its_own_rows_and_places_nothing() {
    let (_, text) = sources()
        .into_iter()
        .find(|(r, _)| r == EXITS_FILE)
        .unwrap();
    let code = text.split("#[cfg(test)]").next().unwrap();
    let named: std::collections::BTreeSet<String> = walls::tokens(code)
        .into_iter()
        .filter(|t| t.contains("wpaper_") || t.contains("wlive_"))
        .collect();
    assert_eq!(
        named.into_iter().collect::<Vec<_>>(),
        [
            "wpaper_by_client",
            "wpaper_exit_sale",
            "wpaper_exits",
            "wpaper_never_sent",
            "wpaper_row",
            "wpaper_with",
        ]
    );
    for bad in [
        "place",
        "place_once",
        "place_now",
        "cancel",
        "cancel_checked",
        "replace",
        "send",
    ] {
        assert!(!walls::has_call(code, bad), "it calls {bad}");
    }
    for bad in [
        "hold",
        "arm",
        "spend",
        "end",
        "exit_sale",
        "rebind_exit",
        "take",
    ] {
        assert!(!walls::has_method_call(code, bad), "it calls .{bad}");
    }
    for bad in ["engine", "NewOrder"] {
        assert!(!walls::has_member(code, bad), "it names .{bad}");
    }
}

#[test]
fn the_wall_s_own_marks_are_found() {
    assert!(names_webull_trading("SELECT * FROM webull_exits").is_some());
    assert!(names_webull_trading("UPDATE webull_exit_live SET x").is_some());
    assert!(names_webull_trading("crate::webull_exits::house(&app)").is_some());
    let line = "SELECT * FROM webull_exits";
    assert_eq!(past_the_exits("crates/web/src/lib.rs", line), line);
    assert!(names_webull_trading("x.wpaper_take(r)").is_some());
    assert!(names_webull_trading("SELECT * FROM webull_orders").is_some());
    assert!(names_webull_trading("SELECT * FROM webull_trading").is_some());
    assert!(names_webull_trading("use webull::Client;").is_some());
    assert!(names_webull_trading("crate::webull_ticket::view").is_some());
    assert!(names_webull_trading("self.webull_held()").is_some());
    assert!(names_webull_trading("SELECT * FROM webull_live_orders").is_some());
    assert!(names_webull_trading("SELECT 1 FROM webull_live_token").is_some());
    assert!(names_webull_trading("s.wlive_cap()").is_some());
    assert!(names_webull_trading("crate::webull_market::access_json").is_some());
    assert!(names_webull_trading("crate::vendors::WEBULL_VENDOR").is_none());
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
