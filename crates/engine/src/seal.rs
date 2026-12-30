use std::path::Path;

use anyhow::{Context, Result};
use sha2::{Digest, Sha256};
use store::Store;

const KEY_FILE: &str = "data/seal.key";

pub fn hmac_hex(key: &[u8], msg: &[u8]) -> String {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let ipad: Vec<u8> = k.iter().map(|b| b ^ 0x36).collect();
    let opad: Vec<u8> = k.iter().map(|b| b ^ 0x5c).collect();
    let inner = Sha256::new()
        .chain_update(&ipad)
        .chain_update(msg)
        .finalize();
    let outer = Sha256::new()
        .chain_update(&opad)
        .chain_update(inner)
        .finalize();
    outer.iter().map(|b| format!("{b:02x}")).collect()
}

/// The key if it is there; never makes one (a reader must not).
pub fn key_if_present(root: &Path) -> Option<Vec<u8>> {
    std::fs::read(root.join(KEY_FILE))
        .ok()
        .filter(|k| k.len() >= 32)
}

pub fn sign_row(root: &Path, text: &str) -> Option<String> {
    key_if_present(root).map(|k| hmac_hex(&k, text.as_bytes()))
}

pub fn row_signed(root: &Path, text: &str, sig: &str) -> bool {
    sign_row(root, text).is_some_and(|s| s == sig)
}

pub fn key(root: &Path) -> Result<(Vec<u8>, bool)> {
    let p = root.join(KEY_FILE);
    if let Ok(k) = std::fs::read(&p)
        && k.len() >= 32
    {
        return Ok((k, false));
    }
    let mut k = vec![0u8; 32];
    getrandom::getrandom(&mut k).map_err(|e| anyhow::anyhow!("no random bytes: {e}"))?;
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = p.with_extension("key.new");
    std::fs::write(&tmp, &k).context("writing data/seal.key")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
    }
    std::fs::rename(&tmp, &p)?;
    Ok((k, true))
}

pub fn material(store: &Store) -> Result<Vec<String>> {
    let mut lines: Vec<String> = store
        .limit_settings()?
        .into_iter()
        .map(|r| format!("{} = {}", r.0, r.1))
        .collect();
    lines.extend(store.option_settings_seal_lines()?);
    lines.sort();
    let pw = match (store.screen_hash()?, store.screen_hash_set_at()?) {
        (Some(h), at) => format!(
            "password = {} set {}",
            &format!("{:x}", Sha256::digest(h.as_bytes()))[..16],
            at.unwrap_or_default()
        ),
        (None, _) => "password = none".to_string(),
    };
    lines.push(pw);
    Ok(lines)
}

fn digest(key: &[u8], lines: &[String]) -> String {
    hmac_hex(key, lines.join("\n").as_bytes())
}

pub fn reseal(root: &Path, store: &Store, why: &str) -> Result<()> {
    let (k, _) = key(root)?;
    let lines = material(store)?;
    store.set_seal(&digest(&k, &lines), &lines.join("\n"), why)
}

#[derive(Debug, Clone, PartialEq)]
pub enum Check {
    Same,
    Adopted { fresh_store: bool },
    Outside(Vec<String>),
    KeyLost(Vec<String>),
}

pub fn check(root: &Path, store: &Store) -> Result<Check> {
    let (k, made) = key(root)?;
    let lines = material(store)?;
    let Some((d, snapshot)) = store.seal()? else {
        return Ok(Check::Adopted { fresh_store: !made });
    };
    if made {
        return Ok(Check::KeyLost(differences(&lines, &snapshot)));
    }
    if d == digest(&k, &lines) {
        return Ok(Check::Same);
    }
    let mut diff = differences(&lines, &snapshot);
    if diff.is_empty() {
        diff.push("the seal itself was changed".into());
    }
    Ok(Check::Outside(diff))
}

fn differences(lines: &[String], snapshot: &str) -> Vec<String> {
    let old: Vec<&str> = snapshot.lines().collect();
    let mut diff: Vec<String> = vec![];
    for l in lines {
        if !old.contains(&l.as_str()) {
            let name = l.split(" = ").next().unwrap_or("");
            let was = old
                .iter()
                .find(|o| o.split(" = ").next() == Some(name))
                .map(|o| o.split(" = ").nth(1).unwrap_or("").to_string())
                .unwrap_or_else(|| "(none)".into());
            if name == "password" {
                diff.push("the screen password was replaced".into());
            } else {
                diff.push(format!(
                    "{name}: {was} -> {}",
                    l.split(" = ").nth(1).unwrap_or("")
                ));
            }
        }
    }
    for o in &old {
        let name = o.split(" = ").next().unwrap_or("");
        if !lines.iter().any(|l| l.split(" = ").next() == Some(name)) {
            diff.push(format!("{name}: removed"));
        }
    }
    diff
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_matches_rfc_4231_case_2() {
        assert_eq!(
            hmac_hex(b"Jefe", b"what do ya want for nothing?"),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }
}
