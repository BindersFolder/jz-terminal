-- Kalshi: Jeszie's own orders from the Kalshi page. Every row carries its
-- site (demo or live) and the Kalshi account it belongs to (the id Kalshi
-- gives for the key, else a hash of the key id), so a second account needs
-- no rewrite. Kalshi is the truth for positions and cash; these rows say
-- what was asked, what Kalshi answered, and the limits and stops set here.

-- Every write sent to Kalshi (an order, a cancel, a transfer): the intent
-- is written before the send, Kalshi's answer after. `unknown` (no clear
-- answer) is settled by reading Kalshi back, never by sending again.
CREATE TABLE kalshi_orders (
    id INTEGER PRIMARY KEY,
    site TEXT NOT NULL CHECK (site IN ('demo', 'live')),
    account TEXT NOT NULL,
    client_order_id TEXT NOT NULL UNIQUE,
    kind TEXT NOT NULL CHECK (kind IN ('place', 'cancel', 'transfer')),
    product TEXT NOT NULL CHECK (product IN ('prediction', 'perps', 'money')),
    ticker TEXT NOT NULL DEFAULT '',
    action TEXT NOT NULL DEFAULT '',
    side TEXT NOT NULL DEFAULT '',
    count REAL NOT NULL DEFAULT 0,
    price_cents REAL,
    opening INTEGER NOT NULL DEFAULT 0,
    at_risk_cents INTEGER NOT NULL DEFAULT 0,
    via TEXT NOT NULL,
    request TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('sending', 'resting', 'executed', 'canceled', 'rejected', 'unknown', 'not_placed', 'done')),
    kalshi_order_id TEXT,
    filled REAL NOT NULL DEFAULT 0,
    answer TEXT,
    created_at TEXT NOT NULL,
    answered_at TEXT
);
CREATE INDEX kalshi_orders_by_site ON kalshi_orders (site, account, status);

-- Fills as Kalshi reported them, kept so each live fill is told once.
CREATE TABLE kalshi_fills (
    site TEXT NOT NULL CHECK (site IN ('demo', 'live')),
    account TEXT NOT NULL,
    fill_id TEXT NOT NULL,
    order_id TEXT NOT NULL DEFAULT '',
    ticker TEXT NOT NULL,
    product TEXT NOT NULL DEFAULT 'prediction',
    side TEXT NOT NULL,
    action TEXT NOT NULL,
    count REAL NOT NULL,
    price_cents REAL NOT NULL,
    fee_cents REAL NOT NULL DEFAULT 0,
    filled_at TEXT NOT NULL,
    seen_at TEXT NOT NULL,
    PRIMARY KEY (site, account, fill_id)
);

-- Jeszie's limits per site and account. No row: $10 per order, $50 in
-- total at risk, $20 daily loss.
CREATE TABLE kalshi_limits (
    site TEXT NOT NULL CHECK (site IN ('demo', 'live')),
    account TEXT NOT NULL,
    per_order_cents INTEGER NOT NULL CHECK (per_order_cents >= 0),
    total_cents INTEGER NOT NULL CHECK (total_cents >= 0),
    daily_loss_cents INTEGER NOT NULL CHECK (daily_loss_cents >= 0),
    set_by TEXT NOT NULL,
    set_at TEXT NOT NULL,
    PRIMARY KEY (site, account)
);

-- Watched stops: checked against the market while the program runs; when
-- hit, one closing order within the trade's slippage. `firing` is written
-- before that one send.
CREATE TABLE kalshi_stops (
    id INTEGER PRIMARY KEY,
    site TEXT NOT NULL CHECK (site IN ('demo', 'live')),
    account TEXT NOT NULL,
    product TEXT NOT NULL CHECK (product IN ('prediction', 'perps')),
    ticker TEXT NOT NULL,
    side TEXT NOT NULL,
    count REAL NOT NULL,
    stop_cents REAL NOT NULL,
    slippage_cents REAL NOT NULL DEFAULT 0,
    from_order TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL CHECK (status IN ('armed', 'firing', 'fired', 'failed', 'cancelled')),
    order_coid TEXT,
    detail TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

-- The day's realised loss as last read from Kalshi's fills and
-- settlements (New York day), and whether a refusal was told that day.
CREATE TABLE kalshi_day_loss (
    site TEXT NOT NULL CHECK (site IN ('demo', 'live')),
    account TEXT NOT NULL,
    day TEXT NOT NULL,
    realised_cents INTEGER NOT NULL,
    read_at TEXT NOT NULL,
    told INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (site, account, day)
);

-- Trading on the Live site: off until Jeszie turns it on with the screen
-- password. No row is off. Demo trades always.
CREATE TABLE kalshi_live_trading (
    account TEXT PRIMARY KEY,
    on_ INTEGER NOT NULL CHECK (on_ IN (0, 1)),
    set_by TEXT NOT NULL,
    set_at TEXT NOT NULL
);
