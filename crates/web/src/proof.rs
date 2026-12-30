use std::net::SocketAddr;
use std::time::Instant;

use alerts::Messenger;
use axum::http::{HeaderMap, StatusCode};
use engine::OrderPort;

use crate::keys::Tap;
use crate::{ApiError, App};

#[derive(Debug, Default)]
pub(crate) struct Proof {
    pub password: Option<String>,
    pub key: Option<Tap>,
}

impl Proof {
    pub fn password(password: Option<String>) -> Self {
        Self {
            password,
            key: None,
        }
    }

    pub fn new(password: Option<String>, key: Option<Tap>) -> Self {
        Self { password, key }
    }

    pub fn none_given(password: &Option<String>, key: &Option<Tap>) -> bool {
        password.as_deref().unwrap_or("").is_empty() && key.is_none()
    }
}

pub(crate) mod action {
    pub const KALSHI_LIVE_ON: &str = "kalshi_live_on";
    pub const SCHWAB_TRADING_ON: &str = "schwab_trading_on";
    pub const ALPACA_LIVE_TRADING_ON: &str = "alpaca_live_on";
    pub const ALPACA_LIVE_CAP_RAISE: &str = "alpaca_live_cap_raise";
    pub const ALPACA_LIVE_EXITS_ON: &str = "alpaca_live_exits_on";
    pub const WEBULL_LIVE_TRADING_ON: &str = "webull_live_on";
    pub const WEBULL_LIVE_CAP_RAISE: &str = "webull_live_cap_raise";
    pub const WEBULL_LIVE_EXITS_ON: &str = "webull_live_exits_on";
    pub const MOOMOO_LIVE_TRADING_ON: &str = "moomoo_live_on";
    pub const MOOMOO_LIVE_CAP_RAISE: &str = "moomoo_live_cap_raise";
    pub const SCHWAB_LIMITS: &str = "schwab_limits";
    pub const SCHWAB_SIGNOUT: &str = "schwab_signout";
    pub const KEYS_ADD: &str = "keys_add";
    pub const WEBULL_CRYPTO_PAPER_ON: &str = "webull_crypto_paper_on";
    pub const WEBULL_CRYPTO_LIVE_ON: &str = "webull_crypto_live_on";
    pub const ALPACA_CRYPTO_PAPER_ON: &str = "alpaca_crypto_paper_on";
    pub const ALPACA_CRYPTO_LIVE_ON: &str = "alpaca_crypto_live_on";

    pub fn keys_remove(id: i64) -> String {
        format!("keys_remove:{id}")
    }

    pub fn keys_switch(id: i64) -> String {
        format!("keys_switch:{id}")
    }

    pub fn password_only(a: &str) -> bool {
        a == KEYS_ADD || a.starts_with("keys_remove:") || a.starts_with("keys_switch:")
    }

    fn part(s: &str) -> String {
        let p: String = s
            .trim()
            .chars()
            .take(40)
            .map(|c| if c.is_ascii_graphic() { c } else { '_' })
            .collect();
        if p.is_empty() { "_".into() } else { p }
    }

    pub fn limits_live_money(book: &str) -> String {
        format!("limits_live_money:{}", part(book))
    }

    pub fn reconcile(what: &str, on: &str) -> String {
        format!("reconcile:{what}:{}", part(on))
    }

    pub fn disconnect(login: &str) -> String {
        format!("disconnect:{}", part(login))
    }

    pub fn well_formed(a: &str) -> bool {
        !a.is_empty()
            && a.len() <= 80
            && a.bytes().all(|b| b.is_ascii_graphic())
            && [
                "kalshi_live_on",
                "schwab_trading_on",
                "alpaca_live_on",
                "alpaca_live_cap_raise",
                "alpaca_live_exits_on",
                "webull_live_on",
                "webull_live_cap_raise",
                "webull_live_exits_on",
                "moomoo_live_on",
                "moomoo_live_cap_raise",
                "webull_crypto_paper_on",
                "webull_crypto_live_on",
                "alpaca_crypto_paper_on",
                "alpaca_crypto_live_on",
                "schwab_limits",
                "schwab_signout",
                "limits_live_money:",
                "reconcile:books:",
                "reconcile:undo:",
                "reconcile:order:",
                "reconcile:cash:",
                "disconnect:",
                "keys_add",
                "keys_remove:",
                "keys_switch:",
            ]
            .iter()
            .any(|p| {
                if p.ends_with(':') {
                    a.starts_with(p) && a.len() > p.len()
                } else {
                    a == *p
                }
            })
    }
}

pub(crate) async fn prove<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    peer: SocketAddr,
    headers: &HeaderMap,
    action: &str,
    proof: Proof,
    path: &str,
) -> Result<(), ApiError> {
    if !action::well_formed(action) {
        return Err(ApiError::bad("not an action a proof is asked for"));
    }
    if proof.key.is_some() {
        if proof.password.is_some() {
            return Err(ApiError::bad(
                "a password or a tap, not both; nothing changed",
            ));
        }
        if action::password_only(action) {
            return Err(ApiError::bad(
                "this needs the screen password typed: a key cannot add, remove or change a key; nothing changed",
            ));
        }
    }
    app.secret_peer(peer)?;
    let _one = app
        .hashing
        .acquire()
        .await
        .map_err(|_| ApiError::bad("closing"))?;
    if let Err(wait) = app.tries.lock().expect("tries").may_try(Instant::now()) {
        app.log(path, peer, "refused: too many wrong tries");
        return Err(ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            format!(
                "too many wrong tries; try again in {} seconds",
                wait.as_secs().max(1)
            ),
        ));
    }
    if let Some(tap) = proof.key {
        return match crate::keys::approve(app, headers, action, &tap) {
            Ok(k) => {
                app.tries.lock().expect("tries").right();
                app.log(path, peer, &format!("approved with a key ({})", k.kind));
                Ok(())
            }
            Err(why) => {
                app.tries.lock().expect("tries").wrong(Instant::now());
                app.log(path, peer, &format!("refused: wrong key: {why}"));
                Err(ApiError::new(
                    StatusCode::FORBIDDEN,
                    format!("the key was not taken: {why}"),
                ))
            }
        };
    }
    let Some(hash) = app.store().screen_hash()? else {
        return Err(ApiError::new(StatusCode::CONFLICT, "no password is set"));
    };
    let pw = proof.password.unwrap_or_default();
    let ok = tokio::task::spawn_blocking(move || crate::auth::verify_password(&pw, &hash))
        .await
        .unwrap_or(false);
    if !ok {
        app.tries.lock().expect("tries").wrong(Instant::now());
        app.log(path, peer, "refused: wrong password");
        return Err(ApiError::new(StatusCode::FORBIDDEN, "wrong password"));
    }
    app.tries.lock().expect("tries").right();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::action;

    #[test]
    fn action_names_are_fixed_and_plain() {
        for a in [
            action::KALSHI_LIVE_ON.to_string(),
            action::SCHWAB_TRADING_ON.into(),
            action::ALPACA_LIVE_TRADING_ON.into(),
            action::ALPACA_LIVE_CAP_RAISE.into(),
            action::ALPACA_LIVE_EXITS_ON.into(),
            action::WEBULL_LIVE_TRADING_ON.into(),
            action::WEBULL_LIVE_CAP_RAISE.into(),
            action::WEBULL_LIVE_EXITS_ON.into(),
            action::MOOMOO_LIVE_TRADING_ON.into(),
            action::MOOMOO_LIVE_CAP_RAISE.into(),
            action::WEBULL_CRYPTO_PAPER_ON.into(),
            action::WEBULL_CRYPTO_LIVE_ON.into(),
            action::ALPACA_CRYPTO_PAPER_ON.into(),
            action::ALPACA_CRYPTO_LIVE_ON.into(),
            action::SCHWAB_LIMITS.into(),
            action::SCHWAB_SIGNOUT.into(),
            action::limits_live_money("bot1"),
            action::reconcile("books", "GLDM"),
            action::reconcile("cash", "me"),
            action::disconnect("kalshi_live"),
            action::reconcile("books", " brk b\n"),
            action::reconcile("undo", ""),
            action::limits_live_money(&"x".repeat(500)),
        ] {
            assert!(action::well_formed(&a), "{a}");
        }
        for a in [
            "",
            "login",
            "disconnect:",
            "reconcile:books:a b",
            "kalshi_live_on\nx",
            "limits_live_money:bot1\n",
            "other:thing",
        ] {
            assert!(!action::well_formed(a), "{a:?}");
        }
    }

    #[test]
    fn no_handler_checks_the_password_by_another_path() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut seen = 0;
        for e in std::fs::read_dir(&dir).unwrap().flatten() {
            let p = e.path();
            if p.extension().is_none_or(|x| x != "rs") {
                continue;
            }
            let name = p.file_name().unwrap().to_string_lossy().to_string();
            let text = std::fs::read_to_string(&p).unwrap();
            let code = text.split("#[cfg(test)]\nmod tests").next().unwrap();
            let count = |s: &str| code.matches(s).count();
            let (verify, tries) = match name.as_str() {
                "auth.rs" => (2, 0),
                "lib.rs" => (2, 6),
                "proof.rs" => (1, 5),
                "keys.rs" => (0, 3),
                "reconcile.rs" => (0, 1),
                _ => (0, 0),
            };
            assert_eq!(count("verify_password("), verify, "{name}: verify_password");
            assert_eq!(count(".tries.lock()"), tries, "{name}: the wrong-try count");
            assert_eq!(count("screen_hash()"), screen_hash_reads(&name), "{name}");
            assert_eq!(count("screen_password("), 0, "{name}: the old path");
            if name == "keys.rs" {
                assert_eq!(
                    count("\n    key: Option<"),
                    0,
                    "{name}: a tap for a key's own change"
                );
            } else if name != "proof.rs" {
                assert_eq!(
                    count("password: Option<String>"),
                    count("key: Option<crate::keys::Tap>"),
                    "{name}: a re-check body without a tap"
                );
            }
            if code.contains("password: Option<String>") && name != "proof.rs" {
                assert!(
                    code.contains("prove(") || code.contains("reconcile::allowed("),
                    "{name} takes a password and does not call prove"
                );
                seen += 1;
            }
        }
        assert!(seen >= 6, "the re-check bodies were found: {seen}");
    }

    #[test]
    fn a_refused_proof_is_never_a_logout() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        for name in ["proof.rs", "reconcile.rs"] {
            let text = std::fs::read_to_string(dir.join(name)).unwrap();
            let code = text.split("#[cfg(test)]\nmod tests").next().unwrap();
            assert!(!code.contains("UNAUTHORIZED"), "{name}");
        }
    }

    fn screen_hash_reads(name: &str) -> usize {
        match name {
            "lib.rs" => 6,
            "auth.rs" => 1,
            "proof.rs" => 1,
            "keys.rs" => 2,
            _ => 0,
        }
    }
}
