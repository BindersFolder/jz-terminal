CREATE TABLE IF NOT EXISTS kalshi_event_caps (
    site TEXT NOT NULL,
    account TEXT NOT NULL,
    on_ INTEGER NOT NULL DEFAULT 0,
    max_cents INTEGER NOT NULL DEFAULT 5000,
    set_by TEXT NOT NULL,
    set_at TEXT NOT NULL,
    PRIMARY KEY (site, account)
);
