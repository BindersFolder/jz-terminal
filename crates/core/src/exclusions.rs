use std::path::Path;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct ExclusionItem {
    pub name: String,
    pub tickers: Vec<String>,
    pub on: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct Exclusions {
    pub items: Vec<ExclusionItem>,
}

impl Exclusions {
    pub fn path(root: &Path) -> std::path::PathBuf {
        root.join("config/exclusions.yaml")
    }

    pub fn load(root: &Path) -> Result<Self> {
        Ok(Self::load_text(root)?.0)
    }

    pub fn load_text(root: &Path) -> Result<(Self, String)> {
        let path = Self::path(root);
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("reading {}", path.display()))?;
        Ok((Self::parse(&text)?, text))
    }

    pub fn parse(text: &str) -> Result<Self> {
        serde_yaml::from_str(text).context("parsing config/exclusions.yaml")
    }

    pub fn blocking(&self, ticker: &str) -> Option<&ExclusionItem> {
        let t = ticker.trim().to_ascii_uppercase();
        self.items
            .iter()
            .find(|i| i.on && i.tickers.iter().any(|x| x.trim().to_ascii_uppercase() == t))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn on_items_block_their_tickers_only() {
        let e: Exclusions = serde_yaml::from_str(
            "items:\n  - {name: a, tickers: [MSFT], \"on\": true}\n  - {name: b, tickers: [QQQM], \"on\": false}\n",
        )
        .unwrap();
        assert_eq!(e.blocking("msft").map(|i| i.name.as_str()), Some("a"));
        assert!(e.blocking("QQQM").is_none());
        assert!(e.blocking("SPY").is_none());
    }

    #[test]
    fn project_checklist_loads() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let e = Exclusions::load(&root).unwrap();
        assert!(e.blocking("MSFT").is_some());
    }

    #[test]
    fn missing_file_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        assert!(Exclusions::load(dir.path()).is_err());
    }
}
