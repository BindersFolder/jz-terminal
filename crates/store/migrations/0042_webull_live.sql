-- Webull LIVE (real money): Jeszie's own hand orders from the One Ticket,
-- and the production access token's record. Additive: CREATE only; no
-- existing table, index or row is touched. Its own tables, apart from the
-- paper ones, so a paper query never sees a live row. Only the Webull
-- module (store webull.rs, web webull_ticket.rs, web webull_market.rs)
-- reads or writes them.

-- One row per live Preview, as webull_orders is for paper, plus the
-- real-money confirm: `armed_until` is set by the second tap and a Send
-- takes the row only before it.
CREATE TABLE IF NOT EXISTS webull_live_orders (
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
    cancel_asked_at TEXT,
    session TEXT NOT NULL DEFAULT 'regular',
    armed_until TEXT
);
CREATE INDEX IF NOT EXISTS webull_live_orders_by_status ON webull_live_orders (status, created_at);

-- WEBULL LIVE TRADING, Jeszie's switch on Setup, and the live per-order
-- limit on a BUY (whole dollars; 500 until set). No row, or a row whose
-- signature (the seal key's) does not match, is off: off after install. The
-- limit has its own signature: an unsigned or copied value reads as 500.
CREATE TABLE IF NOT EXISTS webull_live_trading (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    is_on INTEGER NOT NULL CHECK (is_on IN (0, 1)),
    set_by TEXT NOT NULL,
    set_at TEXT NOT NULL,
    sig TEXT NOT NULL,
    cap_dollars INTEGER NOT NULL DEFAULT 500 CHECK (cap_dollars >= 1),
    cap_at TEXT NOT NULL DEFAULT '',
    cap_sig TEXT NOT NULL DEFAULT ''
);

-- The production access token's record: never the token itself (that is
-- kept in a locked file, data/webull_live/token.key), only the SHA-256 of
-- it, Webull's last word on it and when it ends, signed with the seal key.
-- No row, or a bad signature, is no token.
CREATE TABLE IF NOT EXISTS webull_live_token (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    token_sha TEXT NOT NULL,
    status TEXT NOT NULL,
    expires_at_ms INTEGER NOT NULL,
    created_at TEXT NOT NULL,
    checked_at TEXT NOT NULL,
    sig TEXT NOT NULL
);
