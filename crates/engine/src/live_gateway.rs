use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use chrono::{DateTime, NaiveTime, Utc};

use crate::calendar;

pub const CONTAINER: &str = "ib-gateway-live";
pub const COMPOSE: &str = "gateway/docker-compose.live.yml";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Container {
    Absent,
    Running,
    Stopped,
}

pub trait Control: Send + Sync {
    fn state(&self) -> Result<Container>;
    fn start(&self) -> Result<()>;
    fn stop(&self) -> Result<()>;
}

pub struct Docker {
    pub root: PathBuf,
    pub bin: PathBuf,
}

pub const ASK_LIMIT: Duration = Duration::from_secs(10);
pub const STOP_LIMIT: Duration = Duration::from_secs(40);
const RM_LIMIT: Duration = Duration::from_secs(20);
pub const START_LIMIT: Duration = Duration::from_secs(150);

pub fn run_bounded(cmd: &mut Command, limit: Duration) -> Result<Output> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn()?;
    let start = Instant::now();
    loop {
        if child.try_wait()?.is_some() {
            return Ok(child.wait_with_output()?);
        }
        if start.elapsed() >= limit {
            let _ = child.kill();
            let _ = child.wait();
            bail!("no answer in {} s", limit.as_secs_f64());
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn docker_within(bin: &Path, args: &[&str], limit: Duration) -> Result<String> {
    let mut cmd = Command::new(bin);
    cmd.args(args);
    let out =
        run_bounded(&mut cmd, limit).with_context(|| format!("running docker {}", args[0]))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let first: String = err.lines().next().unwrap_or("").chars().take(160).collect();
        bail!("docker {} failed: {first}", args[0]);
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

impl Control for Docker {
    fn state(&self) -> Result<Container> {
        let states = docker_within(
            &self.bin,
            &[
                "ps",
                "-a",
                "--filter",
                &format!("name=^{CONTAINER}$"),
                "--format",
                "{{.State}}",
            ],
            ASK_LIMIT,
        )?;
        Ok(match states.lines().next().map(str::trim) {
            None | Some("") => Container::Absent,
            Some("running") | Some("restarting") | Some("paused") => Container::Running,
            Some(_) => Container::Stopped,
        })
    }
    fn start(&self) -> Result<()> {
        if !station_core::live_login::is_set(&self.root) {
            bail!("no live login is kept; type it on the live setup form");
        }
        station_core::live_login::settings_dir(&self.root)?;
        let bad: Vec<String> = station_core::live_login::preflight(&self.root)
            .into_iter()
            .filter(|l| !l.0)
            .map(|l| l.1)
            .collect();
        if !bad.is_empty() {
            bail!("the live start's check: {}", bad.join("; "));
        }
        let compose = self.root.join(COMPOSE);
        docker_within(
            &self.bin,
            &[
                "compose",
                "-f",
                &compose.to_string_lossy(),
                "up",
                "-d",
                "--force-recreate",
            ],
            START_LIMIT,
        )?;
        Ok(())
    }
    fn stop(&self) -> Result<()> {
        let gone = |r: Result<String>| match r {
            Err(e) if format!("{e:#}").contains("No such container") => Ok(()),
            other => other.map(|_| ()),
        };
        let stopped = gone(docker_within(&self.bin, &["stop", CONTAINER], STOP_LIMIT));
        match gone(docker_within(
            &self.bin,
            &["rm", "-f", "-v", CONTAINER],
            RM_LIMIT,
        )) {
            Ok(()) => Ok(()),
            Err(e) => match stopped {
                Ok(()) => Err(e),
                Err(s) => Err(e.context(format!("{s:#}"))),
            },
        }
    }
}

pub fn removal_path(root: &Path) -> PathBuf {
    root.join("logs/live/removal_pending")
}

pub fn removal_pending(root: &Path) -> bool {
    removal_path(root).exists()
}

pub fn set_removal_pending(root: &Path, pending: bool) {
    let p = removal_path(root);
    if pending {
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(&p, "");
    } else {
        let _ = std::fs::remove_file(&p);
    }
}

pub fn state_path(root: &Path) -> PathBuf {
    root.join("logs/live/gateway_state")
}

pub fn state(root: &Path) -> Option<(String, String)> {
    let t = std::fs::read_to_string(state_path(root)).ok()?;
    let line = t.lines().next()?.to_string();
    let (w, rest) = line.split_once(' ').unwrap_or((&line, ""));
    Some((w.to_string(), rest.to_string()))
}

pub fn write_state(root: &Path, word: &str, detail: &str) -> Result<()> {
    let p = state_path(root);
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    let detail: String = detail.replace('\n', " ").chars().take(200).collect();
    std::fs::write(
        &p,
        format!(
            "{word} {} {detail}\n",
            Utc::now().format("%Y-%m-%dT%H:%M:%SZ")
        ),
    )?;
    Ok(())
}

pub fn may_start(root: &Path) -> Result<(), String> {
    match state(root) {
        Some((w, rest)) if w == "failed" || w == "started" => Err(format!(
            "the last live login did not finish well ({w} {rest}); it is not tried again by itself: press \"Allow live login\" on Strategies"
        )),
        _ => Ok(()),
    }
}

fn hm(h: u32, m: u32) -> NaiveTime {
    NaiveTime::from_hms_opt(h, m, 0).expect("time")
}

pub fn stretch(now: DateTime<Utc>) -> Option<String> {
    let (d, t) = calendar::ny(now);
    if !calendar::is_trading_day(d) {
        return None;
    }
    let close = calendar::close_time(d);
    if t >= hm(8, 20) && t < hm(12, 0) {
        return Some(format!("morning_check:{d}"));
    }
    if t >= close + chrono::Duration::minutes(15) && t < hm(23, 30) {
        return Some(format!("evening:{d}"));
    }
    None
}

pub fn stretch_start(now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let (d, t) = calendar::ny(now);
    stretch(now)?;
    if t < hm(12, 0) {
        Some(calendar::ny_time(d, 8, 20))
    } else {
        let close = calendar::close_time(d) + chrono::Duration::minutes(15);
        Some(calendar::ny_time(
            d,
            chrono::Timelike::hour(&close),
            chrono::Timelike::minute(&close),
        ))
    }
}

pub fn window(now: DateTime<Utc>) -> bool {
    stretch(now).is_some()
}

pub fn release_path(root: &Path) -> PathBuf {
    root.join("logs/live/released")
}

pub fn set_released(root: &Path) -> Result<()> {
    let p = release_path(root);
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(&p, format!("{}\n", Utc::now().format("%Y-%m-%dT%H:%M:%SZ")))?;
    Ok(())
}

pub fn released(root: &Path) -> bool {
    release_path(root).exists()
}

pub fn clear_released(root: &Path) {
    let _ = std::fs::remove_file(release_path(root));
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    #[test]
    fn a_slow_command_is_cut_off_at_its_limit() {
        let t = Instant::now();
        let e =
            run_bounded(Command::new("sleep").arg("30"), Duration::from_millis(300)).unwrap_err();
        assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());
        assert!(format!("{e:#}").contains("no answer in"), "{e:#}");
        let out = run_bounded(
            Command::new("echo").arg("ib-gateway-live"),
            Duration::from_secs(5),
        )
        .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            "ib-gateway-live"
        );
    }

    fn runnable(bin: &Path) {
        for _ in 0..1000 {
            match Command::new(bin).arg("ready").output() {
                Err(e) if e.raw_os_error() == Some(26) => {
                    std::thread::sleep(Duration::from_millis(10))
                }
                _ => return,
            }
        }
        panic!("{} never ran", bin.display());
    }

    #[test]
    fn the_live_container_is_removed_even_when_its_stop_fails() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("asked");
        let bin = dir.path().join("stand-in");
        std::fs::write(
            &bin,
            format!(
                "#!/bin/sh\necho \"$@\" >> '{}'\ncase \"$1\" in\n  stop) echo 'Error: timed out' >&2; exit 1 ;;\n  ps) [ -e '{}/slow' ] && sleep 30; echo exited ;;\nesac\nexit 0\n",
                log.display(),
                dir.path().display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        runnable(&bin);
        std::fs::remove_file(&log).unwrap();
        let d = Docker {
            root: dir.path().to_path_buf(),
            bin: bin.clone(),
        };
        d.stop().unwrap();
        let asked = std::fs::read_to_string(&log).unwrap();
        assert_eq!(
            asked, "stop ib-gateway-live\nrm -f -v ib-gateway-live\n",
            "{asked}"
        );
        assert_eq!(d.state().unwrap(), Container::Stopped);
        let asked = std::fs::read_to_string(&log).unwrap();
        assert!(
            asked.ends_with("ps -a --filter name=^ib-gateway-live$ --format {{.State}}\n"),
            "{asked}"
        );
        std::fs::write(&bin, "#!/bin/sh\necho 'Error: daemon down' >&2\nexit 1\n").unwrap();
        runnable(&bin);
        let e = d.stop().unwrap_err();
        assert!(format!("{e:#}").contains("docker rm failed"), "{e:#}");
        assert!(format!("{e:#}").contains("docker stop failed"), "{e:#}");
        std::fs::write(
            &bin,
            format!(
                "#!/bin/sh\n[ -e '{}/slow' ] && sleep 120\necho running\n",
                dir.path().display()
            ),
        )
        .unwrap();
        runnable(&bin);
        std::fs::write(dir.path().join("slow"), "").unwrap();
        let t = Instant::now();
        let e = d.state().unwrap_err();
        assert!(format!("{e:#}").contains("no answer in"), "{e:#}");
        assert!(t.elapsed() < Duration::from_secs(100), "{:?}", t.elapsed());
    }

    #[test]
    fn the_live_windows_are_the_runs_and_the_open() {
        let mon = NaiveDate::from_ymd_opt(2026, 11, 30).unwrap();
        let sat = NaiveDate::from_ymd_opt(2026, 11, 28).unwrap();
        let at = |d, h, m| calendar::ny_time(d, h, m);
        assert!(!window(at(mon, 8, 19)));
        assert!(window(at(mon, 8, 20)));
        assert_eq!(
            stretch(at(mon, 8, 20)).as_deref(),
            Some("morning_check:2026-11-30")
        );
        assert!(window(at(mon, 11, 59)));
        assert!(!window(at(mon, 12, 0)));
        assert!(!window(at(mon, 16, 14)));
        assert_eq!(
            stretch(at(mon, 16, 20)).as_deref(),
            Some("evening:2026-11-30")
        );
        assert!(window(at(mon, 21, 0)));
        assert!(!window(at(mon, 23, 30)));
        assert!(!window(at(sat, 9, 0)));
        assert_eq!(stretch_start(at(mon, 9, 50)), Some(at(mon, 8, 20)));
        assert_eq!(stretch_start(at(mon, 16, 40)), Some(at(mon, 16, 15)));
        let fri = NaiveDate::from_ymd_opt(2026, 11, 27).unwrap();
        assert_eq!(stretch_start(at(fri, 13, 30)), Some(at(fri, 13, 15)));
        assert_eq!(stretch_start(at(mon, 14, 0)), None);
    }

    #[test]
    fn the_release_mark_is_a_file_until_cleared() {
        let d = std::env::temp_dir().join(format!("ts-live-rel-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        assert!(!released(&d));
        set_released(&d).unwrap();
        assert!(released(&d));
        clear_released(&d);
        assert!(!released(&d));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_failed_login_is_never_started_again_by_itself() {
        let d = std::env::temp_dir().join(format!("ts-live-gw-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        assert!(may_start(&d).is_ok());
        write_state(&d, "failed", "login refused").unwrap();
        assert!(may_start(&d).is_err());
        write_state(&d, "started", "").unwrap();
        assert!(may_start(&d).is_err(), "a start that never finished");
        write_state(&d, "cleared", "by Jeszie on the screen").unwrap();
        assert!(may_start(&d).is_ok());
        write_state(&d, "released", "").unwrap();
        assert!(may_start(&d).is_ok());
        let _ = std::fs::remove_dir_all(&d);
    }
}
