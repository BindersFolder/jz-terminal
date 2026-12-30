-- A Preview ended on the screen before Send gets a status of its own,
-- 'ended', so the lists of past orders leave it out. SQLite cannot change
-- a CHECK in place: each of the four order tables is copied into a new one
-- whose status list adds 'ended', with every column, row and id kept.

CREATE TABLE alpaca_orders_new (
    id INTEGER PRIMARY KEY,
    preview_ref TEXT NOT NULL UNIQUE,
    client_order_id TEXT NOT NULL UNIQUE,
    symbol TEXT NOT NULL,
    side TEXT NOT NULL CHECK (side IN ('buy', 'sell')),
    order_type TEXT NOT NULL CHECK (order_type IN ('market', 'limit')),
    qty TEXT,
    notional TEXT,
    limit_price TEXT,
    status TEXT NOT NULL CHECK (status IN ('previewed', 'sending', 'sent', 'refused', 'not_sent', 'unclear', 'ended')),
    alpaca_id TEXT,
    state TEXT,
    filled_qty TEXT,
    filled_avg_price TEXT,
    answer TEXT,
    created_at TEXT NOT NULL,
    expires_at TEXT NOT NULL,
    sending_at TEXT,
    answered_at TEXT,
    read_at TEXT,
    cancel_asked_at TEXT,
    session TEXT NOT NULL DEFAULT 'regular',
    CHECK ((qty IS NULL) <> (notional IS NULL))
);
INSERT INTO alpaca_orders_new (id, preview_ref, client_order_id, symbol, side, order_type, qty, notional,
    limit_price, status, alpaca_id, state, filled_qty, filled_avg_price, answer, created_at, expires_at,
    sending_at, answered_at, read_at, cancel_asked_at, session)
SELECT id, preview_ref, client_order_id, symbol, side, order_type, qty, notional,
    limit_price, status, alpaca_id, state, filled_qty, filled_avg_price, answer, created_at, expires_at,
    sending_at, answered_at, read_at, cancel_asked_at, session FROM alpaca_orders;
DROP TABLE alpaca_orders;
ALTER TABLE alpaca_orders_new RENAME TO alpaca_orders;
CREATE INDEX IF NOT EXISTS alpaca_orders_by_status ON alpaca_orders (status, created_at);

CREATE TABLE alpaca_live_orders_new (
    id INTEGER PRIMARY KEY,
    preview_ref TEXT NOT NULL UNIQUE,
    client_order_id TEXT NOT NULL UNIQUE,
    symbol TEXT NOT NULL,
    side TEXT NOT NULL CHECK (side IN ('buy', 'sell')),
    order_type TEXT NOT NULL CHECK (order_type IN ('market')),
    qty TEXT,
    notional TEXT,
    limit_price TEXT,
    status TEXT NOT NULL CHECK (status IN ('previewed', 'sending', 'sent', 'refused', 'not_sent', 'unclear', 'ended')),
    alpaca_id TEXT,
    state TEXT,
    filled_qty TEXT,
    filled_avg_price TEXT,
    answer TEXT,
    created_at TEXT NOT NULL,
    expires_at TEXT NOT NULL,
    sending_at TEXT,
    answered_at TEXT,
    read_at TEXT,
    cancel_asked_at TEXT,
    armed_until TEXT,
    CHECK ((qty IS NULL) <> (notional IS NULL))
);
INSERT INTO alpaca_live_orders_new (id, preview_ref, client_order_id, symbol, side, order_type, qty, notional,
    limit_price, status, alpaca_id, state, filled_qty, filled_avg_price, answer, created_at, expires_at,
    sending_at, answered_at, read_at, cancel_asked_at, armed_until)
SELECT id, preview_ref, client_order_id, symbol, side, order_type, qty, notional,
    limit_price, status, alpaca_id, state, filled_qty, filled_avg_price, answer, created_at, expires_at,
    sending_at, answered_at, read_at, cancel_asked_at, armed_until FROM alpaca_live_orders;
DROP TABLE alpaca_live_orders;
ALTER TABLE alpaca_live_orders_new RENAME TO alpaca_live_orders;
CREATE INDEX IF NOT EXISTS alpaca_live_orders_by_status ON alpaca_live_orders (status, created_at);

CREATE TABLE webull_orders_new (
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
    status TEXT NOT NULL CHECK (status IN ('previewed', 'sending', 'sent', 'refused', 'not_sent', 'unclear', 'ended')),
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
    cancel_asked_at TEXT,
    session TEXT NOT NULL DEFAULT 'regular'
);
INSERT INTO webull_orders_new (id, preview_ref, client_order_id, account_id, symbol, side, order_type, qty,
    limit_price, ref_price, status, webull_id, state, filled_qty, filled_avg_price, answer, created_at,
    expires_at, sending_at, answered_at, read_at, cancel_asked_at, session)
SELECT id, preview_ref, client_order_id, account_id, symbol, side, order_type, qty,
    limit_price, ref_price, status, webull_id, state, filled_qty, filled_avg_price, answer, created_at,
    expires_at, sending_at, answered_at, read_at, cancel_asked_at, session FROM webull_orders;
DROP TABLE webull_orders;
ALTER TABLE webull_orders_new RENAME TO webull_orders;
CREATE INDEX IF NOT EXISTS webull_orders_by_status ON webull_orders (status, created_at);

CREATE TABLE webull_live_orders_new (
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
    status TEXT NOT NULL CHECK (status IN ('previewed', 'sending', 'sent', 'refused', 'not_sent', 'unclear', 'ended')),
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
    cancel_asked_at TEXT,
    session TEXT NOT NULL DEFAULT 'regular',
    armed_until TEXT
);
INSERT INTO webull_live_orders_new (id, preview_ref, client_order_id, account_id, symbol, side, order_type, qty,
    limit_price, ref_price, status, webull_id, state, filled_qty, filled_avg_price, answer, created_at,
    expires_at, sending_at, answered_at, read_at, cancel_asked_at, session, armed_until)
SELECT id, preview_ref, client_order_id, account_id, symbol, side, order_type, qty,
    limit_price, ref_price, status, webull_id, state, filled_qty, filled_avg_price, answer, created_at,
    expires_at, sending_at, answered_at, read_at, cancel_asked_at, session, armed_until FROM webull_live_orders;
DROP TABLE webull_live_orders;
ALTER TABLE webull_live_orders_new RENAME TO webull_live_orders;
CREATE INDEX IF NOT EXISTS webull_live_orders_by_status ON webull_live_orders (status, created_at);
