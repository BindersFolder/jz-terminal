use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use alerts::{Messenger, Telegram};
use anyhow::{Context, Result, bail};
use broker::LinkConfig;
use station_core::{Mode, Settings};

const CONTAINER: &str = "ib-gateway-paper";
const LOGIN_WAIT: Duration = Duration::from_secs(300);

#[derive(Debug, PartialEq, Eq)]
enum Decision {
    NotATradingDay,
    AlreadyRunning,
    Refuse(String),
    Start,
}

fn decide(trading_day: bool, running: bool, state: Option<&str>) -> Decision {
    if !trading_day {
        return Decision::NotATradingDay;
    }
    if running {
        return Decision::AlreadyRunning;
    }
    match state.map(|s| s.split_whitespace().next().unwrap_or("")) {
        None | Some("ok") | Some("cleared") => Decision::Start,
        Some(_) => Decision::Refuse(state.unwrap_or_default().to_string()),
    }
}

fn state_path(root: &Path) -> PathBuf {
    root.join("logs/paper/gateway_state")
}

fn write_state(root: &Path, word: &str, detail: &str) -> Result<()> {
    let p = state_path(root);
    std::fs::create_dir_all(p.parent().unwrap())?;
    std::fs::write(
        &p,
        format!(
            "{word} {} {detail}\n",
            chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ")
        ),
    )?;
    Ok(())
}

fn docker(args: &[&str]) -> Result<String> {
    let out = Command::new("docker")
        .args(args)
        .output()
        .with_context(|| format!("running docker {}", args[0]))?;
    if !out.status.success() {
        bail!(
            "docker {} failed: {}",
            args[0],
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn running() -> Result<bool> {
    let names = docker(&[
        "ps",
        "--filter",
        &format!("name=^{CONTAINER}$"),
        "--format",
        "{{.Names}}",
    ])?;
    Ok(names.lines().any(|l| l == CONTAINER))
}

fn exists() -> Result<bool> {
    let names = docker(&[
        "ps",
        "-a",
        "--filter",
        &format!("name=^{CONTAINER}$"),
        "--format",
        "{{.Names}}",
    ])?;
    Ok(names.lines().any(|l| l == CONTAINER))
}

fn tell(settings: &Settings, text: &str) {
    println!("{text}");
    match Telegram::from_env(&settings.env) {
        Some(t) => {
            if let Err(e) = t.send(text) {
                eprintln!("alert not sent: {e}");
            }
        }
        None => eprintln!("alert not sent: Telegram is not set up"),
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let root = std::env::current_dir()?;
    let arg = std::env::args().nth(1).unwrap_or_default();
    if arg == "--clear" {
        write_state(&root, "cleared", "by hand")?;
        println!("cleared: the next trading morning starts the Gateway");
        return Ok(());
    }
    let dry = arg == "--dry-run";
    let settings = Settings::load(&root)?;
    let (today, _) = engine::calendar::ny(chrono::Utc::now());
    let state = std::fs::read_to_string(state_path(&root)).ok();
    let state_line = state.as_deref().and_then(|s| s.lines().next());
    let decision = decide(
        engine::calendar::is_trading_day(today),
        running()?,
        state_line,
    );
    println!("{today}: {decision:?}");
    match decision {
        Decision::NotATradingDay | Decision::AlreadyRunning => return Ok(()),
        Decision::Refuse(s) => {
            if !dry {
                tell(
                    &settings,
                    &format!(
                        "Paper Gateway not started: the last login did not succeed ({s}). Check the login, then run installed/gateway_daily --clear in the trading-station folder."
                    ),
                );
            }
            std::process::exit(2);
        }
        Decision::Start if dry => {
            println!("dry run: would start {CONTAINER}");
            return Ok(());
        }
        Decision::Start => {}
    }

    write_state(&root, "started", "")?;
    if exists()? {
        docker(&["start", CONTAINER])?;
    } else {
        let compose = root.join("gateway/docker-compose.yml");
        docker(&["compose", "-f", &compose.to_string_lossy(), "up", "-d"])?;
    }

    // Wait for the API to answer on a paper account. A client id of its own,
    // so it never clashes with the engine's.
    let mut cfg = LinkConfig::from_env(&settings.env, Mode::Paper);
    cfg.client_id += engine::GATEWAY_STARTER_OFFSET;
    cfg.request_timeout = Duration::from_secs(10);
    let link = engine::start_link(cfg);
    let deadline = tokio::time::Instant::now() + LOGIN_WAIT;
    let mut last = String::new();
    while tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_secs(10)).await;
        if !running()? {
            last = "the Gateway exited during login".into();
            break;
        }
        match link.broker.account().await {
            Ok(a) => {
                write_state(&root, "ok", &station_core::live::mask(&a))?;
                println!("logged in: {} (paper)", station_core::live::mask(&a));
                return Ok(());
            }
            Err(e) => last = e.to_string(),
        }
    }
    if running()? {
        let _ = docker(&["stop", CONTAINER]);
    }
    write_state(&root, "failed", &last.replace('\n', " "))?;
    tell(
        &settings,
        &format!(
            "Paper Gateway login failed ({last}). Stopped; it will not be tried again until you run installed/gateway_daily --clear."
        ),
    );
    std::process::exit(1);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_only_on_a_trading_day_when_stopped_and_the_last_login_was_good() {
        assert_eq!(decide(true, false, None), Decision::Start);
        assert_eq!(
            decide(true, false, Some("ok 2026-11-27T13:00:00Z DU…520")),
            Decision::Start
        );
        assert_eq!(
            decide(true, false, Some("cleared 2026-11-27T13:00:00Z by hand")),
            Decision::Start
        );
        assert_eq!(decide(false, false, None), Decision::NotATradingDay);
        assert_eq!(
            decide(true, true, Some("failed x")),
            Decision::AlreadyRunning
        );
    }

    #[test]
    fn a_failed_or_unfinished_login_is_never_repeated() {
        assert!(matches!(
            decide(true, false, Some("failed 2026-11-27T13:05:00Z timed out")),
            Decision::Refuse(_)
        ));
        assert!(matches!(
            decide(true, false, Some("started 2026-11-27T13:00:00Z")),
            Decision::Refuse(_)
        ));
        assert!(matches!(
            decide(true, false, Some("garbage")),
            Decision::Refuse(_)
        ));
    }
}
