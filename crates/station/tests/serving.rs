use std::io::{Read as _, Write as _};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn project() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// What the installer asks after a restart.
fn check(pid: u32, port: u16) -> bool {
    Command::new(project().join("tools/serving_check.sh"))
        .args([pid.to_string(), port.to_string()])
        .stdout(Stdio::null())
        .status()
        .unwrap()
        .success()
}

#[test]
fn the_installer_asks_the_new_program_for_an_answer() {
    let me = std::process::id();
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    assert!(!check(me, port), "the port is held and nothing answers");
    std::thread::spawn(move || {
        for s in l.incoming() {
            let mut s = s.unwrap();
            let _ = s.read(&mut [0; 1024]);
            let _ =
                s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}");
        }
    });
    assert!(check(me, port));
    assert!(
        !check(1, port),
        "a left-over copy answers, not the new program"
    );

    let sh = std::fs::read_to_string(project().join("tools/install.sh")).unwrap();
    let restart = sh.find("systemctl --user restart trading-station").unwrap();
    let asked = sh
        .find("tools/serving_check.sh")
        .expect("the installer asks");
    let good = sh.rfind("echo \"install good\"").unwrap();
    assert!(restart < asked && asked < good);
    assert!(sh.contains("INSTALL NOT GOOD: the screen does not answer"));
}

/// Five failed starts in ten minutes, and systemd refuses the next one, the old program's too,
/// until its count is cleared.
#[test]
fn the_way_back_from_an_install_not_good_starts_after_failed_starts_too() {
    let sh = std::fs::read_to_string(project().join("tools/install.sh")).unwrap();
    let clear = "systemctl --user reset-failed trading-station";
    let restart = sh.find("systemctl --user restart trading-station").unwrap();
    let own = sh.find(&format!("\n  {clear} || true\n"));
    assert!(own.is_some_and(|at| at < restart), "before its own start");

    let not_good: Vec<&str> = sh.split("INSTALL NOT GOOD").skip(1).collect();
    assert_eq!(not_good.len(), 4);
    for after in not_good {
        let end = after.find("exit 3").expect("it stops there");
        assert!(after[..end].contains("way_back"), "{}", &after[..end]);
    }

    let from = sh.find("way_back() {").expect("the words of it");
    let len = sh[from..].find("\n}\n").unwrap() + 3;
    let said = |set: &str| {
        let run = format!(
            "set -euo pipefail\n{set}\n{}\nway_back",
            &sh[from..from + len]
        );
        let o = Command::new("bash").args(["-c", &run]).output().unwrap();
        assert!(o.status.success(), "{o:?}");
        String::from_utf8(o.stdout).unwrap()
    };
    for (set, old) in [
        (
            "dry=; root=/r; project=/r; was=abc123; back=/r/copy",
            "/r/copy/installed",
        ),
        (
            "dry=; root=/r; project=/r; was=abc123; back=",
            "/r/target/remote/abc123/",
        ),
    ] {
        let text = said(set);
        let at = |w: &str| text.find(w).unwrap_or_else(|| panic!("no {w}: {text}"));
        assert!(at("stop trading-station") < at(old), "{text}");
        assert!(at(old) < at(clear), "{text}");
        assert!(
            at(clear) < at("systemctl --user start trading-station"),
            "{text}"
        );
    }
    assert_eq!(said("dry=/tmp/x; root=/tmp/x; project=/r; was=; back="), "");
}
