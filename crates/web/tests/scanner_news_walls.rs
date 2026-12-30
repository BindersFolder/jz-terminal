use std::path::{Path, PathBuf};

#[path = "common/walls.rs"]
#[allow(dead_code)]
mod walls;

const SHARED_FILTER: &str = "filter_non_screen_only";

const SCREEN_NEWS_FILES: [&str; 3] = [
    "crates/web/src/newsfeed.rs",
    "crates/web/src/scanner/panel.rs",
    "crates/web/src/scanner/service.rs",
];

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn walk_rs(d: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(d).unwrap().flatten() {
        let p = e.path();
        let name = p.file_name().unwrap().to_string_lossy().to_string();
        if p.is_dir() {
            if name != "target" && name != "tests" && !name.starts_with('.') {
                walk_rs(&p, out);
            }
        } else if name.ends_with(".rs") {
            out.push(p);
        }
    }
}

fn crate_sources() -> Vec<(String, String)> {
    let mut files = Vec::new();
    let crates_dir = repo().join("crates");
    walk_rs(&crates_dir, &mut files);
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

fn prod_code(text: &str) -> &str {
    text.split("\n#[cfg(test)]").next().unwrap_or(text)
}

fn extract_functions(code: &str) -> Vec<(String, String)> {
    let bytes = code.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'/') {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i += 2;
            continue;
        }
        if bytes[i] == b'"' {
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if bytes[i] == b'"' {
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        let prev_ident = i > 0 && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
        if !prev_ident
            && bytes.get(i..i + 2) == Some(b"fn")
            && bytes.get(i + 2).is_some_and(|c| c.is_ascii_whitespace())
        {
            let fn_start = i;
            let mut j = i + 2;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            let name_start = j;
            while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
                j += 1;
            }
            if j > name_start {
                let name = code[name_start..j].to_string();
                let mut paren_depth = 0i32;
                let mut angle_depth = 0i32;
                let mut k = j;
                let mut body_open = None;
                while k < bytes.len() {
                    let b = bytes[k];
                    if b == b'/' && bytes.get(k + 1) == Some(&b'/') {
                        while k < bytes.len() && bytes[k] != b'\n' {
                            k += 1;
                        }
                        continue;
                    }
                    match b {
                        b'(' => paren_depth += 1,
                        b')' => paren_depth -= 1,
                        b'<' if paren_depth == 0 => angle_depth += 1,
                        b'>' if paren_depth == 0 && angle_depth > 0 => {
                            if k == 0 || bytes[k - 1] != b'-' {
                                angle_depth -= 1;
                            }
                        }
                        b';' if paren_depth == 0 && angle_depth == 0 => break,
                        b'{' if paren_depth == 0 && angle_depth == 0 => {
                            body_open = Some(k);
                            break;
                        }
                        _ => {}
                    }
                    k += 1;
                }
                if let Some(open_idx) = body_open {
                    let mut depth = 0i32;
                    let mut m = open_idx;
                    while m < bytes.len() {
                        if bytes[m] == b'/' && bytes.get(m + 1) == Some(&b'/') {
                            while m < bytes.len() && bytes[m] != b'\n' {
                                m += 1;
                            }
                            continue;
                        }
                        if bytes[m] == b'/' && bytes.get(m + 1) == Some(&b'*') {
                            m += 2;
                            while m + 1 < bytes.len() && !(bytes[m] == b'*' && bytes[m + 1] == b'/')
                            {
                                m += 1;
                            }
                            m += 2;
                            continue;
                        }
                        if bytes[m] == b'"' {
                            m += 1;
                            while m < bytes.len() {
                                if bytes[m] == b'\\' {
                                    m += 2;
                                    continue;
                                }
                                if bytes[m] == b'"' {
                                    m += 1;
                                    break;
                                }
                                m += 1;
                            }
                            continue;
                        }
                        if bytes[m] == b'{' {
                            depth += 1;
                        } else if bytes[m] == b'}' {
                            depth -= 1;
                            if depth == 0 {
                                out.push((name, code[fn_start..=m].to_string()));
                                break;
                            }
                        }
                        m += 1;
                    }
                }
            }
        }
        i += 1;
    }
    out
}

fn calls_shared_filter(body: &str) -> bool {
    let t = walls::tokens(body);
    t.iter()
        .enumerate()
        .any(|(i, w)| w == SHARED_FILTER && t.get(i + 1).is_some_and(|n| n == "(" || n == "::"))
}

fn calls_store_news(body: &str) -> bool {
    let t = walls::tokens(body);
    for (i, w) in t.iter().enumerate() {
        if w != "news" || i == 0 || t[i - 1] != "." {
            continue;
        }
        if !t.get(i + 1).is_some_and(|n| n == "(" || n == "::") {
            continue;
        }
        let prev = if i >= 4 && t[i - 2] == ")" && t[i - 3] == "(" {
            t.get(i - 4).map(String::as_str)
        } else if i >= 2 {
            t.get(i - 2).map(String::as_str)
        } else {
            None
        };
        if matches!(prev, Some("store" | "st")) {
            return true;
        }
    }
    false
}

fn non_screen_wall_faults(files: &[(String, String)]) -> Vec<String> {
    let mut faults = Vec::new();
    for (rel, raw) in files {
        if !rel.starts_with("crates/") || !rel.ends_with(".rs") || rel.starts_with("crates/store/")
        {
            continue;
        }
        let code = prod_code(raw);
        let screen_file = SCREEN_NEWS_FILES.contains(&rel.as_str());
        for screen_only_call in ["news_screen", "news_sources_screen"] {
            if !screen_file && walls::has_method_call(code, screen_only_call) {
                faults.push(format!(
                    "{rel}: non-screen module calls .{screen_only_call}("
                ));
            }
        }
        for (fn_name, body) in extract_functions(code) {
            if matches!(
                (rel.as_str(), fn_name.as_str()),
                ("crates/web/src/scanner/panel.rs", "scanner_for_askj")
                    | ("crates/web/src/newsfeed.rs", "scoreboard")
            ) {
                for screen_only_call in ["news_screen", "news_sources_screen"] {
                    if walls::has_method_call(&body, screen_only_call) {
                        faults.push(format!(
                            "{rel}::{fn_name} calls screen-only .{screen_only_call}("
                        ));
                    }
                }
            }

            let is_screen_alert_route =
                rel == "crates/web/src/scanner/panel.rs" && fn_name == "list_alerts";
            if !is_screen_alert_route
                && walls::has_method_call(&body, "scanner_alerts")
                && !calls_shared_filter(&body)
            {
                faults.push(format!(
                    "{rel}::{fn_name} reads .scanner_alerts( without calling {SHARED_FILTER}"
                ));
            }

            let is_screen_scanner_keep = rel == "crates/web/src/scanner/service.rs"
                && ["keep_record", "keep_five"].contains(&fn_name.as_str());
            if is_screen_scanner_keep {
                for forbidden in [
                    "notify",
                    "send_message",
                    "add_idea",
                    "add_ticket_draft",
                    "tell_telegram",
                ] {
                    if walls::has_ident(&body, forbidden) {
                        faults.push(format!(
                            "{rel}::{fn_name} writes screen alerts and also calls .{forbidden}("
                        ));
                    }
                }
            } else if walls::has_method_call(&body, "scanner_alert_add")
                && !calls_shared_filter(&body)
            {
                faults.push(format!(
                    "{rel}::{fn_name} calls .scanner_alert_add( without calling {SHARED_FILTER}"
                ));
            }

            if calls_store_news(&body) && !calls_shared_filter(&body) {
                faults.push(format!(
                    "{rel}::{fn_name} calls Store::news( without calling {SHARED_FILTER}"
                ));
            }
        }
    }
    faults
}

fn find_fn_body(files: &[(String, String)], rel: &str, fn_name: &str) -> String {
    let (_, raw) = files
        .iter()
        .find(|(r, _)| r == rel)
        .unwrap_or_else(|| panic!("missing file {rel}"));
    extract_functions(prod_code(raw))
        .into_iter()
        .find(|(n, _)| n == fn_name)
        .map(|(_, b)| b)
        .unwrap_or_else(|| panic!("missing fn {fn_name} in {rel}"))
}

#[test]
fn every_non_screen_consumer_calls_the_shared_filter_function() {
    let files = crate_sources();
    assert!(
        files.len() > 40,
        "unexpectedly few crate files: {}",
        files.len()
    );

    for (rel, fn_name) in [
        ("crates/web/src/scanner/panel.rs", "scanner_for_askj"),
        ("crates/web/src/scanner/panel.rs", "scanner_halts"),
        ("crates/web/src/alert_pack.rs", "record_non_screen_alert"),
        ("crates/web/src/alert_pack.rs", "position_alerts_json"),
        ("crates/web/src/watches.rs", "check_news"),
        ("crates/web/src/pack.rs", "build_pack"),
        ("crates/web/src/claude_tools.rs", "run_tool"),
        ("crates/web/src/askj_studio.rs", "memory_extract_post"),
    ] {
        let body = find_fn_body(&files, rel, fn_name);
        assert!(
            calls_shared_filter(&body),
            "{rel}::{fn_name} does not call {SHARED_FILTER}"
        );
    }

    let run_tool = find_fn_body(&files, "crates/web/src/claude_tools.rs", "run_tool");
    let get_news_arm = run_tool
        .split("\"get_news\" =>")
        .nth(1)
        .and_then(|s| s.split("\"get_scanner\" =>").next())
        .expect("get_news arm");
    assert!(
        calls_shared_filter(get_news_arm),
        "claude_tools get_news arm must call {SHARED_FILTER}"
    );
    assert!(
        walls::has_method_call(get_news_arm, "news_sources")
            && walls::has_method_call(get_news_arm, "scoreboard"),
        "claude_tools get_news arm must use non-screen news_sources() and scoreboard()"
    );

    let get_scanner_arm = run_tool
        .split("\"get_scanner\" =>")
        .nth(1)
        .and_then(|s| s.split("\"get_scanner_audit\" =>").next())
        .expect("get_scanner arm");
    assert!(
        walls::has_method_call(get_scanner_arm, "scanner_for_askj"),
        "claude_tools get_scanner arm must delegate to scanner_for_askj"
    );

    let get_trade_log_arm = run_tool
        .split("\"get_trade_log\" =>")
        .nth(1)
        .and_then(|s| s.split("\"get_broker_holdings\" =>").next())
        .expect("get_trade_log arm");
    assert!(
        calls_shared_filter(get_trade_log_arm),
        "claude_tools get_trade_log arm must call {SHARED_FILTER}"
    );
    assert!(
        walls::has_ident(get_trade_log_arm, "sanitize_trade_log_row_for_non_screen"),
        "claude_tools get_trade_log arm must rebuild scan_at_entry via sanitize_trade_log_row_for_non_screen"
    );

    let get_hod_arm = run_tool
        .split("\"get_hod_events\" =>")
        .nth(1)
        .and_then(|s| s.split("\"get_replays\" =>").next())
        .expect("get_hod_events arm");
    assert!(
        walls::has_ident(get_hod_arm, "hod_alert_for_non_screen"),
        "claude_tools get_hod_events arm must drop screen-only news from each alert"
    );

    for (rel, raw) in &files {
        for (fn_name, body) in extract_functions(prod_code(raw)) {
            assert!(
                !walls::has_method_call(&body, "live_microstructure")
                    || [
                        "telemetry_get",
                        "microstructure_for_ai",
                        "wait_microstructure"
                    ]
                    .contains(&fn_name.as_str()),
                "{rel}::{fn_name} reads .live_microstructure( with screen-only news in it; use microstructure_for_ai"
            );
        }
    }
    let waited = find_fn_body(
        &files,
        "crates/web/src/microstructure.rs",
        "wait_microstructure",
    );
    assert!(
        walls::has_method_call(&waited, "without_screen_only_news"),
        "wait_microstructure answers a tool, so it must drop screen-only news"
    );

    let market_screen = find_fn_body(&files, "crates/web/src/askj_market.rs", "screen_market");
    assert!(
        walls::has_method_call(&market_screen, "scanner_for_askj"),
        "Alpaca market screens must include 5 Pillars only through scanner_for_askj"
    );
    for forbidden in ["news_screen", "news_sources_screen", "news_for_symbols"] {
        assert!(
            !walls::has_method_call(&market_screen, forbidden),
            "AskJ's market screen must not read screen-only Alpaca news"
        );
    }

    let askj = find_fn_body(
        &files,
        "crates/web/src/scanner/panel.rs",
        "scanner_for_askj",
    );
    assert!(
        walls::has_ident(&askj, "sanitize_alert_snapshot_for_non_screen"),
        "scanner_for_askj must sanitize alert snapshots for strict filtering"
    );
    let at = walls::tokens(&askj);
    let strict = at
        .iter()
        .position(|w| w == "snapshot_passes_strict_filter")
        .expect("scanner_for_askj must apply the strict alert filter");
    let args: Vec<&String> = at[strict + 1..]
        .iter()
        .take_while(|w| w.as_str() != ")")
        .collect();
    assert!(
        args.iter().any(|w| w.as_str() == "clean_snap")
            && !args.iter().any(|w| w.as_str() == "snapshot"),
        "strict filter must read the sanitized clean_snap, not the raw a.snapshot: {args:?}"
    );
    assert!(
        at.windows(5).any(|w| w[0] == "a"
            && w[1] == "."
            && w[2] == "snapshot"
            && w[3] == "="
            && w[4] == "clean_snap"),
        "scanner_for_askj must return kept alerts with the sanitized clean_snap snapshot"
    );
    let pos_alerts = find_fn_body(
        &files,
        "crates/web/src/alert_pack.rs",
        "position_alerts_json",
    );
    assert!(
        walls::has_ident(&pos_alerts, "sanitize_alert_snapshot_for_non_screen"),
        "position_alerts_json must read alert snapshots only after sanitizing them"
    );
    assert!(
        askj.matches("sanitize_scanner_row_for_non_screen").count() >= 2,
        "scanner_for_askj must sanitize both normal and reversal rows"
    );
    assert!(
        !walls::has_method_call(&askj, "ends_with"),
        "scanner_for_askj must never filter alerts or rows by display-text ends_with"
    );

    assert_eq!(non_screen_wall_faults(&files), Vec::<String>::new());
}

#[test]
fn planted_unwalled_non_screen_consumers_are_caught_by_the_static_wall() {
    for (rel, planted) in [
        (
            "crates/web/src/alert_pack.rs",
            "fn leak(&self) { let _ = self . store ( ) . scanner_alerts ( &d , &o , 20 ); }",
        ),
        (
            "crates/web/src/alert_pack.rs",
            "fn leak_add(&self, a: NewAlert) { let _ = self.store().scanner_alert_add(&a); }",
        ),
        (
            "crates/web/src/watches.rs",
            "fn leak_news(&self) { let _ = self.store().news(None, &[], None, 50); }",
        ),
        (
            "crates/web/src/pack.rs",
            "fn leak_pack(st: &Store) { let _ = st\n    .news(None, &[], None, 100); }",
        ),
        (
            "crates/web/src/claude_tools.rs",
            "fn leak_screen(&self) { let _ = self.store().news_screen(None, &[], None, 10); }",
        ),
        (
            "crates/web/src/hearth.rs",
            "fn leak_sources(&self) { let _ = self.store().news_sources_screen(); }",
        ),
        (
            "crates/web/src/scanner/panel.rs",
            "fn scanner_for_askj(&self) { let _ = self.store().news_screen(None, &[], None, 10); }",
        ),
        (
            "crates/web/src/scanner/service.rs",
            "fn keep_record(a: &App) { a.host.notify(\"leak\"); }",
        ),
        (
            "crates/web/src/scanner/service.rs",
            "fn keep_five(a: &App) { tell_telegram(a, \"leak\".into()); }",
        ),
    ] {
        let faults = non_screen_wall_faults(&[(rel.to_string(), planted.to_string())]);
        assert!(
            !faults.is_empty(),
            "static wall missed planted violation in {rel}: {planted}"
        );
    }
}

#[test]
fn the_screen_alert_keeper_cannot_reach_telegram_by_send_message() {
    let planted = "fn keep_record(a: &App) { let _ = a.host.send_message(\"leak\"); }";
    let faults = non_screen_wall_faults(&[(
        "crates/web/src/scanner/service.rs".to_string(),
        planted.to_string(),
    )]);
    assert!(
        faults.iter().any(|f| f.contains(".send_message(")),
        "{faults:?}"
    );
}
