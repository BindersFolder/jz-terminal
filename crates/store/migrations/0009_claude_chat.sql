-- Claude's chat in the terminal (2026-11-27). Times are UTC RFC 3339.
-- Claude can read the books and the market, run the scans, and write only:
-- a watchlist, a drawing labelled as its own, and a prepared ticket for the
-- me book that waits for Jeszie to check and send. Nothing here sends,
-- changes or cancels an order.

CREATE TABLE chat_conversations (
    id          INTEGER PRIMARY KEY,
    started_at  TEXT NOT NULL
);
INSERT INTO chat_conversations (id, started_at) VALUES (1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'));

-- Each message: Jeszie's, or Claude's reply (plain text).
CREATE TABLE chat_messages (
    id               INTEGER PRIMARY KEY,
    conversation_id  INTEGER NOT NULL REFERENCES chat_conversations (id),
    role             TEXT NOT NULL CHECK (role IN ('user', 'assistant')),
    text             TEXT NOT NULL,
    status           TEXT NOT NULL CHECK (status IN ('done', 'writing', 'error', 'stopped')),
    detail           TEXT NOT NULL DEFAULT '',   -- an error or a stop, in words
    created_at       TEXT NOT NULL
);

-- Every tool call Claude makes: what it asked and what it got (cut to a
-- size; never a secret: no tool reads one).
CREATE TABLE chat_tool_calls (
    id          INTEGER PRIMARY KEY,
    message_id  INTEGER NOT NULL,               -- the reply it was made for
    tool        TEXT NOT NULL,
    input       TEXT NOT NULL,
    output      TEXT NOT NULL,
    ok          INTEGER NOT NULL,
    created_at  TEXT NOT NULL
);

-- What each API request cost, for the daily cap (day: New York date).
CREATE TABLE claude_usage (
    id            INTEGER PRIMARY KEY,
    day           TEXT NOT NULL,
    model         TEXT NOT NULL,
    input_tokens  INTEGER NOT NULL,
    output_tokens INTEGER NOT NULL,
    cache_read    INTEGER NOT NULL,
    cache_write   INTEGER NOT NULL,
    cost_usd      REAL NOT NULL,
    created_at    TEXT NOT NULL
);
CREATE INDEX claude_usage_by_day ON claude_usage (day);

-- Tickets Claude prepared for the me book: shown on the ticket for Jeszie to
-- check, preview and send herself. A row here is not an order.
CREATE TABLE ticket_drafts (
    id           INTEGER PRIMARY KEY,
    symbol       TEXT NOT NULL,
    side         TEXT NOT NULL CHECK (side IN ('BUY', 'SELL')),
    shares       INTEGER NOT NULL CHECK (shares >= 1),
    order_type   TEXT NOT NULL CHECK (order_type IN ('moo', 'limit')),
    limit_price  REAL,
    note         TEXT NOT NULL DEFAULT '',
    by           TEXT NOT NULL,
    created_at   TEXT NOT NULL,
    dismissed_at TEXT
);
