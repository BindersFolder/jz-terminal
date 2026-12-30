-- Cached fetched floats and short interest so restarts do not blank them out.
CREATE TABLE IF NOT EXISTS scanner_float_cache (
    symbol TEXT PRIMARY KEY,
    shares REAL,
    as_of TEXT,
    form TEXT NOT NULL DEFAULT '',
    source TEXT NOT NULL DEFAULT '',
    short_interest REAL,
    updated_at TEXT NOT NULL
);
