-- Sign-in keys: a fingerprint, a face or a security key (WebAuthn, ES256),
-- or the Mac app's own Touch ID key. Only what checks a signature is kept:
-- the credential id and the PUBLIC key (the 65-byte P-256 point, base64url).
-- No row holds anything that can sign. `sig` is the seal key's signature
-- over the fixed fields and the two switches; a row without a good one is
-- no key.
CREATE TABLE signin_keys (
    id INTEGER PRIMARY KEY,
    cred_id TEXT NOT NULL UNIQUE,
    kind TEXT NOT NULL CHECK (kind IN ('device', 'security_key', 'mac_app')),
    name TEXT NOT NULL,
    public_key TEXT NOT NULL,
    alg INTEGER NOT NULL CHECK (alg = -7),
    sign_count INTEGER NOT NULL DEFAULT 0 CHECK (sign_count >= 0),
    transports TEXT NOT NULL DEFAULT '',
    verified_at_add INTEGER NOT NULL CHECK (verified_at_add IN (0, 1)),
    touch_ok_signin INTEGER NOT NULL DEFAULT 0 CHECK (touch_ok_signin IN (0, 1)),
    touch_ok_approve INTEGER NOT NULL DEFAULT 0 CHECK (touch_ok_approve IN (0, 1)),
    added_at TEXT NOT NULL,
    last_used_at TEXT,
    sig TEXT NOT NULL
);
