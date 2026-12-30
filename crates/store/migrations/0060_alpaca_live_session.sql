-- Alpaca LIVE takes a stock limit too, in the session it was held for: a Send makes its order
-- from this row, so the row keeps the session.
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
    session TEXT NOT NULL DEFAULT 'regular',
    CHECK ((qty IS NULL) <> (notional IS NULL))
);
INSERT INTO alpaca_live_orders_new (id, preview_ref, client_order_id, symbol, side, order_type, qty, notional,
    limit_price, status, alpaca_id, state, filled_qty, filled_avg_price, answer, created_at, expires_at,
    sending_at, answered_at, read_at, cancel_asked_at, armed_until, account_key, asset, time_in_force,
    quote_at_ms, quote_src, ref_price)
SELECT id, preview_ref, client_order_id, symbol, side, order_type, qty, notional,
    limit_price, status, alpaca_id, state, filled_qty, filled_avg_price, answer, created_at, expires_at,
    sending_at, answered_at, read_at, cancel_asked_at, armed_until, account_key, asset, time_in_force,
    quote_at_ms, quote_src, ref_price
    FROM alpaca_live_orders;
DROP TABLE alpaca_live_orders;
ALTER TABLE alpaca_live_orders_new RENAME TO alpaca_live_orders;
CREATE INDEX IF NOT EXISTS alpaca_live_orders_by_status ON alpaca_live_orders (status, created_at);
