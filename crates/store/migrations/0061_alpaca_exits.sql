-- Stops and targets the server watches for Alpaca stocks. New tables only: an older program opens
-- the store and never sees them. Prices and sizes are decimals in text, as on the order rows.

-- One row per trade watched. version rises with an edit of the plan and a change of status, never
-- with the watcher's own bookkeeping (high, fills, checked_at). about: the price the Preview
-- worked from, used until the buy fills. The shares covered are worked out from the base, the
-- buys, the sales and the cut, and are not kept here. cut_qty: what was sold another way. sell_now: the owner said to sell now, so it
-- goes at market with no floor until it is sold or stopped.
CREATE TABLE IF NOT EXISTS alpaca_exits (
    id INTEGER PRIMARY KEY,
    mode TEXT NOT NULL CHECK (mode IN ('paper', 'live')),
    account_key TEXT NOT NULL CHECK (account_key <> ''),
    symbol TEXT NOT NULL CHECK (symbol <> ''),
    status TEXT NOT NULL CHECK (status IN ('waiting', 'on', 'selling', 'needs_you', 'sold', 'ended')),
    version INTEGER NOT NULL DEFAULT 1,
    base_qty TEXT NOT NULL DEFAULT '0',
    cut_qty TEXT NOT NULL DEFAULT '0',
    entry TEXT,
    about TEXT NOT NULL,
    stop_kind TEXT CHECK (stop_kind IN ('pct', 'dollars', 'price', 'trail_pct', 'trail_dollars')),
    stop_value TEXT,
    stop_price TEXT,
    high TEXT,
    target_kind TEXT CHECK (target_kind IN ('pct', 'dollars', 'price')),
    target_value TEXT,
    target_price TEXT,
    sale TEXT NOT NULL CHECK (sale IN ('market', 'no_lower')),
    no_lower TEXT,
    floor_pct INTEGER NOT NULL CHECK (floor_pct BETWEEN 1 AND 50),
    floor_price TEXT,
    firing TEXT CHECK (firing IN ('stop', 'target')),
    sell_now INTEGER NOT NULL DEFAULT 0 CHECK (sell_now IN (0, 1)),
    detail TEXT NOT NULL DEFAULT '',
    checked_at TEXT,
    bid TEXT,
    src TEXT,
    created_at TEXT NOT NULL,
    since TEXT NOT NULL,
    CHECK ((stop_kind IS NULL) = (stop_value IS NULL)),
    CHECK ((target_kind IS NULL) = (target_value IS NULL)),
    CHECK (stop_kind IS NOT NULL OR target_kind IS NOT NULL),
    CHECK ((sale = 'no_lower') = (no_lower IS NOT NULL)),
    CHECK (status <> 'selling' OR firing IS NOT NULL)
);
CREATE UNIQUE INDEX IF NOT EXISTS alpaca_exits_one_open ON alpaca_exits (mode, account_key, symbol)
    WHERE status IN ('waiting', 'on', 'selling', 'needs_you');

-- The buys a row covers. plan: what a later buy changes the row to at its first fill; the old
-- plan keeps the old shares until then.
CREATE TABLE IF NOT EXISTS alpaca_exit_buys (
    client_order_id TEXT PRIMARY KEY,
    exit_id INTEGER NOT NULL REFERENCES alpaca_exits (id),
    filled TEXT NOT NULL DEFAULT '0',
    avg_price TEXT,
    state TEXT NOT NULL CHECK (state IN ('unknown', 'working', 'settled')),
    plan TEXT,
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS alpaca_exit_buys_by_exit ON alpaca_exit_buys (exit_id);

-- The sales a row made, each written with its order row before it is sent. An unknown one counts
-- as sold in full. version: the row's when it began to sell, so one try's sales are told apart.
CREATE TABLE IF NOT EXISTS alpaca_exit_sales (
    client_order_id TEXT PRIMARY KEY,
    exit_id INTEGER NOT NULL REFERENCES alpaca_exits (id),
    version INTEGER NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('stop', 'target')),
    asked TEXT NOT NULL,
    limit_price TEXT,
    filled TEXT NOT NULL DEFAULT '0',
    state TEXT NOT NULL CHECK (state IN ('unknown', 'working', 'settled')),
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS alpaca_exit_sales_by_exit ON alpaca_exit_sales (exit_id);

-- The SELLs its owner sent by hand while a row was open, each written before it goes out. spare: how
-- many of its fills are of shares the row does not cover, which go first. cut: what its fills took
-- off the row (in cut_qty too). held: the shares the account held when it was sent. seen_at: when a
-- fill of it was last read. asked: NULL for a dollar order, whose shares are not known before.
CREATE TABLE IF NOT EXISTS alpaca_exit_others (
    exit_id INTEGER NOT NULL REFERENCES alpaca_exits (id),
    client_order_id TEXT NOT NULL,
    asked TEXT,
    spare TEXT NOT NULL,
    filled TEXT NOT NULL DEFAULT '0',
    cut TEXT NOT NULL DEFAULT '0',
    held TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('unknown', 'working', 'settled')),
    created_at TEXT NOT NULL,
    seen_at TEXT,
    PRIMARY KEY (exit_id, client_order_id)
);

-- A plan as its Preview showed it, with the open row it would join and that row's plan then.
-- protect_qty: shares held already, for a stop put on with no buy; those run out and start once.
CREATE TABLE IF NOT EXISTS alpaca_exit_plans (
    preview_ref TEXT PRIMARY KEY,
    mode TEXT NOT NULL CHECK (mode IN ('paper', 'live')),
    account_key TEXT NOT NULL,
    symbol TEXT NOT NULL,
    plan TEXT NOT NULL,
    about TEXT NOT NULL,
    protect_qty TEXT,
    joins INTEGER,
    joins_plan TEXT,
    created_at TEXT NOT NULL,
    expires_at TEXT NOT NULL,
    spent_at TEXT
);

-- The usual setup a buy ticket fills in. No plan: none is kept.
CREATE TABLE IF NOT EXISTS alpaca_exit_preset (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    plan TEXT,
    set_by TEXT NOT NULL,
    set_at TEXT NOT NULL
);

-- Whether stops may sell for real money. No row, or a row whose signature does not match, is off.
CREATE TABLE IF NOT EXISTS alpaca_exit_live (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    is_on INTEGER NOT NULL CHECK (is_on IN (0, 1)),
    set_by TEXT NOT NULL,
    set_at TEXT NOT NULL,
    sig TEXT NOT NULL
);
