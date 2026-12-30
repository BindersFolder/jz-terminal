-- The terminal (build step 3, 2026-11-27). Times are UTC RFC 3339 text.

-- The screen's password: a slow salted hash (argon2id, PHC string), never
-- the password. One row; set once on the first-run setup page.
CREATE TABLE screen_auth (
    id          INTEGER PRIMARY KEY CHECK (id = 1),
    hash        TEXT NOT NULL,
    created_at  TEXT NOT NULL
);

-- Every change made on the screen: what changed, from what, to what, when.
CREATE TABLE changes (
    id          INTEGER PRIMARY KEY,
    what        TEXT NOT NULL,          -- limits, autonomy, me_money, exclusions, allowance, manual_fill, telegram, password
    before      TEXT NOT NULL DEFAULT '',
    after       TEXT NOT NULL DEFAULT '',
    by          TEXT NOT NULL,
    created_at  TEXT NOT NULL
);

-- Jeszie's "allow one ticker for one trade": an excluded ticker may be
-- traded once by one strategy in one mode. Used by the engine at the send.
CREATE TABLE allowances (
    id          INTEGER PRIMARY KEY,
    strategy    TEXT NOT NULL,
    mode        TEXT NOT NULL CHECK (mode IN ('paper', 'live')),
    symbol      TEXT NOT NULL,
    created_at  TEXT NOT NULL,
    used_ref    TEXT,
    used_at     TEXT
);
CREATE INDEX allowances_open ON allowances (strategy, mode, symbol, used_at);
