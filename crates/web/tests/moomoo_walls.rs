//! The Moomoo LIVE ticket's tables, switch and limit stay in the Moomoo module: nothing else
//! names them, the shared flow and the read doors never reach them, and only Setup's routes
//! change the switch or the limit.

use std::path::{Path, PathBuf};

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

const TABLES: [&str; 3] = [
    "moomoo_live_orders",
    "moomoo_live_trading",
    "moomoo_scope_salt",
];

const MAY_NAME_TABLES: [&str; 8] = [
    "crates/store/migrations/0056_moomoo_live.sql",
    "crates/store/src/moomoo.rs",
    "crates/web/src/moomoo_trade_setup.rs",
    "crates/web/src/moomoo_ticket.rs",
    "crates/web/tests/moomoo_walls.rs",
    "crates/web/tests/broker_walls.rs",
    "crates/web/tests/moomoo.rs",
    "docs/terminal.md",
];

/// What reaches the Moomoo LIVE rows, the switch or the limit: a table, a store function or
/// row type of the module, or the module's web files.
fn names_moomoo_live(text: &str) -> Option<String> {
    for t in TABLES {
        if text.contains(t) {
            return Some(t.into());
        }
    }
    for w in [
        "mlive_",
        "MoomooOrderRow",
        "NewMoomooOrder",
        "MoomooKeptAccount",
        "moomoo_scope_salt",
        "moomoo_trade_setup",
        "moomoo_ticket",
        "moomoo_live_on",
        "moomoo_live_cap",
    ] {
        if walls::ident_containing(text, w).is_some() {
            return Some(w.into());
        }
    }
    for path in ["store::moomoo", "store :: moomoo", "/api/moomoo/live/"] {
        if text.contains(path) {
            return Some(path.into());
        }
    }
    None
}

#[test]
fn no_file_outside_the_moomoo_module_names_its_tables() {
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
            names_moomoo_live(text),
            None,
            "{what}: {rel} reaches the Moomoo LIVE rows"
        );
    }
    assert!(checked > 0, "{what}: none of {paths:?} was found");
}

#[test]
fn the_evening_run_bots_engine_and_reconcile_never_see_moomoo_rows() {
    reader(
        "the evening run, bots, engine and reconcile",
        &[
            "crates/host/",
            "crates/strategies/",
            "crates/engine/",
            "crates/broker/",
            "crates/web/src/reconcile.rs",
            "crates/store/src/reconcile.rs",
        ],
    );
}

#[test]
fn the_me_book_and_other_limits_and_order_paths_never_see_moomoo_rows() {
    reader(
        "the me book, other brokers' limits and order paths",
        &[
            "crates/store/src/options.rs",
            "crates/web/src/workspace.rs",
            "crates/web/src/ownorders.rs",
            "crates/web/src/optionbook.rs",
            "crates/web/src/live.rs",
            "crates/web/src/broker.rs",
            "crates/web/src/alpaca_ticket.rs",
            "crates/web/src/webull_ticket.rs",
            "crates/web/src/schwab_ticket.rs",
            "crates/web/src/kalshi_page.rs",
            "crates/web/src/optionlimits.rs",
            "crates/web/src/optionticket.rs",
            "crates/web/src/ticket_guard.rs",
            "crates/store/src/alpaca.rs",
            "crates/store/src/webull.rs",
            "crates/store/src/ticket_orders.rs",
            "crates/store/src/schwab.rs",
            "crates/store/src/kalshi.rs",
            "crates/kalshi/",
            "crates/schwab/",
            "crates/alpaca/",
            "crates/webull/",
        ],
    );
}

#[test]
fn the_store_s_own_file_reaches_moomoo_rows_only_through_the_guard_s_activity() {
    let (_, lib) = sources()
        .into_iter()
        .find(|(r, _)| r == "crates/store/src/lib.rs")
        .unwrap();
    assert_eq!(names_moomoo_live(&lib), None);
}

#[test]
fn askj_watches_scans_research_alerts_and_backtests_never_see_moomoo_rows() {
    reader(
        "ASKJ, watches, scans, the screener, research, alerts and the backtester",
        &[
            "crates/web/src/claude_tools.rs",
            "crates/web/src/pack.rs",
            "crates/web/src/chat.rs",
            "crates/web/src/looks.rs",
            "crates/web/src/askj_market.rs",
            "crates/web/src/schwab_tools.rs",
            "crates/web/src/watches.rs",
            "crates/web/src/scan.rs",
            "crates/web/src/screener.rs",
            "crates/web/src/research.rs",
            "crates/web/src/alert_pack.rs",
            "crates/claude/",
            "crates/mcp_client/",
            "crates/alerts/",
            "crates/backtest/",
            "crates/store/src/research.rs",
        ],
    );
}

#[test]
fn the_held_rows_door_does_not_add_moomoo() {
    let (_, held) = sources()
        .into_iter()
        .find(|(r, _)| r == "crates/web/src/held.rs")
        .unwrap();
    assert_eq!(names_moomoo_live(&held), None);
    assert!(!held.to_ascii_lowercase().contains("moomoo"), "held.rs");
}

#[test]
fn only_setup_s_routes_change_the_switch_or_the_limit_and_no_askj_tool_names_them() {
    let writers = [
        "set_mlive_trading",
        "mlive_raise_cap",
        "mlive_lower_cap",
        "MOOMOO_LIVE_TRADING_ON",
        "MOOMOO_LIVE_CAP_RAISE",
    ];
    for (rel, text) in sources() {
        if !rel.starts_with("crates/") || !rel.ends_with(".rs") || rel.contains("/tests/") {
            continue;
        }
        let code = text.split("#[cfg(test)]").next().unwrap();
        for w in writers {
            if code.contains(w) {
                assert!(
                    matches!(
                        rel.as_str(),
                        "crates/store/src/moomoo.rs"
                            | "crates/web/src/moomoo_trade_setup.rs"
                            | "crates/web/src/proof.rs"
                    ),
                    "{rel} names {w}"
                );
            }
        }
        for route in ["/api/moomoo/live/trading", "/api/moomoo/live/cap"] {
            if code.contains(route) {
                assert!(
                    matches!(
                        rel.as_str(),
                        "crates/web/src/moomoo_trade_setup.rs" | "crates/web/src/lib.rs"
                    ),
                    "{rel} names {route}"
                );
            }
        }
    }
    for (rel, text) in sources() {
        if rel.starts_with("screen/src/") {
            for route in ["/api/moomoo/live/trading", "/api/moomoo/live/cap"] {
                assert!(
                    !text.contains(route) || rel == "screen/src/moomootrade.ts",
                    "{rel} names {route}"
                );
            }
        }
    }
}

#[test]
fn the_router_names_the_moomoo_module_only_to_mount_it() {
    let (_, lib) = sources()
        .into_iter()
        .find(|(r, _)| r == "crates/web/src/lib.rs")
        .unwrap();
    for line in lib.lines() {
        if names_moomoo_live(line).is_none() {
            continue;
        }
        let l = line.trim();
        assert!(
            l == "pub mod moomoo_trade_setup;"
                || l == "moomoo_trade_setup::start(&app);"
                || l.starts_with("pub moomoo_trade: moomoo_trade_setup::TState")
                || l.starts_with("get(moomoo_trade_setup::")
                || l.starts_with("post(moomoo_trade_setup::")
                || l.starts_with(".post(moomoo_trade_setup::")
                || l.starts_with("\"/api/moomoo/live/"),
            "{l}"
        );
    }
}

#[test]
fn the_wall_s_own_marks_are_found() {
    for bad in [
        "SELECT * FROM moomoo_live_orders",
        "UPDATE moomoo_live_trading SET is_on = 1",
        "s.mlive_take_while(r, now, f, g, h)",
        "app . store ( ) . set_mlive_trading ( true )",
        "use store::moomoo::MoomooOrderRow;",
        "crate::moomoo_trade_setup::set_live_cap",
        "self.moomoo_live_cap()",
        "fetch('/api/moomoo/live/trading')",
    ] {
        assert!(names_moomoo_live(bad).is_some(), "missed: {bad}");
    }
    for ok in [
        "moomoo::news::Kind::News",
        "self.moomoo_news_on()",
        "/api/moomoo/live?symbol=AAPL",
        "self.host.moomoo_trade_key_dir()",
    ] {
        assert_eq!(names_moomoo_live(ok), None, "{ok}");
    }
}
