use std::path::{Path, PathBuf};

use base64::Engine as _;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

pub const ID_FILE: &str = "appkey_id";
pub const PEM_FILE: &str = "moomoo_ed25519.pem";
pub const DEFAULT_DIR: &str = "moomoo-key";

/// The key folder when the settings name none: ~/moomoo-key; none without a home.
#[cfg(not(any(test, feature = "fake")))]
pub fn default_dir() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").filter(|h| !h.is_empty())?;
    Some(PathBuf::from(home).join(DEFAULT_DIR))
}

/// A test build has no default folder: no test ever reads the real key.
#[cfg(any(test, feature = "fake"))]
pub fn default_dir() -> Option<PathBuf> {
    None
}

/// Whether both key files are there, by their names only: nothing is opened.
pub fn key_present(dir: &Path) -> bool {
    dir.join(ID_FILE).is_file() && dir.join(PEM_FILE).is_file()
}

fn header_word(v: &str) -> bool {
    (1..=128).contains(&v.len())
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
}

#[cfg(unix)]
fn owner_only(p: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt as _;
    let m = std::fs::metadata(p)
        .map_err(|e| format!("{} could not be read ({:?})", name_of(p), e.kind()))?;
    if m.permissions().mode() & 0o077 != 0 {
        return Err(format!(
            "{} must be its owner's only: no group or other permission (0600 or 0400)",
            name_of(p)
        ));
    }
    Ok(())
}

#[cfg(not(unix))]
fn owner_only(_p: &Path) -> Result<(), String> {
    Ok(())
}

/// The key folder itself: its owner's only (0700).
#[cfg(unix)]
pub fn folder_owner_only(dir: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt as _;
    let m = std::fs::symlink_metadata(dir)
        .map_err(|e| format!("{} could not be read ({:?})", dir.display(), e.kind()))?;
    if !m.is_dir() {
        return Err(format!("{} is not a folder", dir.display()));
    }
    if m.permissions().mode() & 0o077 != 0 {
        return Err(format!(
            "{} must be its owner's only: no group or other permission (0700)",
            dir.display()
        ));
    }
    Ok(())
}

#[cfg(not(unix))]
pub fn folder_owner_only(_dir: &Path) -> Result<(), String> {
    Ok(())
}

fn name_of(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default()
}

/// The AppKey: its id and its Ed25519 key. Neither is ever shown, logged or written.
pub struct Keys {
    id: Zeroizing<String>,
    key: Box<ed25519_dalek::SigningKey>,
}

impl Keys {
    pub fn load(dir: &Path) -> Result<Self, String> {
        if !key_present(dir) {
            return Err(format!(
                "no Moomoo key: {ID_FILE} and {PEM_FILE} go in {}",
                dir.display()
            ));
        }
        folder_owner_only(dir)?;
        let id_path = dir.join(ID_FILE);
        let pem_path = dir.join(PEM_FILE);
        owner_only(&id_path)?;
        owner_only(&pem_path)?;
        let id = Zeroizing::new(
            std::fs::read_to_string(&id_path)
                .map_err(|e| format!("{ID_FILE} could not be read ({:?})", e.kind()))?
                .trim()
                .to_string(),
        );
        if !header_word(&id) {
            return Err(format!("{ID_FILE} does not hold one key id"));
        }
        let pem = Zeroizing::new(
            std::fs::read_to_string(&pem_path)
                .map_err(|e| format!("{PEM_FILE} could not be read ({:?})", e.kind()))?,
        );
        Self::of(&id, &pem)
    }

    pub fn of(id: &str, pem: &str) -> Result<Self, String> {
        use ed25519_dalek::pkcs8::DecodePrivateKey as _;
        if !header_word(id) {
            return Err(format!("{ID_FILE} does not hold one key id"));
        }
        let key = ed25519_dalek::SigningKey::from_pkcs8_pem(pem.trim())
            .map_err(|_| format!("{PEM_FILE} is not an Ed25519 private key (PKCS#8 PEM)"))?;
        Ok(Self {
            id: Zeroizing::new(id.to_string()),
            key: Box::new(key),
        })
    }

    pub(crate) fn id(&self) -> &str {
        &self.id
    }

    pub(crate) fn sign(&self, text: &str) -> String {
        sign_with(&self.key, text)
    }

    /// Text with the key id taken out.
    pub fn scrub(&self, text: &str) -> String {
        if self.id.is_empty() {
            return text.to_string();
        }
        text.replace(self.id.as_str(), "[key]")
    }

    #[cfg(test)]
    pub(crate) fn verify(&self, text: &str, sig_b64: &str) -> bool {
        use ed25519_dalek::Verifier as _;
        let Ok(raw) = base64::engine::general_purpose::STANDARD.decode(sig_b64) else {
            return false;
        };
        let Ok(sig) = ed25519_dalek::Signature::from_slice(&raw) else {
            return false;
        };
        self.key
            .verifying_key()
            .verify(text.as_bytes(), &sig)
            .is_ok()
    }
}

impl std::fmt::Debug for Keys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Keys([hidden])")
    }
}

pub(crate) fn sha_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// What a REST request signs: the body's sha256 in lowercase hex, or nothing without a body.
pub(crate) fn rest_text(
    ts_ms: i64,
    method: &str,
    path: &str,
    query: &str,
    body: Option<&str>,
) -> String {
    let body_part = body.map(|b| sha_hex(b.as_bytes())).unwrap_or_default();
    format!("{ts_ms}\n{method}\n{path}\n{query}\n{body_part}")
}

/// What the quote socket's auth and refresh frames sign.
pub(crate) fn ws_text(ts_ms: i64, nonce: &str) -> String {
    format!("{ts_ms}\n{nonce}\nWEBSOCKET\nws/auth")
}

pub(crate) fn nonce() -> String {
    let mut b = [0u8; 16];
    if getrandom::getrandom(&mut b).is_err() {
        let t = chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default();
        b[..8].copy_from_slice(&t.to_le_bytes());
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn sign_with(key: &ed25519_dalek::SigningKey, text: &str) -> String {
    use ed25519_dalek::Signer as _;
    base64::engine::general_purpose::STANDARD.encode(key.sign(text.as_bytes()).to_bytes())
}

/// The four headers of a signed REST request, from a key id and its Ed25519 key alone. It names
/// no path of its own: the caller's wall has passed `path` and `query` already.
pub fn signed_headers(
    id: &str,
    key: &ed25519_dalek::SigningKey,
    ts_ms: i64,
    method: &str,
    path: &str,
    query: &str,
    body: Option<&str>,
) -> Vec<(&'static str, Zeroizing<String>)> {
    let nonce = nonce();
    let sig = sign_with(key, &rest_text(ts_ms, method, path, query, body));
    vec![
        ("X-Api-Key", Zeroizing::new(id.to_string())),
        ("X-Timestamp", Zeroizing::new(ts_ms.to_string())),
        ("X-Nonce", Zeroizing::new(nonce)),
        ("Authorization", Zeroizing::new(sig)),
    ]
}

/// The four headers of a signed REST request.
pub(crate) fn headers(
    keys: &Keys,
    ts_ms: i64,
    method: &str,
    path: &str,
    query: &str,
    body: Option<&str>,
) -> Vec<(&'static str, Zeroizing<String>)> {
    signed_headers(keys.id(), &keys.key, ts_ms, method, path, query, body)
}

/// The socket's auth or refresh frame, signed afresh each time.
pub(crate) fn ws_frame(keys: &Keys, action: &str, ts_ms: i64) -> serde_json::Value {
    let nonce = nonce();
    let sig = keys.sign(&ws_text(ts_ms, &nonce));
    let mut data = serde_json::json!({
        "credential_id": keys.id(),
        "authorization": sig,
        "timestamp_ms": ts_ms,
        "nonce": nonce,
    });
    if action == "auth" {
        data["auth_type"] = serde_json::json!("appkey");
    }
    serde_json::json!({"id": action, "action": action, "data": data})
}

#[cfg(test)]
pub(crate) fn test_keys() -> Keys {
    use ed25519_dalek::pkcs8::EncodePrivateKey as _;
    let pem = ed25519_dalek::SigningKey::from_bytes(&[7; 32])
        .to_pkcs8_pem(Default::default())
        .unwrap();
    Keys::of("test-app-key-01", &pem).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_get_signs_five_lines_and_ends_on_an_empty_body_part() {
        let t = rest_text(
            1782357937000,
            "GET",
            "/api/v1.0/quote/permissions",
            "",
            None,
        );
        assert_eq!(t, "1782357937000\nGET\n/api/v1.0/quote/permissions\n\n");
        let q = rest_text(1, "GET", "/p", "num=3", None);
        assert!(q.ends_with("num=3\n"));
        assert_eq!(q.matches('\n').count(), 4);
    }

    #[test]
    fn a_post_signs_the_sha256_of_exactly_the_bytes_it_sends() {
        let body = r#"{"code_list":["US.AAPL"]}"#;
        let t = rest_text(5, "POST", "/api/v1.0/quote/stock-quote", "", Some(body));
        let want = sha_hex(body.as_bytes());
        assert!(t.ends_with(&format!("\n\n{want}")), "{t}");
        assert_eq!(want.len(), 64);
        assert!(
            want.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        );
        let spaced = r#"{"code_list": ["US.AAPL"]}"#;
        assert_ne!(
            t,
            rest_text(5, "POST", "/api/v1.0/quote/stock-quote", "", Some(spaced))
        );
    }

    #[test]
    fn the_headers_carry_the_signed_timestamp_and_a_signature_that_checks() {
        let k = test_keys();
        let h = headers(&k, 1234, "GET", "/api/v1.0/quote/permissions", "", None);
        let get = |n: &str| h.iter().find(|(k, _)| *k == n).unwrap().1.to_string();
        assert_eq!(get("X-Timestamp"), "1234");
        assert_eq!(get("X-Api-Key"), "test-app-key-01");
        assert!(!get("Authorization").starts_with("Bearer"));
        let n = get("X-Nonce");
        assert!((1..=64).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_alphanumeric()));
        assert!(k.verify(
            &rest_text(1234, "GET", "/api/v1.0/quote/permissions", "", None),
            &get("Authorization")
        ));
    }

    #[test]
    fn the_raw_form_signs_from_an_id_and_a_key_alone() {
        let key = ed25519_dalek::SigningKey::from_bytes(&[7; 32]);
        let h = signed_headers("raw-id-01", &key, 99, "GET", "/p", "a=1", None);
        let get = |n: &str| h.iter().find(|(k, _)| *k == n).unwrap().1.to_string();
        assert_eq!(get("X-Api-Key"), "raw-id-01");
        assert_eq!(get("X-Timestamp"), "99");
        assert!(test_keys().verify(
            &rest_text(99, "GET", "/p", "a=1", None),
            &get("Authorization")
        ));
    }

    #[test]
    fn the_socket_signs_its_own_text_and_a_refresh_signs_anew() {
        let k = test_keys();
        let a = ws_frame(&k, "auth", 10);
        assert_eq!(a["action"], "auth");
        assert_eq!(a["data"]["auth_type"], "appkey");
        let nonce = a["data"]["nonce"].as_str().unwrap();
        assert!(k.verify(
            &ws_text(10, nonce),
            a["data"]["authorization"].as_str().unwrap()
        ));
        assert_eq!(ws_text(10, "n1"), "10\nn1\nWEBSOCKET\nws/auth");
        let r = ws_frame(&k, "refresh", 11);
        assert_eq!(r["action"], "refresh");
        assert_ne!(r["data"]["nonce"], a["data"]["nonce"]);
        assert_eq!(r["data"]["timestamp_ms"], 11);
    }

    #[test]
    fn a_key_loads_only_owner_only_and_never_shows_itself() {
        use ed25519_dalek::pkcs8::EncodePrivateKey as _;
        let d = tempfile::tempdir().unwrap();
        assert!(!key_present(d.path()));
        let e = Keys::load(d.path()).unwrap_err();
        assert!(e.contains(&d.path().display().to_string()), "{e}");
        let pem = ed25519_dalek::SigningKey::from_bytes(&[3; 32])
            .to_pkcs8_pem(Default::default())
            .unwrap();
        std::fs::write(d.path().join(ID_FILE), "abc-123\n").unwrap();
        std::fs::write(d.path().join(PEM_FILE), pem.as_bytes()).unwrap();
        assert!(key_present(d.path()));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
            for f in [ID_FILE, PEM_FILE] {
                std::fs::set_permissions(d.path().join(f), std::fs::Permissions::from_mode(0o644))
                    .unwrap();
            }
            assert!(
                Keys::load(d.path())
                    .unwrap_err()
                    .contains("no group or other permission")
            );
            for (mode, ok) in [(0o640, false), (0o604, false), (0o400, true), (0o600, true)] {
                for f in [ID_FILE, PEM_FILE] {
                    std::fs::set_permissions(
                        d.path().join(f),
                        std::fs::Permissions::from_mode(mode),
                    )
                    .unwrap();
                }
                assert_eq!(Keys::load(d.path()).is_ok(), ok, "{mode:o}");
            }
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            for (mode, ok) in [
                (0o755, false),
                (0o750, false),
                (0o701, false),
                (0o700, true),
            ] {
                std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(mode)).unwrap();
                let r = Keys::load(d.path());
                assert_eq!(r.is_ok(), ok, "{mode:o}");
                if let Err(e) = r {
                    assert!(e.contains("(0700)"), "{e}");
                }
            }
        }
        let k = Keys::load(d.path()).unwrap();
        assert_eq!(format!("{k:?}"), "Keys([hidden])");
        assert_eq!(k.scrub("the key abc-123 said"), "the key [key] said");
        std::fs::write(d.path().join(PEM_FILE), "not a key").unwrap();
        let e = Keys::load(d.path()).unwrap_err();
        assert!(!e.contains("not a key"), "{e}");
    }
}
