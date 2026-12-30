CREATE TABLE IF NOT EXISTS futures_caps (
    broker TEXT NOT NULL,
    mode TEXT NOT NULL,
    per_order INTEGER NOT NULL DEFAULT 1,
    open_max INTEGER NOT NULL DEFAULT 2,
    set_by TEXT NOT NULL,
    set_at TEXT NOT NULL,
    PRIMARY KEY (broker, mode)
);
