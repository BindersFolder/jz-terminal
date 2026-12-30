-- The workspace's watchlists (2026-11-27): several named lists, kept in the
-- store so they show on every device. A list is a set of symbols to look at
-- and nothing more: nothing reads these tables to place, change or cancel
-- an order. Times are UTC RFC 3339.

CREATE TABLE watchlists (
    id          INTEGER PRIMARY KEY,
    name        TEXT NOT NULL,
    created_by  TEXT NOT NULL,          -- jeszie, claude or program
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL,
    deleted_at  TEXT                    -- kept, not removed
);
CREATE UNIQUE INDEX watchlists_by_name ON watchlists (name) WHERE deleted_at IS NULL;

CREATE TABLE watchlist_items (
    watchlist_id INTEGER NOT NULL REFERENCES watchlists (id),
    symbol       TEXT NOT NULL,
    kind         TEXT NOT NULL CHECK (kind IN ('stock', 'fund', 'stock or fund', 'option', 'future', 'other')),
    position     INTEGER NOT NULL,
    added_by     TEXT NOT NULL,
    added_at     TEXT NOT NULL,
    PRIMARY KEY (watchlist_id, symbol)
);

-- The first list: the funds Bot 1 trades and follows.
INSERT INTO watchlists (id, name, created_by, created_at, updated_at)
    VALUES (1, 'Bot 1', 'program', strftime('%Y-%m-%dT%H:%M:%fZ', 'now'), strftime('%Y-%m-%dT%H:%M:%fZ', 'now'));
INSERT INTO watchlist_items (watchlist_id, symbol, kind, position, added_by, added_at) VALUES
    (1, 'GLDM', 'fund', 1, 'program', strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    (1, 'QQQM', 'fund', 2, 'program', strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    (1, 'QQQ',  'fund', 3, 'program', strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    (1, 'XLC',  'fund', 4, 'program', strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    (1, 'XLY',  'fund', 5, 'program', strftime('%Y-%m-%dT%H:%M:%fZ', 'now'));
