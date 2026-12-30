-- Fix 2 (2026-11-27): halts from the reconcile step, margin interest on
-- borrowed money, the stop fraction of an entry's attached stop, and the
-- skip reason books_mismatch. Order statuses now also include `gone`: not in
-- the broker's open orders, completed orders or today's fills.

ALTER TABLE orders ADD COLUMN stop_frac REAL;   -- attached stop: 1 - stop / entry price
ALTER TABLE orders ADD COLUMN sleeve INTEGER NOT NULL DEFAULT 0;   -- 1 = a sleeve trade

-- A strategy stopped from new orders in a mode, until cleared.
CREATE TABLE halts (
    id          INTEGER PRIMARY KEY,
    strategy    TEXT NOT NULL,
    mode        TEXT NOT NULL CHECK (mode IN ('paper', 'live')),
    reason      TEXT NOT NULL,
    detail      TEXT NOT NULL DEFAULT '',
    since       TEXT NOT NULL,
    cleared_at  TEXT,
    cleared_by  TEXT
);
CREATE INDEX halts_active ON halts (strategy, mode, cleared_at);

-- Margin interest, one row per book per calendar night.
CREATE TABLE interest (
    strategy    TEXT NOT NULL,
    mode        TEXT NOT NULL CHECK (mode IN ('paper', 'live')),
    night       TEXT NOT NULL,          -- the date the night starts
    borrowed    REAL NOT NULL,
    rate        REAL NOT NULL,
    amount      REAL NOT NULL,
    created_at  TEXT NOT NULL,
    PRIMARY KEY (strategy, mode, night)
);

CREATE TABLE skips_new (
    id          INTEGER PRIMARY KEY,
    strategy    TEXT NOT NULL,
    mode        TEXT NOT NULL CHECK (mode IN ('paper', 'live')),
    version     TEXT NOT NULL,
    order_ref   TEXT NOT NULL,
    symbol      TEXT NOT NULL,
    side        TEXT NOT NULL,
    shares      REAL NOT NULL,
    reason      TEXT NOT NULL CHECK (reason IN (
        'pause', 'books_mismatch', 'mode_mismatch', 'autonomy_alerts', 'awaiting_approval',
        'excluded', 'over_order_limit', 'over_day_limit', 'no_money',
        'no_shares', 'working_order', 'preview_failed', 'market_closed')),
    detail      TEXT NOT NULL DEFAULT '',
    created_at  TEXT NOT NULL
);
INSERT INTO skips_new SELECT * FROM skips;
DROP TABLE skips;
ALTER TABLE skips_new RENAME TO skips;
CREATE INDEX skips_by_strategy ON skips (strategy, mode, created_at);
