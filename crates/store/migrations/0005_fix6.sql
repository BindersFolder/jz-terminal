-- Fix 6 (2026-11-27): the terminal audit's findings. Times are UTC RFC 3339.

-- Marks that may only ever be set, never cleared by the program. Today one:
-- `password_ever_set`. Once it exists the first-run setup is closed for good,
-- so deleting the screen_auth row no longer reopens it (audit 3, finding 1).
CREATE TABLE screen_marks (
    key         TEXT PRIMARY KEY,
    value       TEXT NOT NULL,
    created_at  TEXT NOT NULL
);
INSERT INTO screen_marks (key, value, created_at)
    SELECT 'password_ever_set', created_at, created_at FROM screen_auth;

-- Limits and paper autonomy: the one place they are kept (audit 3, finding
-- 3). Seeded once per key from config/system.yaml; after that only the
-- logged-in Limits page changes a row, in the same transaction as its row in
-- `changes`. A hand edit of a file cannot change them.
CREATE TABLE limit_settings (
    key         TEXT PRIMARY KEY,       -- limits.<strategy> or autonomy_paper.<strategy>
    value       TEXT NOT NULL,          -- JSON
    set_by      TEXT NOT NULL,
    set_at      TEXT NOT NULL
);

-- The last copy of a settings file that read without error, so a broken or
-- missing file falls back to it (and says so) instead of stopping a run.
CREATE TABLE last_good (
    name        TEXT PRIMARY KEY,       -- config/system.yaml, config/exclusions.yaml
    text        TEXT NOT NULL,
    saved_at    TEXT NOT NULL
);

-- An allowance ends at the close of the next session, or when taken back.
ALTER TABLE allowances ADD COLUMN expires_at TEXT;
ALTER TABLE allowances ADD COLUMN revoked_at TEXT;

-- What a fill found before it, so a fill booked by hand can be taken back
-- exactly (audit 3, finding 2).
ALTER TABLE fills ADD COLUMN shares_before REAL;
ALTER TABLE fills ADD COLUMN avg_before REAL;
ALTER TABLE fills ADD COLUMN status_before TEXT;

-- A fill booked by hand and taken back: the row as it was, who took it back,
-- when and why. The fill itself leaves table `fills`.
CREATE TABLE fills_taken_back (
    id          INTEGER PRIMARY KEY,
    fill_id     INTEGER NOT NULL,
    strategy    TEXT NOT NULL,
    mode        TEXT NOT NULL CHECK (mode IN ('paper', 'live')),
    order_ref   TEXT NOT NULL,
    exec_id     TEXT NOT NULL,
    symbol      TEXT NOT NULL,
    side        TEXT NOT NULL,
    shares      REAL NOT NULL,
    price       REAL NOT NULL,
    commission  REAL NOT NULL,
    filled_at   TEXT NOT NULL,
    taken_back_by TEXT NOT NULL,
    why         TEXT NOT NULL,
    taken_back_at TEXT NOT NULL
);
