fn fn_slice<'a>(src: &'a str, needle: &str) -> &'a str {
    let start = src
        .find(needle)
        .unwrap_or_else(|| panic!("missing function {needle}"));
    let body = src[start..]
        .find(") -> ")
        .and_then(|r| src[start + r..].find('{').map(|b| start + r + b))
        .unwrap_or_else(|| panic!("missing body for {needle}"));
    let bytes = src.as_bytes();
    let mut i = body;
    let mut depth = 0usize;
    let mut in_str = false;
    let mut esc = false;
    while i < bytes.len() {
        let ch = bytes[i] as char;
        if in_str {
            if esc {
                esc = false;
            } else if ch == '\\' {
                esc = true;
            } else if ch == '"' {
                in_str = false;
            }
        } else if ch == '"' {
            in_str = true;
        } else if ch == '{' {
            depth += 1;
        } else if ch == '}' {
            depth -= 1;
            if depth == 0 {
                return &src[start..=i];
            }
        }
        i += 1;
    }
    panic!("unclosed function {needle}");
}

#[test]
fn replay_uses_only_the_local_history_and_market_data() {
    let api = include_str!("../src/replays.rs");
    let history = include_str!("../src/replay_history.rs");
    let store = include_str!("../../store/src/replays.rs");
    let page = include_str!("../../../screen/src/pages/replay.ts");
    let engine = include_str!("../../../screen/src/replay/engine.ts");
    let capture = include_str!("../../../screen/src/replay/capture.ts");
    let shell_ts = include_str!("../../../screen/src/replay/shell.ts");
    let panel = include_str!("../../../screen/src/replay/history.ts");
    let common_bad = [
        "preview_ref",
        "client_order_id",
        "account_key",
        "Keys",
        ".env",
        "/api/ticket",
        "/send",
        "/preview",
        "/cancel",
        "place_order",
        "modify_order",
        "cancel_order",
        "preview_order",
        "reqwest",
        "process::Command",
    ];
    for code in [api, history, store, page, engine, capture, panel, shell_ts] {
        assert!(!code.contains("account_id"), "account_id");
        for bad in common_bad {
            assert!(!code.contains(bad), "{bad}");
        }
    }
    let helpers = [
        (
            "alpaca_replay_executions",
            include_str!("../src/alpaca_ticket.rs"),
            false,
        ),
        (
            "webull_replay_executions",
            include_str!("../src/webull_ticket.rs"),
            true,
        ),
        (
            "schwab_replay_executions",
            include_str!("../src/schwab_ticket.rs"),
            false,
        ),
        ("replay_news_ids", include_str!("../src/newsfeed.rs"), false),
        (
            "replay_news_by_ids",
            include_str!("../src/newsfeed.rs"),
            false,
        ),
    ];
    for (name, src, masked_account) in helpers {
        let slice = fn_slice(src, &format!("fn {name}("));
        for bad in common_bad {
            assert!(!slice.contains(bad), "{name} contains {bad}");
        }
        if masked_account {
            assert!(
                slice.contains("masked(&r.account_id)"),
                "{name} must mask account_id"
            );
        } else {
            assert!(!slice.contains("account_id"), "{name} contains account_id");
        }
    }
    let main_ts = include_str!("../../../screen/src/main.ts");
    let leftorder_ts = include_str!("../../../screen/src/leftorder.ts");
    assert!(shell_ts.contains("Replay is read-only: leave Replay to cancel orders."));
    assert!(shell_ts.contains("isReplayInitialSafe"));
    assert!(shell_ts.contains("mountSafeSlots"));
    assert!(main_ts.contains("replayCancelRefusal(pageFor(location.pathname).path)"));
    assert!(main_ts.contains("isReplay ? null : cancels"));
    assert!(main_ts.contains("clear(cancels);"));
    assert!(main_ts.contains("mountSafeSlots(chipsSlot, moneySlot, initialSafe)"));
    assert_eq!(main_ts.matches("leftOrders()").count(), 2);
    assert!(main_ts.contains("detachSafe?.();"));
    assert_eq!(main_ts.matches("newsTickerStrip()").count(), 1);
    assert!(main_ts.contains("if (key === \"news\") row.after(newsTickerStrip());"));
    assert!(
        main_ts.contains("const live = page.path !== \"/replay\";\n  if (!live) restDrawer();")
    );
    assert!(main_ts.contains("...(live ? drawerButtons(showSymbol) : [])"));
    assert!(main_ts.contains("if (live) keepDrawer();"));
    assert!(leftorder_ts.contains("station:stream-safe"));
    assert!(leftorder_ts.contains("Pending order notice hidden in Stream-Safe mode."));
    assert_eq!(api.matches("app.require(&headers)?").count(), 9);
    assert_eq!(history.matches("app.require(&headers)?").count(), 2);
    for statement in include_str!("../../store/migrations/0057_replays.sql")
        .split(';')
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        assert!(
            statement.starts_with("CREATE TABLE IF NOT EXISTS replay")
                || statement.starts_with("CREATE INDEX IF NOT EXISTS replay")
        );
    }
}
