use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use station_core::{Mode, Side};
use store::{NewOrder, Store};

fn project() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn guard(bin: &Path, root: &Path, force: bool) -> Output {
    let script = project().join("tools/outside_session_guard.sh");
    let mut c = Command::new(script);
    c.arg(bin).arg(root);
    if force {
        c.arg("--force-working");
    }
    c.output().unwrap()
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

#[test]
fn install_refuses_while_my_own_outside_session_order_may_be_working() {
    let station = PathBuf::from(env!("CARGO_BIN_EXE_station"));
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();

    let o = guard(&station, root, false);
    assert!(o.status.success(), "{}", text(&o));

    let s = Store::open(&root.join("data/station.db")).unwrap();
    let r = "me-20261208-SOFI-BUY";
    s.insert_order_in(
        &NewOrder {
            strategy: "me".into(),
            mode: Mode::Paper,
            version: "v".into(),
            order_ref: r.into(),
            parent_ref: None,
            session_day: "2026-12-08".into(),
            symbol: "SOFI".into(),
            side: Side::Buy,
            shares: 10.0,
            order_type: "LMT".into(),
            limit_price: Some(9.5),
            stop_price: None,
            est_price: 9.5,
        },
        "extended",
        "2026-12-07",
    )
    .unwrap();
    s.update_order(Mode::Paper, r, "working", Some(7), "")
        .unwrap();

    let o = guard(&station, root, false);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    assert!(
        text(&o).contains("refusing: 1 of your own orders"),
        "{}",
        text(&o)
    );
    assert!(
        text(&o).contains("  IBKR paper me-20261208-SOFI-BUY extended working"),
        "{}",
        text(&o)
    );

    let o = guard(&station, root, true);
    assert!(o.status.success(), "{}", text(&o));
    assert!(text(&o).contains("installing anyway"), "{}", text(&o));

    s.update_order(Mode::Paper, r, "cancelled", None, "")
        .unwrap();
    let o = guard(&station, root, false);
    assert!(o.status.success(), "{}", text(&o));

    let broken = root.join("broken-station");
    std::fs::write(&broken, "#!/bin/sh\necho 'no store' >&2\nexit 3\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&broken, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let o = guard(&broken, root, false);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    assert!(text(&o).contains("could not be counted"), "{}", text(&o));
    assert!(guard(&broken, root, true).status.success());
}

#[test]
fn install_runs_the_guard_at_the_start_and_right_before_the_restart() {
    let sh = std::fs::read_to_string(project().join("tools/install.sh")).unwrap();
    assert!(sh.contains("--force-working) force_working=--force-working ;;"));
    assert!(sh.contains("working_check \"at the start\""));
    let again = sh
        .find("working_check \"right before the restart\"")
        .unwrap();
    let restart = sh.find("install -m 755 \"$art/$b\"").unwrap();
    assert!(again < restart);
    assert!(!sh.contains("window_check") && !sh.contains("in_window"));
    assert!(sh.contains("--now) ;;"));
    assert!(sh.contains(
        "outside_session_guard.sh\" \"$art/station\" \"$root\" $force_working || exit 1"
    ));
}

#[test]
fn install_backs_up_for_any_migration_the_store_lacks_not_only_a_higher_one() {
    let prog = PathBuf::from(env!("CARGO_BIN_EXE_station"));
    let out = Command::new(&prog)
        .arg("schema")
        .arg("--versions")
        .env("STATION_ROOT", "/nonexistent")
        .output()
        .unwrap();
    let versions: Vec<String> = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(String::from)
        .collect();
    assert_eq!(versions.len(), store::MIGRATIONS.len());
    let mut nums: Vec<i64> = versions.iter().map(|v| v.parse().unwrap()).collect();
    nums.sort();
    let (low, high) = (
        nums[nums.len() - 2].to_string(),
        nums[nums.len() - 1].to_string(),
    );

    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("station.db");
    let make = |skip: &str| {
        let sql = "import sqlite3,sys; c=sqlite3.connect(sys.argv[1]); c.execute('drop table if exists schema_migrations'); \
             c.execute('create table schema_migrations (version integer primary key, applied_at text)'); \
             [c.execute('insert into schema_migrations values (?, 0)', (int(v),)) for v in sys.argv[3:] if v != sys.argv[2]]; c.commit()";
        let o = Command::new("python3")
            .args(["-I", "-c", sql])
            .arg(&db)
            .arg(skip)
            .args(&versions)
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", text(&o));
    };
    let pending = || {
        let o = Command::new("python3")
            .arg("-I")
            .arg(project().join("tools/pending_migrations.py"))
            .arg(&db)
            .args(&versions)
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", text(&o));
        String::from_utf8(o.stdout).unwrap().trim().to_string()
    };
    make(&low);
    assert_eq!(pending(), low);
    make("none");
    assert_eq!(pending(), "");
    make(&high);
    assert_eq!(pending(), high);

    let sh = std::fs::read_to_string(project().join("tools/install.sh")).unwrap();
    assert!(sh.contains("pending_migrations.py"));
    assert!(sh.contains("if [ -n \"$pending\" ]; then"));
    assert!(!sh.contains("if [ \"$want\" -gt \"$have\" ]"));
}

#[test]
fn an_old_alpaca_row_is_listed_as_stale_and_not_counted_while_a_recent_one_still_refuses() {
    for (book, w) in [
        (store::alpaca::Book::Paper, "paper"),
        (store::alpaca::Book::Live, "LIVE"),
    ] {
        old_and_recent(book, w);
    }
}

fn old_and_recent(book: store::alpaca::Book, w: &str) {
    let station = PathBuf::from(env!("CARGO_BIN_EXE_station"));
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let s = Store::open(&root.join("data/station.db")).unwrap();
    let add = |p: &str, c: &str, made: chrono::DateTime<chrono::Utc>| {
        s.apaper_hold(
            book,
            &store::alpaca::NewAlpacaOrder {
                preview_ref: p,
                client_order_id: c,
                symbol: "SOFI",
                side: "buy",
                order_type: "limit",
                qty: Some("10"),
                notional: None,
                limit_price: Some("9.50"),
                created_at: &store::stamp(made),
                expires_at: "2099-01-01T00:00:00.000Z",
                session: "extended",
            },
        )
        .unwrap();
        let at = store::stamp(made);
        s.apaper_arm(book, p, &at, "2099-01-01T00:00:00.000Z")
            .unwrap();
        s.apaper_take(book, p, &at).unwrap();
    };
    let now = chrono::Utc::now();
    add("p1", "jz-a-old", now - chrono::Duration::days(10));
    let o = guard(&station, root, false);
    assert!(o.status.success(), "{}", text(&o));
    assert!(
        text(&o).contains("stale: check in the broker app"),
        "{}",
        text(&o)
    );
    assert!(
        text(&o).contains(&format!("Alpaca {w} jz-a-old")),
        "{}",
        text(&o)
    );

    add("p2", "jz-a-new", now - chrono::Duration::hours(2));
    let o = guard(&station, root, false);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    assert!(
        text(&o).contains("refusing: 1 of your own orders"),
        "{}",
        text(&o)
    );
    assert!(
        text(&o).contains(&format!("Alpaca {w} jz-a-new")),
        "{}",
        text(&o)
    );
}

#[test]
fn install_refuses_when_the_program_lists_no_migrations() {
    let sh = std::fs::read_to_string(project().join("tools/install.sh")).unwrap();
    let list = sh.find("versions=$(").unwrap();
    let refuse = sh.find("listed no migrations").unwrap();
    let pending = sh.find("pending_migrations.py").unwrap();
    assert!(list < refuse && refuse < pending);
}
