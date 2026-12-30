-- Reconcile: Jeszie's marked adjustments of a book (its shares in a fund
-- set to what the broker holds, or its cash set), and the orders that make
-- the broker follow the books. Additive: new tables only; no order, fill,
-- book or position row is rewritten by this migration.

-- One row per book an action changed; the rows of one action share `batch`.
-- An undo marks the rows of its batch and puts the before values back.
CREATE TABLE book_adjustments (
    id            INTEGER PRIMARY KEY,
    batch         INTEGER NOT NULL,
    strategy      TEXT NOT NULL,
    mode          TEXT NOT NULL CHECK (mode IN ('paper', 'live')),
    kind          TEXT NOT NULL CHECK (kind IN ('position', 'cash')),
    symbol        TEXT,
    shares_before REAL,
    shares_after  REAL,
    avg_before    REAL,
    avg_after     REAL,
    -- Shares added came in at this price (typed, or the last close).
    price         REAL,
    cash_before   REAL NOT NULL,
    cash_after    REAL NOT NULL,
    money_before  REAL NOT NULL,
    money_after   REAL NOT NULL,
    -- position: books_follow_broker; cash: deposit, withdrawal, correction, reset.
    reason        TEXT NOT NULL,
    words         TEXT NOT NULL,
    by            TEXT NOT NULL,
    created_at    TEXT NOT NULL,
    undone_at     TEXT,
    undone_by     TEXT
);
CREATE INDEX book_adjustments_by_book ON book_adjustments (strategy, mode, id);

-- An order that makes the broker's account follow the books: it belongs to
-- no strategy's book, so its fill moves no book's shares or cash.
CREATE TABLE reconcile_orders (
    id              INTEGER PRIMARY KEY,
    mode            TEXT NOT NULL CHECK (mode IN ('paper', 'live')),
    version         TEXT NOT NULL,
    order_ref       TEXT NOT NULL,
    session_day     TEXT NOT NULL,
    symbol          TEXT NOT NULL,
    side            TEXT NOT NULL CHECK (side IN ('BUY', 'SELL')),
    shares          REAL NOT NULL,
    order_type      TEXT NOT NULL,
    limit_price     REAL NOT NULL,
    est_price       REAL NOT NULL,
    books_shares    REAL NOT NULL,
    broker_shares   REAL NOT NULL,
    broker_order_id INTEGER,
    status          TEXT NOT NULL,
    detail          TEXT NOT NULL DEFAULT '',
    by              TEXT NOT NULL,
    created_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL,
    UNIQUE (mode, order_ref)
);

CREATE TABLE reconcile_fills (
    id          INTEGER PRIMARY KEY,
    mode        TEXT NOT NULL CHECK (mode IN ('paper', 'live')),
    order_ref   TEXT NOT NULL,
    exec_id     TEXT NOT NULL,
    symbol      TEXT NOT NULL,
    side        TEXT NOT NULL CHECK (side IN ('BUY', 'SELL')),
    shares      REAL NOT NULL,
    price       REAL NOT NULL,
    commission  REAL NOT NULL,
    filled_at   TEXT NOT NULL,
    UNIQUE (mode, exec_id)
);
