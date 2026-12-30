-- Schwab: Jeszie's own ticket (real money; Schwab has no paper account).
-- Additive: three new tables, nothing else touched.

-- Every step the ticket takes at Schwab: written as `trying` before it is
-- tried, Schwab's answer after. A `place` row is one POST, never sent
-- again: `unclear` (no clear answer, or the program stopped mid-send) is
-- settled by reading the account's orders back. No account hash and no
-- account number: the account is its last three characters and a key made
-- from its hash.
CREATE TABLE schwab_orders (
    id INTEGER PRIMARY KEY,
    kind TEXT NOT NULL CHECK (kind IN ('preview', 'place', 'cancel', 'read')),
    account TEXT NOT NULL,
    account_key TEXT NOT NULL,
    what TEXT NOT NULL,
    body TEXT NOT NULL DEFAULT '',
    order_id TEXT,
    status TEXT NOT NULL CHECK (status IN ('trying', 'ok', 'refused', 'unclear', 'not_sent')),
    http INTEGER,
    state TEXT,
    answer TEXT,
    created_at TEXT NOT NULL,
    answered_at TEXT,
    -- A send's: the account's order ids read just before it (comma
    -- separated). An unclear send is never matched to one of them.
    known TEXT NOT NULL DEFAULT ''
);
CREATE INDEX schwab_orders_by_kind ON schwab_orders (kind, created_at);

-- Jeszie's limits for the ticket. No row: $500 an order, 10 orders a day,
-- and "are you sure" past 5% through the market. Changed only on the Limits
-- page with the screen password, never past $5,000 an order or 50 a day;
-- the row is signed with the seal key, and one whose signature does not
-- match is refused, never read as the starting limits.
CREATE TABLE schwab_limits (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    per_order_cents INTEGER NOT NULL CHECK (per_order_cents >= 0 AND per_order_cents <= 500000),
    per_day INTEGER NOT NULL CHECK (per_day >= 0 AND per_day <= 50),
    far_pct REAL NOT NULL CHECK (far_pct > 0),
    set_by TEXT NOT NULL,
    set_at TEXT NOT NULL,
    sig TEXT NOT NULL DEFAULT ''
);

-- SCHWAB TRADING, Jeszie's switch on Setup. No row, or a row whose
-- signature (the seal key's) does not match, is off: off after install.
-- On only with the screen password; off with one tap.
CREATE TABLE schwab_trading (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    is_on INTEGER NOT NULL CHECK (is_on IN (0, 1)),
    set_by TEXT NOT NULL,
    set_at TEXT NOT NULL,
    sig TEXT NOT NULL
);

-- Tickets ASKJ prepared for Jeszie to check: they fill the form, never
-- preview or send.
CREATE TABLE schwab_drafts (
    id INTEGER PRIMARY KEY,
    symbol TEXT NOT NULL,
    option INTEGER NOT NULL DEFAULT 0,
    side TEXT NOT NULL CHECK (side IN ('BUY', 'SELL')),
    quantity INTEGER NOT NULL CHECK (quantity > 0),
    order_type TEXT NOT NULL CHECK (order_type IN ('MARKET', 'LIMIT')),
    limit_price TEXT,
    duration TEXT NOT NULL CHECK (duration IN ('DAY', 'GTC')),
    note TEXT NOT NULL DEFAULT '',
    made_by TEXT NOT NULL,
    created_at TEXT NOT NULL,
    dismissed_at TEXT
);
