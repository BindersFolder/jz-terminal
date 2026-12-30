-- The crypto switches of the Webull and Alpaca tickets, one per ticket and mode, beside each
-- ticket's own switch. No row, or a row whose signature (the seal key's) does not match, is
-- off: off after install.
CREATE TABLE IF NOT EXISTS alpaca_webull_crypto (
    ticket TEXT NOT NULL CHECK (ticket IN ('webull_ticket', 'alpaca_ticket')),
    mode TEXT NOT NULL CHECK (mode IN ('paper', 'live')),
    is_on INTEGER NOT NULL CHECK (is_on IN (0, 1)),
    set_by TEXT NOT NULL,
    set_at TEXT NOT NULL,
    sig TEXT NOT NULL,
    PRIMARY KEY (ticket, mode)
);

-- The quote an Alpaca crypto order was priced or sized from, kept with its hold: its time in ms
-- and its source. NULL for every stock row.
ALTER TABLE alpaca_orders ADD COLUMN quote_at_ms INTEGER;
ALTER TABLE alpaca_orders ADD COLUMN quote_src TEXT;
-- A crypto row's price per coin its size was checked at, sent with it; NULL for every stock row.
ALTER TABLE alpaca_orders ADD COLUMN ref_price TEXT;

-- Alpaca LIVE takes a limit for a coin; a LIVE stock row stays market only.
CREATE TABLE alpaca_live_orders_new (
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
    armed_until TEXT,
    account_key TEXT,
    asset TEXT NOT NULL DEFAULT 'stock' CHECK (asset IN ('stock', 'crypto')),
    time_in_force TEXT CHECK (time_in_force IS NULL OR time_in_force IN ('gtc', 'ioc')),
    quote_at_ms INTEGER,
    quote_src TEXT,
    ref_price TEXT,
    CHECK ((qty IS NULL) <> (notional IS NULL)),
    CHECK (order_type = 'market' OR asset = 'crypto')
);
INSERT INTO alpaca_live_orders_new (id, preview_ref, client_order_id, symbol, side, order_type, qty, notional,
    limit_price, status, alpaca_id, state, filled_qty, filled_avg_price, answer, created_at, expires_at,
    sending_at, answered_at, read_at, cancel_asked_at, armed_until, account_key, asset, time_in_force)
SELECT id, preview_ref, client_order_id, symbol, side, order_type, qty, notional,
    limit_price, status, alpaca_id, state, filled_qty, filled_avg_price, answer, created_at, expires_at,
    sending_at, answered_at, read_at, cancel_asked_at, armed_until, account_key, asset, time_in_force
    FROM alpaca_live_orders;
DROP TABLE alpaca_live_orders;
ALTER TABLE alpaca_live_orders_new RENAME TO alpaca_live_orders;
CREATE INDEX IF NOT EXISTS alpaca_live_orders_by_status ON alpaca_live_orders (status, created_at);
