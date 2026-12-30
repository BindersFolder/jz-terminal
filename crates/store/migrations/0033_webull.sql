-- Webull PAPER (sandbox): Jeszie's own hand orders from the One Ticket.
-- Additive: CREATE only; no existing table, index or row is touched. Only
-- the Webull module (store webull.rs, web webull_ticket.rs) reads or writes
-- these tables.

-- One row per Preview. The order is held here exactly as it will be sent,
-- with its account_id and client_order_id: `previewed` until its Send takes
-- it (once) to `sending` before the POST, then `sent`, `refused`, `not_sent`
-- or `unclear` (read back by its client_order_id, never sent again).
CREATE TABLE IF NOT EXISTS webull_orders (
    id INTEGER PRIMARY KEY,
    preview_ref TEXT NOT NULL UNIQUE,
    client_order_id TEXT NOT NULL UNIQUE,
    account_id TEXT NOT NULL,
    symbol TEXT NOT NULL,
    side TEXT NOT NULL CHECK (side IN ('buy', 'sell')),
    order_type TEXT NOT NULL CHECK (order_type IN ('market', 'limit')),
    qty TEXT NOT NULL,
    limit_price TEXT,
    ref_price TEXT,
    status TEXT NOT NULL CHECK (status IN ('previewed', 'sending', 'sent', 'refused', 'not_sent', 'unclear')),
    webull_id TEXT,
    state TEXT,
    filled_qty TEXT,
    filled_avg_price TEXT,
    answer TEXT,
    created_at TEXT NOT NULL,
    expires_at TEXT NOT NULL,
    sending_at TEXT,
    answered_at TEXT,
    read_at TEXT,
    cancel_asked_at TEXT
);
CREATE INDEX IF NOT EXISTS webull_orders_by_status ON webull_orders (status, created_at);

-- WEBULL PAPER TRADING, Jeszie's switch on Setup. No row, or a row whose
-- signature (the seal key's) does not match, is off: off after install.
CREATE TABLE IF NOT EXISTS webull_trading (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    is_on INTEGER NOT NULL CHECK (is_on IN (0, 1)),
    set_by TEXT NOT NULL,
    set_at TEXT NOT NULL,
    sig TEXT NOT NULL
);
