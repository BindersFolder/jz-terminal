use std::path::{Path, PathBuf};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn only_the_shared_flow_calls_broker_place() {
    let root = repo().join("crates/web/src");
    let mut callers = vec![];
    for entry in std::fs::read_dir(&root).unwrap().flatten() {
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("rs") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        if text.contains("Broker::place") {
            callers.push(path.file_name().unwrap().to_string_lossy().to_string());
        }
    }
    assert_eq!(callers, ["broker.rs"]);

    let shared = std::fs::read_to_string(root.join("broker.rs")).unwrap();
    for forbidden in ["apaper_", "wpaper_", "mlive_"] {
        assert!(!shared.contains(forbidden), "shared flow names {forbidden}");
    }
    for table in [
        "alpaca_orders",
        "alpaca_live_orders",
        "webull_orders",
        "webull_live_orders",
        "moomoo_live_orders",
        "moomoo_live_trading",
        "moomoo_scope_salt",
    ] {
        assert!(!shared.contains(table), "shared flow names {table}");
    }
    assert!(
        !shared.to_ascii_lowercase().contains("moomoo_"),
        "shared flow names a moomoo_ table or module"
    );
}
