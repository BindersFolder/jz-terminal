CREATE TABLE IF NOT EXISTS ticket_guards (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    stop_required INTEGER NOT NULL DEFAULT 1,
    no_avg_down INTEGER NOT NULL DEFAULT 1,
    default_risk_dollars TEXT,
    default_stop_offset TEXT,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS ticket_guard_stops (
    preview_ref TEXT PRIMARY KEY,
    stop_price TEXT NOT NULL,
    created_at TEXT NOT NULL
);
