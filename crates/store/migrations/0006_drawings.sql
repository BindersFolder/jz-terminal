-- Drawing on the terminal's charts (2026-11-27). Times are UTC RFC 3339.
-- A drawing is a picture on a chart and nothing more: nothing reads these
-- tables to place, change or cancel an order.

CREATE TABLE drawings (
    id          INTEGER PRIMARY KEY,
    symbol      TEXT NOT NULL,
    timeframe   TEXT NOT NULL,          -- 1D (daily) today
    kind        TEXT NOT NULL CHECK (kind IN ('level', 'trendline', 'box', 'note')),
    points      TEXT NOT NULL,          -- JSON: [{"time": "YYYY-MM-DD", "price": n}, ...]
    text        TEXT NOT NULL DEFAULT '',
    author      TEXT NOT NULL CHECK (author IN ('jeszie', 'claude', 'scan', 'bot')),
    watch_id    INTEGER,                -- the Watch it turns into (later); unused now
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL,
    deleted_at  TEXT                    -- kept, not removed: a deletion is recorded
);
CREATE INDEX drawings_by_symbol ON drawings (symbol, timeframe, deleted_at);

-- Every create, edit and delete: who, when, the drawing before and after.
CREATE TABLE drawing_changes (
    id          INTEGER PRIMARY KEY,
    drawing_id  INTEGER NOT NULL,
    action      TEXT NOT NULL CHECK (action IN ('create', 'edit', 'delete')),
    before      TEXT NOT NULL DEFAULT '',
    after       TEXT NOT NULL DEFAULT '',
    by          TEXT NOT NULL,
    created_at  TEXT NOT NULL
);
