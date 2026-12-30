-- Options at Interactive Brokers for the me book: tables of their own, so a
-- stock reader can never see an option row and no stock sum can count a
-- contract as a share. Additive: CREATE only; no existing table, index or
-- row is touched. IF NOT EXISTS so a store taken back to an earlier version
-- and migrated again (a test does that) finds them already there.

-- One row per contract a book holds. `avg_premium` is per share, as IBKR
-- quotes it; a contract's cost is contracts x avg_premium x multiplier.
CREATE TABLE IF NOT EXISTS option_positions (
    strategy      TEXT NOT NULL,
    mode          TEXT NOT NULL CHECK (mode IN ('paper', 'live')),
    con_id        INTEGER NOT NULL,
    underlying    TEXT NOT NULL,
    expiry        TEXT NOT NULL,          -- YYYY-MM-DD
    strike        REAL NOT NULL CHECK (strike > 0),
    right         TEXT NOT NULL CHECK (right IN ('C', 'P')),
    multiplier    REAL NOT NULL CHECK (multiplier > 0),
    local_symbol  TEXT NOT NULL,
    trading_class TEXT NOT NULL,
    contracts     REAL NOT NULL CHECK (contracts >= 0),
    avg_premium   REAL NOT NULL,
    updated_at    TEXT NOT NULL,
    PRIMARY KEY (strategy, mode, con_id)
);

CREATE TABLE IF NOT EXISTS option_orders (
    id              INTEGER PRIMARY KEY,
    strategy        TEXT NOT NULL,
    mode            TEXT NOT NULL CHECK (mode IN ('paper', 'live')),
    version         TEXT NOT NULL,
    order_ref       TEXT NOT NULL,
    session_day     TEXT NOT NULL,
    con_id          INTEGER NOT NULL,
    underlying      TEXT NOT NULL,
    expiry          TEXT NOT NULL,
    strike          REAL NOT NULL CHECK (strike > 0),
    right           TEXT NOT NULL CHECK (right IN ('C', 'P')),
    multiplier      REAL NOT NULL CHECK (multiplier > 0),
    local_symbol    TEXT NOT NULL,
    trading_class   TEXT NOT NULL,
    side            TEXT NOT NULL CHECK (side IN ('BUY', 'SELL')),
    contracts       REAL NOT NULL CHECK (contracts > 0),
    order_type      TEXT NOT NULL CHECK (order_type = 'LMT'),
    limit_price     REAL NOT NULL CHECK (limit_price > 0),
    est_premium     REAL NOT NULL CHECK (est_premium > 0), -- per share, for the day total and money checks
    broker_order_id INTEGER,
    status          TEXT NOT NULL,          -- sending, working, filled, cancelled, rejected, unknown
    detail          TEXT NOT NULL DEFAULT '',
    created_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL,
    UNIQUE (mode, order_ref)
);
CREATE INDEX IF NOT EXISTS option_orders_by_book ON option_orders (strategy, mode, con_id, side, status);

-- Each fill keeps the position and order status it found, for a take-back.
CREATE TABLE IF NOT EXISTS option_fills (
    id               INTEGER PRIMARY KEY,
    strategy         TEXT NOT NULL,
    mode             TEXT NOT NULL CHECK (mode IN ('paper', 'live')),
    version          TEXT NOT NULL,
    order_ref        TEXT NOT NULL,
    exec_id          TEXT NOT NULL,
    con_id           INTEGER NOT NULL,
    multiplier       REAL NOT NULL CHECK (multiplier > 0),
    side             TEXT NOT NULL CHECK (side IN ('BUY', 'SELL')),
    contracts        REAL NOT NULL CHECK (contracts > 0),
    price            REAL NOT NULL,
    commission       REAL NOT NULL,
    filled_at        TEXT NOT NULL,
    contracts_before REAL NOT NULL,
    avg_before       REAL NOT NULL,
    status_before    TEXT NOT NULL,
    UNIQUE (mode, exec_id)
);

-- The contracts Jeszie holds outside the books, by contract.
CREATE TABLE IF NOT EXISTS option_own (
    mode        TEXT NOT NULL CHECK (mode IN ('paper', 'live')),
    con_id      INTEGER NOT NULL,
    contracts   REAL NOT NULL CHECK (contracts >= 0),
    recorded_at TEXT NOT NULL,
    PRIMARY KEY (mode, con_id)
);

-- A halt of a book's option orders in a mode: one contract, or all of them
-- when con_id is NULL. Never read by the stock door.
CREATE TABLE IF NOT EXISTS option_halts (
    id         INTEGER PRIMARY KEY,
    strategy   TEXT NOT NULL,
    mode       TEXT NOT NULL CHECK (mode IN ('paper', 'live')),
    con_id     INTEGER,
    reason     TEXT NOT NULL,
    detail     TEXT NOT NULL DEFAULT '',
    since      TEXT NOT NULL,
    cleared_at TEXT,
    cleared_by TEXT
);
CREATE INDEX IF NOT EXISTS option_halts_open ON option_halts (strategy, mode, cleared_at);

-- Marked adjustments of a book's option position (contracts, average
-- premium and cash) or of Jeszie's own count, never a trade. The rows of
-- one action share `batch`; an undo marks them and puts the before values
-- back.
CREATE TABLE IF NOT EXISTS option_adjustments (
    id               INTEGER PRIMARY KEY,
    batch            INTEGER NOT NULL,
    strategy         TEXT NOT NULL,
    mode             TEXT NOT NULL CHECK (mode IN ('paper', 'live')),
    kind             TEXT NOT NULL CHECK (kind IN ('position', 'own')),
    con_id           INTEGER NOT NULL,
    contracts_before REAL NOT NULL,
    contracts_after  REAL NOT NULL CHECK (contracts_after >= 0),
    avg_before       REAL NOT NULL,
    avg_after        REAL NOT NULL,
    cash_before      REAL NOT NULL,
    cash_after       REAL NOT NULL,
    reason           TEXT NOT NULL,
    words            TEXT NOT NULL,
    by               TEXT NOT NULL,
    created_at       TEXT NOT NULL,
    undone_at        TEXT,
    undone_by        TEXT
);
CREATE INDEX IF NOT EXISTS option_adjustments_by_book ON option_adjustments (strategy, mode, id);

-- The option lines, in basis points: per order and per day, and the second
-- line of each. One row, written only by the program's own writer, its
-- values in the store's seal. No row until Jeszie sets them.
CREATE TABLE IF NOT EXISTS option_settings (
    id              INTEGER PRIMARY KEY CHECK (id = 1),
    order_pct_bp    INTEGER NOT NULL CHECK (order_pct_bp BETWEEN 1 AND 10000),
    day_pct_bp      INTEGER NOT NULL CHECK (day_pct_bp BETWEEN 1 AND 10000),
    order_second_bp INTEGER NOT NULL CHECK (order_second_bp BETWEEN 1 AND 10000),
    day_second_bp   INTEGER NOT NULL CHECK (day_second_bp BETWEEN 1 AND 10000),
    set_by          TEXT NOT NULL,
    set_at          TEXT NOT NULL,
    CHECK (order_pct_bp <= order_second_bp),
    CHECK (day_pct_bp <= day_second_bp)
);
