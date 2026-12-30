-- Trading Station store, first schema. Every row carries strategy and mode.
-- Times are UTC RFC 3339 text. session_day is the New York trading day.

CREATE TABLE books (
    strategy   TEXT NOT NULL,
    mode       TEXT NOT NULL CHECK (mode IN ('paper', 'live')),
    money      REAL NOT NULL,          -- starting money from config
    cash       REAL NOT NULL,          -- money not in positions, after fills and costs
    created_at TEXT NOT NULL,
    PRIMARY KEY (strategy, mode)
);

CREATE TABLE positions (
    strategy   TEXT NOT NULL,
    mode       TEXT NOT NULL CHECK (mode IN ('paper', 'live')),
    symbol     TEXT NOT NULL,
    shares     REAL NOT NULL,
    avg_price  REAL NOT NULL,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (strategy, mode, symbol)
);

CREATE TABLE orders (
    id              INTEGER PRIMARY KEY,
    strategy        TEXT NOT NULL,
    mode            TEXT NOT NULL CHECK (mode IN ('paper', 'live')),
    version         TEXT NOT NULL,
    order_ref       TEXT NOT NULL,
    parent_ref      TEXT,               -- set on an attached stop
    session_day     TEXT NOT NULL,
    symbol          TEXT NOT NULL,
    side            TEXT NOT NULL CHECK (side IN ('BUY', 'SELL')),
    shares          REAL NOT NULL,
    order_type      TEXT NOT NULL,      -- MOO, LMT, MKT, STP
    limit_price     REAL,
    stop_price      REAL,
    est_price       REAL NOT NULL,      -- price used for the limit and money checks
    broker_order_id INTEGER,
    status          TEXT NOT NULL,      -- sending, working, filled, cancelled, rejected, unknown
    detail          TEXT NOT NULL DEFAULT '',
    created_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL,
    UNIQUE (mode, order_ref)
);

CREATE TABLE fills (
    id          INTEGER PRIMARY KEY,
    strategy    TEXT NOT NULL,
    mode        TEXT NOT NULL CHECK (mode IN ('paper', 'live')),
    version     TEXT NOT NULL,
    order_ref   TEXT NOT NULL,
    exec_id     TEXT NOT NULL,
    symbol      TEXT NOT NULL,
    side        TEXT NOT NULL CHECK (side IN ('BUY', 'SELL')),
    shares      REAL NOT NULL,
    price       REAL NOT NULL,
    commission  REAL NOT NULL,
    filled_at   TEXT NOT NULL,
    UNIQUE (mode, exec_id)
);

CREATE TABLE skips (
    id          INTEGER PRIMARY KEY,
    strategy    TEXT NOT NULL,
    mode        TEXT NOT NULL CHECK (mode IN ('paper', 'live')),
    version     TEXT NOT NULL,
    order_ref   TEXT NOT NULL,
    symbol      TEXT NOT NULL,
    side        TEXT NOT NULL,
    shares      REAL NOT NULL,
    reason      TEXT NOT NULL CHECK (reason IN (
        'pause', 'mode_mismatch', 'autonomy_alerts', 'awaiting_approval',
        'excluded', 'over_order_limit', 'over_day_limit', 'no_money',
        'no_shares', 'working_order', 'preview_failed', 'market_closed')),
    detail      TEXT NOT NULL DEFAULT '',
    created_at  TEXT NOT NULL
);

CREATE TABLE notes (
    id          INTEGER PRIMARY KEY,
    strategy    TEXT NOT NULL,
    mode        TEXT NOT NULL CHECK (mode IN ('paper', 'live')),
    kind        TEXT NOT NULL,          -- e.g. approval, alert, unbooked_fill, telegram_offset
    ref         TEXT NOT NULL DEFAULT '',
    text        TEXT NOT NULL,
    created_at  TEXT NOT NULL
);

CREATE TABLE runs (
    id          INTEGER PRIMARY KEY,
    strategy    TEXT NOT NULL,
    mode        TEXT NOT NULL CHECK (mode IN ('paper', 'live')),
    version     TEXT NOT NULL,
    started_at  TEXT NOT NULL,
    finished_at TEXT,
    status      TEXT NOT NULL,
    detail      TEXT NOT NULL DEFAULT ''
);

CREATE INDEX orders_by_strategy ON orders (strategy, mode, session_day);
CREATE INDEX skips_by_strategy ON skips (strategy, mode, created_at);
