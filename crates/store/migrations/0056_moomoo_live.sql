-- Moomoo LIVE (real money): Jeszie's own hand orders from the ticket, the MOOMOO LIVE TRADING
-- switch with Jeszie's LIVE BUY limit, and the salt account picks are made with. Additive:
-- CREATE only; no existing table, index or row is touched. Only the Moomoo module (store
-- moomoo.rs, web moomoo_trade_setup.rs and moomoo_ticket.rs) reads or writes them.

-- One row per LIVE Preview. `account_id` is the full Moomoo account id, kept so a sale never
-- waits on an accounts read; it is never shown, logged or sent anywhere but Moomoo. The screen
-- sees `account_pick` (salted) and `account_short` (…last 4) only. No column keeps a link,
-- a confirm id or a card number.
CREATE TABLE IF NOT EXISTS moomoo_live_orders (
    id INTEGER PRIMARY KEY,
    preview_ref TEXT NOT NULL UNIQUE,
    client_ref TEXT NOT NULL UNIQUE,
    account_id TEXT NOT NULL,
    account_pick TEXT NOT NULL,
    account_short TEXT NOT NULL,
    acc_type TEXT NOT NULL,
    symbol TEXT NOT NULL,
    side TEXT NOT NULL CHECK (side IN ('buy', 'sell')),
    order_type TEXT NOT NULL CHECK (order_type IN ('market', 'limit')),
    qty TEXT NOT NULL,
    limit_price TEXT,
    ref_price TEXT,
    status TEXT NOT NULL CHECK (status IN ('previewed', 'sending', 'sent', 'refused', 'not_sent', 'unclear', 'ended')),
    moomoo_id TEXT,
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
    session TEXT NOT NULL DEFAULT 'regular' CHECK (session IN ('regular', 'extended')),
    armed_until TEXT,
    exchange TEXT,
    quote_at_ms INTEGER,
    quote_src TEXT,
    fees_json TEXT
);
CREATE INDEX IF NOT EXISTS moomoo_live_orders_by_status ON moomoo_live_orders (status, created_at);

-- MOOMOO LIVE TRADING, Jeszie's switch on Setup, and the LIVE BUY limit (whole dollars, 1 or
-- more). No row, or a bad signature, is off; no limit, NULL, or a bad limit signature is empty,
-- and a buy is refused while it is empty. Each has its own signature (the seal key's).
CREATE TABLE IF NOT EXISTS moomoo_live_trading (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    is_on INTEGER NOT NULL CHECK (is_on IN (0, 1)),
    set_by TEXT NOT NULL,
    set_at TEXT NOT NULL,
    sig TEXT NOT NULL,
    cap_dollars INTEGER CHECK (cap_dollars IS NULL OR cap_dollars >= 1),
    cap_at TEXT NOT NULL DEFAULT '',
    cap_sig TEXT NOT NULL DEFAULT ''
);

-- The random salt the Moomoo account picks are made with, kept so a pick stays the same across
-- starts; one row.
CREATE TABLE IF NOT EXISTS moomoo_scope_salt (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    salt TEXT NOT NULL
);
