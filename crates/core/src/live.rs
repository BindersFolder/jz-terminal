use std::path::Path;

use crate::settings::Mode;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveSwitch {
    pub mode: Mode,
    pub mismatch: Option<String>,
}

pub fn is_live_id(id: &str) -> bool {
    id.starts_with('U') && !id.starts_with("DU")
}

pub fn is_paper_id(id: &str) -> bool {
    id.starts_with("DU")
}

pub fn mask(id: &str) -> String {
    let n = id.chars().count();
    if n <= 5 {
        return "…".repeat(n.min(1));
    }
    let head: String = id.chars().take(2).collect();
    let tail: String = id.chars().skip(n - 3).collect();
    format!("{head}…{tail}")
}

pub fn read_live_file(root: &Path) -> Option<String> {
    let text = std::fs::read_to_string(root.join("LIVE")).ok()?;
    Some(text.lines().next().unwrap_or("").trim().to_string())
}

pub fn account_fits(
    mode: Mode,
    account: &str,
    env_paper: Option<&str>,
    live_pin: Option<&str>,
) -> Result<(), String> {
    match mode {
        Mode::Paper => {
            if !is_paper_id(account) {
                return Err(format!(
                    "connected account {} is not a paper account (DU…) but the mode is paper",
                    mask(account)
                ));
            }
            if let Some(p) = env_paper.filter(|p| !p.is_empty())
                && p != account
            {
                return Err(format!(
                    "connected account {} is not IBKR_PAPER_ACCOUNT {}",
                    mask(account),
                    mask(p)
                ));
            }
            Ok(())
        }
        Mode::Live => {
            if !is_live_id(account) {
                return Err(format!(
                    "connected account {} is not a live account (U…) but the mode is live",
                    mask(account)
                ));
            }
            match live_pin.filter(|l| !l.is_empty()) {
                Some(l) if l != account => Err(format!(
                    "connected account {} is not {}, the live account first seen",
                    mask(account),
                    mask(l)
                )),
                _ => Ok(()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use Mode::{Live, Paper};

    #[test]
    fn live_file_first_line_only() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read_live_file(dir.path()), None);
        std::fs::write(dir.path().join("LIVE"), " U1234567 \nanything\n").unwrap();
        assert_eq!(read_live_file(dir.path()).as_deref(), Some("U1234567"));
    }

    #[test]
    fn account_must_fit_the_mode() {
        assert!(account_fits(Paper, "DU1", None, None).is_ok());
        assert!(account_fits(Paper, "DU1", Some("DU1"), None).is_ok());
        assert!(account_fits(Paper, "DU1", Some("DU2"), None).is_err());
        assert!(account_fits(Paper, "U1", None, Some("U1")).is_err());
        assert!(account_fits(Live, "U1", None, Some("U1")).is_ok());
        assert!(account_fits(Live, "DU1", None, Some("DU1")).is_err());
        assert!(account_fits(Live, "DU1", None, None).is_err());
        assert!(account_fits(Live, "U1", None, Some("U2")).is_err());
    }

    #[test]
    fn a_live_account_needs_nothing_in_env_and_then_the_one_first_seen() {
        assert!(account_fits(Live, "U1234567", None, None).is_ok());
        assert!(account_fits(Live, "U1234567", Some("DU9"), None).is_ok());
        assert!(account_fits(Live, "U1234567", None, Some("U1234567")).is_ok());
        let e = account_fits(Live, "U7654321", None, Some("U1234567")).unwrap_err();
        assert!(!e.contains("U7654321") && !e.contains("U1234567"), "{e}");
    }
}
