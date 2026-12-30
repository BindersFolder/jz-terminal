use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result};

pub struct Secret(String);

impl Secret {
    pub fn expose(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Default)]
pub struct Env {
    values: BTreeMap<String, String>,
}

impl std::fmt::Debug for Env {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Env")
            .field("keys_set", &self.values.keys().collect::<Vec<_>>())
            .finish()
    }
}

impl Env {
    pub fn from_text(text: &str) -> Self {
        Self::parse(text)
    }

    pub fn load(root: &Path) -> Result<Self> {
        let path = root.join(".env");
        let text = if path.exists() {
            std::fs::read_to_string(&path).context("reading .env")?
        } else {
            String::new()
        };
        Ok(Self::parse(&text))
    }

    fn parse(text: &str) -> Self {
        let mut values = BTreeMap::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some((k, v)) = line.split_once('=') {
                let v = v.trim().trim_matches('"').trim_matches('\'');
                if !v.is_empty() {
                    values.insert(k.trim().to_string(), v.to_string());
                }
            }
        }
        Self { values }
    }

    pub fn is_set(&self, key: &str) -> bool {
        self.values.contains_key(key)
    }

    pub fn secret(&self, key: &str) -> Option<Secret> {
        self.values.get(key).map(|v| Secret(v.clone()))
    }

    pub fn plain(&self, key: &str) -> Option<String> {
        self.values.get(key).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_treats_empty_as_unset() {
        let e = Env::parse("# c\nA=1\nB=\nC = \"x y\"\n");
        assert!(e.is_set("A"));
        assert!(!e.is_set("B"));
        assert_eq!(e.plain("C").as_deref(), Some("x y"));
        assert_eq!(e.secret("A").unwrap().expose(), "1");
        let shown = format!("{e:?}");
        assert!(shown.contains("\"A\"") && !shown.contains("x y"));
    }
}
