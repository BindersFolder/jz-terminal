-- The user's own two lists, Day and Keep (2026-12-27). New tables only: an older program opens
-- the store and sees two more watchlists. Times are UTC RFC 3339, prices decimals in text.
-- (65 is held by a branch that is not in yet.)

-- Which watchlist is Day and which is Keep: by its id, so a new name changes nothing.
CREATE TABLE IF NOT EXISTS watch_roles (
    role TEXT PRIMARY KEY CHECK (role IN ('day', 'keep')),
    list_id INTEGER NOT NULL
);

-- Every stock put on one of the two, kept after it left them. day: the trading day it counts for.
-- price is what it traded at then, null when no price was known. ended_how: removed, moved or over.
CREATE TABLE IF NOT EXISTS watch_picks (
    id INTEGER PRIMARY KEY,
    symbol TEXT NOT NULL,
    day TEXT NOT NULL,
    added_at TEXT NOT NULL,
    added_by TEXT NOT NULL,
    price TEXT,
    kept_at TEXT,
    ended_at TEXT,
    ended_how TEXT NOT NULL DEFAULT ''
);
-- One open pick for a stock, whichever of the two lists it is on.
CREATE UNIQUE INDEX IF NOT EXISTS watch_picks_open ON watch_picks (symbol) WHERE ended_at IS NULL;

-- A stock's notes: the newest counts, an empty one took the last away.
CREATE TABLE IF NOT EXISTS stock_notes (
    id INTEGER PRIMARY KEY,
    symbol TEXT NOT NULL,
    at TEXT NOT NULL,
    text TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_stock_notes_symbol ON stock_notes (symbol, id);
