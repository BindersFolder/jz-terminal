-- Strategy host (Bot 1 on paper). Times are UTC RFC 3339 text.

-- Small per-strategy facts the host keeps between runs: its start close,
-- which sleeves wait for a new entry, and which runs are done.
CREATE TABLE host_state (
    strategy   TEXT NOT NULL,
    mode       TEXT NOT NULL CHECK (mode IN ('paper', 'live')),
    key        TEXT NOT NULL,
    value      TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (strategy, mode, key)
);

-- What a strategy decided at a close, for the next open: saved once.
CREATE TABLE targets (
    strategy    TEXT NOT NULL,
    mode        TEXT NOT NULL CHECK (mode IN ('paper', 'live')),
    signal_day  TEXT NOT NULL,          -- the close the signals come from
    session_day TEXT NOT NULL,          -- the open they trade at
    version     TEXT NOT NULL,
    signals     TEXT NOT NULL,          -- JSON
    created_at  TEXT NOT NULL,
    PRIMARY KEY (strategy, mode, signal_day)
);

-- Daily bars the host read from the broker, by symbol and day.
CREATE TABLE bars (
    symbol  TEXT NOT NULL,
    date    TEXT NOT NULL,
    open    REAL NOT NULL,
    high    REAL NOT NULL,
    low     REAL NOT NULL,
    close   REAL NOT NULL,
    volume  REAL NOT NULL,
    read_at TEXT NOT NULL,
    PRIMARY KEY (symbol, date)
);
