-- The scanner's daily list. New tables only; no existing table changes.
--
-- scanner_daily_names: one row per symbol per New York trading day, made the
-- first time its row reached the line (MET at or above the line set on the
-- scanner). The row is the "once a day" record: a restart never says it
-- again, and a symbol removed by hand from the day's list is never put back.
-- listed: put on the day's watchlist; copied_at: put on the Webull copy.
-- scanner_daily_lists: the day's watchlist (watchlists.id) and its Webull
-- copy (Webull's own id); retired_at when the list aged out and was marked
-- deleted, copy_retired_at when the copy was deleted at Webull.
CREATE TABLE IF NOT EXISTS scanner_daily_names (
    day        TEXT NOT NULL,
    symbol     TEXT NOT NULL,
    at         TEXT NOT NULL,
    met        INTEGER NOT NULL,
    line       INTEGER NOT NULL,
    listed     INTEGER NOT NULL DEFAULT 0,
    copied_at  TEXT,
    PRIMARY KEY (day, symbol)
);

CREATE TABLE IF NOT EXISTS scanner_daily_lists (
    day              TEXT PRIMARY KEY,
    watchlist_id     INTEGER,
    copy_id          TEXT,
    created_at       TEXT NOT NULL,
    retired_at       TEXT,
    copy_retired_at  TEXT
);
